//! The Changes tab keeps its list by the changes the agent tells
//! (`AgentEvent::WorkingSetChanged`), not by asking `AgentOp::WorkingSet` each
//! time it might have moved (`app.md` §14). A stand-in agent counts the ops
//! the window sends it.

#![expect(clippy::unwrap_used, reason = "a test fails by panicking")]
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use agent::capabilities_core::{ChangeEvent, ChangeKind, ChangedFile};
use agent::{AgentEvent, AgentOp};
use gpui::{AppContext as _, TestAppContext};
use lulu_app::bridge::Bridge;
use lulu_app::facts::Facts;
use lulu_app::settings::Saver;
use lulu_app::views::{Link, SessionView, Shell, Tab};
use lulu_app::window_state::WindowState;

/// What the stand-in agent was asked.
#[derive(Default)]
struct Asked {
    watches: AtomicUsize,
    working_sets: AtomicUsize,
    sides: AtomicUsize,
}

/// The stand-in agent: it answers `WorkingSet` with `listed`, once `gate` (if
/// there is one) is let go, and counts what it is sent.
fn stand_in(
    bridge: &Bridge,
    dir: &Path,
    listed: Vec<ChangedFile>,
    gate: Option<tokio::sync::oneshot::Receiver<()>>,
) -> (Link, Arc<Asked>) {
    let (op_tx, mut op_rx) = tokio::sync::mpsc::channel::<AgentOp>(64);
    let asked = Arc::new(Asked::default());
    let counts = Arc::clone(&asked);
    let gate = Mutex::new(gate);
    drop(bridge.run(async move {
        while let Some(op) = op_rx.recv().await {
            match op {
                AgentOp::WatchChanges { .. } => {
                    counts.watches.fetch_add(1, Ordering::SeqCst);
                }
                AgentOp::WorkingSet { reply, .. } => {
                    counts.working_sets.fetch_add(1, Ordering::SeqCst);
                    let held = gate.lock().unwrap().take();
                    if let Some(held) = held {
                        let _ = held.await;
                    }
                    let _ = reply.send(listed.clone());
                }
                AgentOp::FileSides { .. } => {
                    counts.sides.fetch_add(1, Ordering::SeqCst);
                }
                _ => {}
            }
        }
    }));
    let saver = Arc::new(Saver::new(
        agent::Config::default(),
        agent::Config::default(),
        agent::config_writer::ConfigWriter::new(dir.join("config.yaml")),
    ));
    let memory = capability_memory::MemoryCapability::with_file_backend(dir.join("sessions"));
    let link = Link {
        bridge: bridge.clone(),
        op_tx,
        memory: memory.session_memory(),
        saver,
    };
    (link, asked)
}

fn file(path: &str, added: usize) -> ChangedFile {
    ChangedFile {
        path: path.to_string(),
        kind: ChangeKind::Modified,
        added,
        removed: 0,
        writes: 1,
    }
}

fn told(session_id: &str, path: &str, file: Option<ChangedFile>) -> AgentEvent {
    AgentEvent::WorkingSetChanged {
        session_id: session_id.to_string(),
        change: ChangeEvent {
            path: path.to_string(),
            file,
        },
    }
}

/// `run_until_parked` with what the stand-in agent's runtime sent the window
/// delivered on this thread (`lulu_app::bridge::settle`).
fn settle(cx: &TestAppContext) {
    lulu_app::bridge::settle(|| cx.run_until_parked());
}

struct Window {
    session_view: gpui::Entity<SessionView>,
    window: gpui::WindowHandle<Shell>,
    asked: Arc<Asked>,
    _bridge: Bridge,
    _dir: tempfile::TempDir,
}

fn open(
    cx: &mut TestAppContext,
    listed: Vec<ChangedFile>,
    gate: Option<tokio::sync::oneshot::Receiver<()>>,
) -> Window {
    let dir = tempfile::tempdir().unwrap();
    let bridge = Bridge::new().unwrap();
    let (link, asked) = stand_in(&bridge, dir.path(), listed, gate);
    cx.update(|cx| {
        gpui_kit::init(cx);
        lulu_app::theme::install(cx);
    });
    let folder = dir.path().to_path_buf();
    let model: agent::ModelRef = "omlx:nemotron-3.5-lightning".parse().unwrap();
    let mut entity = None;
    let window = cx.add_window(|window, cx| {
        let mut shell = Shell::new(None, WindowState::default(), window, cx);
        let session_view = cx.new(|cx| {
            let facts = Facts::new(agent::Config::default(), Some(model));
            SessionView::new(Some(link), None, facts, folder.clone(), window, cx)
        });
        shell.adopt(session_view.clone(), folder, window, cx);
        entity = Some(session_view);
        shell
    });
    Window {
        session_view: entity.unwrap(),
        window,
        asked,
        _bridge: bridge,
        _dir: dir,
    }
}

impl Window {
    fn apply(&self, cx: &TestAppContext, events: Vec<AgentEvent>) {
        cx.update(|cx| {
            self.session_view
                .update(cx, |session_view, cx| session_view.apply_events(events, cx));
        });
    }

    fn paths(&self, cx: &TestAppContext) -> Vec<String> {
        cx.update(|cx| {
            self.session_view
                .read(cx)
                .change_rows()
                .iter()
                .map(|row| row.path.clone())
                .collect()
        })
    }

    fn settle(
        &self,
        cx: &TestAppContext,
        what: &str,
        mut done: impl FnMut(&Self, &TestAppContext) -> bool,
    ) {
        let start = Instant::now();
        loop {
            settle(cx);
            if done(self, cx) {
                return;
            }
            assert!(start.elapsed() < Duration::from_secs(5), "{what}");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// Open the Changes tab, as `⇧⌘O` on it does.
    fn open_changes(&self, cx: &TestAppContext) {
        let mut cx = cx.clone();
        self.window
            .update(&mut cx, |_, window, cx| {
                self.session_view.update(cx, |session_view, cx| {
                    session_view.open_pane(Tab::Changes, window, cx);
                });
            })
            .unwrap();
    }
}

#[gpui::test]
fn the_list_follows_what_the_agent_tells_and_is_asked_for_once(cx: &mut TestAppContext) {
    let window = open(cx, vec![file("a.rs", 1)], None);
    cx.update(|cx| {
        window.session_view.update(cx, |session_view, _| {
            session_view.set_sessions(Vec::new(), Some("s1".into()));
        });
    });
    // Knowing its session, the window watches it and reads the list, once.
    window.apply(cx, vec![AgentEvent::TurnIdle]);
    window.settle(cx, "the first read", |window, cx| {
        window.paths(cx) == ["a.rs"]
    });
    let asked = &window.asked;
    assert_eq!(asked.watches.load(Ordering::SeqCst), 1);
    assert_eq!(asked.working_sets.load(Ordering::SeqCst), 1);

    // A turn writes, a revert puts a file back: the rows move on the events.
    window.apply(
        cx,
        vec![
            told("s1", "b.rs", Some(file("b.rs", 4))),
            told("s1", "a.rs", Some(file("a.rs", 2))),
            told("s1", "c/d.rs", Some(file("c/d.rs", 1))),
            told("s1", "c.rs", Some(file("c.rs", 1))),
            told("s1", "b.rs", None),
            // Another session's record is not this window's.
            told("other", "z.rs", Some(file("z.rs", 1))),
            AgentEvent::TurnIdle,
        ],
    );
    assert_eq!(
        window.paths(cx),
        ["a.rs", "c/d.rs", "c.rs"],
        "the record's order: a folder's files before a file named like it"
    );
    cx.update(|cx| {
        let session_view = window.session_view.read(cx);
        assert_eq!(session_view.files_changed, 3, "the footer counts the rows");
        assert_eq!(session_view.change_rows()[0].added, 2, "a row is replaced");
    });
    window.apply(cx, vec![told("s1", "a.rs", None)]);
    assert_eq!(window.paths(cx), ["c/d.rs", "c.rs"]);

    // Nothing asked the record again, however many turns and events passed.
    window.apply(cx, vec![AgentEvent::TurnIdle]);
    settle(cx);
    assert_eq!(asked.working_sets.load(Ordering::SeqCst), 1, "no polling");
    assert_eq!(asked.watches.load(Ordering::SeqCst), 1);

    // Opening the tab is a cold read (a file may have changed under the
    // editor), and only that.
    window.open_changes(cx);
    window.settle(cx, "the cold read", |window, _| {
        window.asked.working_sets.load(Ordering::SeqCst) == 2
    });
    window.apply(cx, vec![told("s1", "e.rs", Some(file("e.rs", 1)))]);
    settle(cx);
    assert_eq!(asked.working_sets.load(Ordering::SeqCst), 2);
    assert!(window.paths(cx).contains(&"e.rs".to_string()));
}

/// The read answers as of when it was taken: what was told while it was out
/// is told again over it.
#[gpui::test]
fn a_change_heard_while_the_list_is_being_read_is_not_lost(cx: &mut TestAppContext) {
    let (release, gate) = tokio::sync::oneshot::channel();
    let window = open(cx, vec![file("a.rs", 1)], Some(gate));
    cx.update(|cx| {
        window.session_view.update(cx, |session_view, _| {
            session_view.set_sessions(Vec::new(), Some("s1".into()));
        });
    });
    window.apply(cx, vec![AgentEvent::TurnIdle]);
    window.settle(cx, "the read to be taken", |window, _| {
        window.asked.working_sets.load(Ordering::SeqCst) == 1
    });
    // While the list is out, a write is told.
    window.apply(cx, vec![told("s1", "b.rs", Some(file("b.rs", 3)))]);
    assert_eq!(window.paths(cx), ["b.rs"]);
    release.send(()).unwrap();
    // The agent answers from its own thread; the test scheduler must not be
    // running when it wakes the window.
    std::thread::sleep(Duration::from_millis(200));
    window.settle(cx, "the read to be shown", |window, cx| {
        window.paths(cx).len() == 2
    });
    assert_eq!(window.paths(cx), ["a.rs", "b.rs"]);
}

/// The record hears of its tools' writes, not of what a `bash` run did to a
/// file: only a turn that ran one is followed by a cold read.
#[gpui::test]
fn a_turn_that_ran_bash_is_followed_by_one_cold_read(cx: &mut TestAppContext) {
    let window = open(cx, vec![file("a.rs", 1)], None);
    cx.update(|cx| {
        window.session_view.update(cx, |session_view, _| {
            session_view.set_sessions(Vec::new(), Some("s1".into()));
        });
    });
    window.apply(cx, vec![AgentEvent::TurnIdle]);
    window.settle(cx, "the first read", |window, cx| {
        window.paths(cx) == ["a.rs"]
    });
    let reads = || window.asked.working_sets.load(Ordering::SeqCst);
    assert_eq!(reads(), 1);

    let turn = |cx: &mut TestAppContext, tool: &str| {
        cx.update(|cx| {
            window
                .session_view
                .update(cx, |session_view, cx| session_view.begin_turn("go", cx));
        });
        window.apply(
            cx,
            vec![
                AgentEvent::ToolStart {
                    name: tool.to_string(),
                    label: agent::ToolLabel {
                        verb: "Run".to_string(),
                        target: agent::model::LabelTarget::Text("x".to_string()),
                    },
                    args: serde_json::json!({}),
                    call_id: "c1".to_string(),
                },
                AgentEvent::ToolEnd {
                    call_id: "c1".to_string(),
                    result: "{}".to_string(),
                    held: None,
                },
                AgentEvent::Done {
                    input_tokens: 1,
                    output_tokens: 1,
                },
                AgentEvent::TurnIdle,
            ],
        );
    };
    turn(cx, "write");
    settle(cx);
    assert_eq!(reads(), 1, "a write is heard, not read");

    turn(cx, "bash");
    window.settle(cx, "the cold read", |window, _| {
        window.asked.working_sets.load(Ordering::SeqCst) == 2
    });
}
