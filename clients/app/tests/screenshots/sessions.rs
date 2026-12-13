//! Sessions and workspaces (`app.md` §13), headless: the Empty session and
//! Approval boards with the sidebar of two workspaces, what each session's
//! state shows, switching, a question or a finished turn in a session that is
//! not in front announced, and its Allow once and Deny reaching that session's
//! agent (a stand-in for it, and then the real one: two sessions in two
//! workspaces running a turn each at once against a loopback fake model).
#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]

use crate::Settle as _;
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use agent::capabilities_core::SessionMemory;
use agent::{AgentEvent, AgentOp, ApprovalAnswer};
use gpui_kit::component::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{px, size, App, AppContext as _, Entity, HeadlessAppContext, Window, WindowHandle};
use lulu_app::bridge::Bridge;
use lulu_app::facts::Facts;
use lulu_app::notify::{Kind, Record, Recorder};
use lulu_app::sessions::SessionRow;
use lulu_app::settings::Saver;
use lulu_app::views::{Env, Link, SessionView, Shell};
use lulu_app::window_state::WindowState;
use serde_json::json;

use super::boards::{capture, has, value_of, Beat};
use super::cards::{beats_to_the_question, click, press, render, wait_for, SHELL_RS};
use super::live::LiveWindow;

/// What a stand-in agent saw.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Seen {
    Answer(u64, ApprovalAnswer),
    Cancel,
    /// The stop a deny sends after its answer.
    CancelDenied,
    Chat(String),
    /// A config handed to the agent: the session it was for, how many
    /// renames came with it, and whether it carried a project's config.
    Reload {
        session: String,
        renames: usize,
        project: bool,
    },
}

/// An empty folder named `name` in the boards' temporary directory.
pub(crate) fn folder(name: &str) -> PathBuf {
    super::golden::emptied(&super::golden::scratch().join(name))
}

/// Where [`folder`] makes the folder `name`, for what is handed a folder the
/// scenario made and must not empty it again.
pub(crate) fn folder_dir(name: &str) -> PathBuf {
    super::golden::scratch().join(name)
}

fn facts() -> Facts {
    let model: agent::ModelRef = "omlx:nemotron-3.5-lightning".parse().unwrap();
    Facts::new(agent::Config::default(), Some(model))
}

/// The moment the boards' saved sessions are read at: the clock a held
/// window would show, so the days and the words below do not move.
pub(crate) fn board_now() -> chrono::DateTime<chrono::Utc> {
    lulu_app::clock::Clock::Still.now_utc()
}

/// How long before [`board_now`] a scripted row's words say it was used:
/// `now`, `5m ago`, `2h ago`, `yesterday` and `3d ago`.
fn ago(when: &str) -> chrono::Duration {
    let when = when.trim();
    if when == "yesterday" {
        return chrono::Duration::hours(26);
    }
    let figure = |suffix: &str| {
        when.strip_suffix(suffix)
            .and_then(|figure| figure.parse::<i64>().ok())
    };
    if let Some(minutes) = figure("m ago") {
        chrono::Duration::minutes(minutes)
    } else if let Some(hours) = figure("h ago") {
        chrono::Duration::hours(hours)
    } else if let Some(days) = figure("d ago") {
        chrono::Duration::days(days)
    } else {
        chrono::Duration::zero()
    }
}

/// Saved sessions as the memory capability lists them (an id, a title and a
/// time saved) read by the app's own code ([`lulu_app::sessions::rows`]): the
/// words and the group of days come from the timestamp, as in the window.
pub(crate) fn saved(list: &[(&str, &str, &str)]) -> Vec<SessionRow> {
    let now = board_now();
    let metas = list
        .iter()
        .map(|(id, title, when)| agent::capabilities_core::SessionMeta {
            id: (*id).to_string(),
            timestamp: (now - ago(when)).to_rfc3339(),
            model: String::new(),
            cwd: String::new(),
            turns: 1,
            title: Some((*title).to_string()),
            archived: false,
            pinned: None,
        })
        .collect();
    lulu_app::sessions::rows(metas, now, lulu_app::clock::Zone::Utc)
}

/// A scripted session in `path`, saved as `id`, on a still clock.
pub(crate) fn session(
    window: &mut Window,
    cx: &mut App,
    path: &Path,
    id: Option<&str>,
    link: Option<Link>,
) -> Entity<SessionView> {
    cx.new(|cx| {
        let mut ws = SessionView::new(link, None, facts(), path.to_path_buf(), window, cx);
        ws.hold_clock_still();
        ws.set_sessions(Vec::new(), id.map(str::to_string));
        ws
    })
}

/// A link to a stand-in agent: it answers the session reservation and writes
/// down what the permission capability's ops are.
fn stand_in(bridge: &Bridge) -> (Link, Arc<Mutex<Vec<Seen>>>) {
    let dir = super::golden::scratch().join("stand-in");
    std::fs::create_dir_all(&dir).unwrap();
    let saver = Arc::new(Saver::new(
        agent::Config::default(),
        agent::Config::default(),
        agent::config_writer::ConfigWriter::new(dir.join("config.yaml")),
    ));
    stand_in_with(bridge, saver)
}

/// [`stand_in`] on a saver of the test's.
fn stand_in_with(bridge: &Bridge, saver: Arc<Saver>) -> (Link, Arc<Mutex<Vec<Seen>>>) {
    let (op_tx, mut op_rx) = tokio::sync::mpsc::channel::<AgentOp>(64);
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&seen);
    drop(bridge.run(async move {
        while let Some(op) = op_rx.recv().await {
            let note = match op {
                AgentOp::ReserveSessionId { reply, .. } => {
                    let _ = reply.send(Ok("s-new".to_string()));
                    continue;
                }
                AgentOp::ApprovalResponse {
                    approval_id,
                    answer,
                } => Seen::Answer(approval_id, answer),
                AgentOp::Cancel => Seen::Cancel,
                AgentOp::CancelDenied => Seen::CancelDenied,
                AgentOp::Chat { text, .. } => Seen::Chat(text),
                AgentOp::ReloadConfig {
                    cfg,
                    renames,
                    session_id,
                    reply,
                } => {
                    let note = Seen::Reload {
                        session: session_id,
                        renames: renames.len(),
                        project: cfg.project_instructions.is_some(),
                    };
                    let _ = reply.send(Ok(cfg.model.clone()));
                    note
                }
                _ => continue,
            };
            log.lock().unwrap().push(note);
        }
    }));
    let dir = super::golden::scratch().join("stand-in");
    std::fs::create_dir_all(&dir).unwrap();
    let memory = capability_memory::MemoryCapability::with_file_backend(dir.join("sessions"));
    let link = Link {
        bridge: bridge.clone(),
        op_tx,
        memory: memory.handle(),
        saver,
    };
    (link, seen)
}

/// The question the second workspace's board session asks.
pub(crate) fn bridge_question(approval_id: u64) -> Vec<AgentEvent> {
    vec![
        super::boards::run("c9", "cargo test -p coco-mcp"),
        AgentEvent::ApprovalRequest {
            approval_id,
            tool_name: "bash".to_string(),
            label: agent::capabilities_core::tool_label(
                "bash",
                &json!({"command": "cargo test -p coco-mcp"}),
            ),
            args: json!({"command": "cargo test -p coco-mcp"}),
            call_id: "c9".to_string(),
            session_rule: Some("cargo test".to_string()),
            findings: Vec::new(),
        },
    ]
}

/// A window of scripted sessions over a [`Shell`] with the boards' two
/// workspaces in its sidebar.
pub(crate) struct Rig {
    pub(crate) handle: WindowHandle<Root>,
    pub(crate) shell: Entity<Shell>,
    pub(crate) sessions: Vec<Entity<SessionView>>,
    pub(crate) record: Rc<RefCell<Record>>,
}

/// Open a window `width` wide over the sessions `wire` makes, listed under the
/// boards' two workspaces, with `front` in front.
pub(crate) fn rig(
    cx: &mut HeadlessAppContext,
    width: f32,
    front: usize,
    active: bool,
    real: Option<Env>,
    wire: impl FnOnce(&mut Window, &mut App) -> Vec<Entity<SessionView>>,
) -> Rig {
    let recorder = Recorder::default();
    let record = Rc::clone(&recorder.0);
    // The scenario asked for its folders before it asked for the window; they
    // are only named here (a scenario that made no coco folder names a path
    // that may not exist).
    let (lulu, coco) = (super::boards::repo_dir(), folder_dir("coco-mcp-inspector"));
    let mut out = None;
    let handle = cx
        .open_window(size(px(width), px(900.)), |window, cx| {
            let sessions = wire(window, cx);
            let scripted = real.is_none();
            let env = real;
            let shell = cx.new(|cx| {
                let mut shell = Shell::new(env, WindowState::default(), window, cx);
                // The lists a real window reads are as old as they are.
                if scripted {
                    shell.hold_clock_still();
                }
                shell.set_poster(Box::new(recorder));
                if scripted {
                    shell.set_saved(
                        &lulu,
                        saved(&[
                            ("s-run", "Shell card says esc skip", "just now"),
                            ("s-1", "Chips take syn_* colours", "yesterday"),
                            ("s-2", "Long paste as a chip", "2d ago"),
                        ]),
                        Some("main".to_string()),
                    );
                    shell.set_saved(
                        &coco,
                        saved(&[
                            ("s-bridge", "Refactor the bridge", "1h ago"),
                            ("s-3", "Headless screenshot flows", "3d ago"),
                        ]),
                        Some("bridge-rewrite".to_string()),
                    );
                }
                for (at, ws) in sessions.iter().enumerate() {
                    // A session in a worktree is listed under its workspace.
                    let folder = ws.read(cx).folder().to_path_buf();
                    let path =
                        agent::worktree::of_cwd(&folder).map_or(folder, |(workspace, _)| workspace);
                    if at == 0 && !scripted {
                        shell.adopt_first(ws.clone(), path, window, cx);
                    } else {
                        shell.adopt(ws.clone(), path, window, cx);
                    }
                }
                shell.switch_to(front, window, cx);
                shell
            });
            out = Some((shell.clone(), sessions));
            cx.new(|cx| Root::new(shell, window, cx))
        })
        .unwrap();
    let (shell, sessions) = out.unwrap();
    cx.update(|cx| {
        lulu_app::keymap::bind(cx);
        shell.update(cx, |shell, cx| shell.set_active(active, cx));
    });
    render(cx, handle);
    Rig {
        handle,
        shell,
        sessions,
        record,
    }
}

impl Rig {
    /// Play `events` into session `at`.
    pub(crate) fn play(&self, cx: &mut HeadlessAppContext, at: usize, events: Vec<AgentEvent>) {
        cx.update(|cx| {
            self.sessions[at].update(cx, |ws, cx| ws.apply_events(events, cx));
        });
        render(cx, self.handle);
    }

    pub(crate) fn begin(&self, cx: &mut HeadlessAppContext, at: usize, prompt: &str) {
        cx.update(|cx| {
            self.sessions[at].update(cx, |ws, cx| ws.begin_turn(prompt, cx));
        });
        render(cx, self.handle);
    }

    pub(crate) fn front(&self, cx: &mut HeadlessAppContext) -> usize {
        cx.update(|cx| self.shell.read(cx).sessions().front_index())
    }

    /// The row at `at` of the Needs you section: its title and its meta.
    pub(crate) fn needs_row(&self, cx: &mut HeadlessAppContext, at: usize) -> (String, String) {
        let label = cx
            .update_window(self.handle.into(), |_, window, _| {
                window
                    .try_find(("needs-session", at))
                    .and_then(|found| found.label().map(ToString::to_string))
            })
            .unwrap()
            .unwrap_or_default();
        (label, value_of(cx, self.handle, ("needs-session", at)))
    }

    /// The workspace the row at `at` of Needs you names: the text of its label,
    /// empty where the row draws none (the rail).
    pub(crate) fn needs_workspace(&self, cx: &mut HeadlessAppContext, at: usize) -> String {
        cx.update_window(self.handle.into(), |_, window, _| {
            window
                .try_find(("needs-workspace", at))
                .and_then(|found| found.label().map(ToString::to_string))
        })
        .unwrap()
        .unwrap_or_default()
    }

    pub(crate) fn row(&self, cx: &mut HeadlessAppContext, at: usize) -> (String, String) {
        let label = cx
            .update_window(self.handle.into(), |_, window, _| {
                window
                    .try_find(("session", at))
                    .and_then(|found| found.label().map(ToString::to_string))
            })
            .unwrap()
            .unwrap_or_default();
        (label, value_of(cx, self.handle, ("session", at)))
    }
}

// -- the Empty session board ----------------------------------------------------

/// The Empty session board (§9.16, §11): two workspaces in the sidebar, one
/// session running and one waiting in the other; the welcome, the composer in
/// the middle of the column with its tray, the setup row over it and two
/// chips under it; the keys that reach the chips; and the composer at the
/// bottom, the setup row gone, once the first message goes.
#[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
pub(crate) fn empty_board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let (lulu, coco) = (super::boards::repo(), folder("coco-mcp-inspector"));
    // What the empty session offers is read from the workspace, not set:
    // sessions saved through the memory capability, the last of which has an
    // io record of three files. A justfile is offered nothing for.
    std::fs::write(lulu.join("justfile"), "verify:\n    cargo test\n").unwrap();
    let store = tempfile::tempdir().unwrap();
    let bridge = Bridge::new().unwrap();
    let memory_capability = Arc::new(capability_memory::MemoryCapability::with_file_backend(
        store.path().join("sessions"),
    ));
    let memory = memory_capability.handle();
    // Oldest first, a second apart, so that the list is in this order.
    for (id, title, cwd) in [
        ("s-3", "Headless screenshot flows", &coco),
        ("s-bridge", "Refactor the bridge", &coco),
        ("s-2", "Long paste as a chip", &lulu),
        ("s-1", "Chips take syn_* colours", &lulu),
        ("s-run", "Shell card says esc skip", &lulu),
    ] {
        save_session(&bridge, &memory, id, title, cwd);
        std::thread::sleep(Duration::from_millis(1100));
    }
    let layout = memory.layout("s-run").expect("a layout");
    let changes = lulu.join(&layout.changes);
    std::fs::create_dir_all(&changes).unwrap();
    // The record counts the files that are on disk, so the board makes them.
    let changed = [
        "clients/cli/src/tui/shell.rs",
        "clients/cli/src/tui/tests.rs",
        "docs/design/tui.md",
    ];
    for file in changed {
        let path = lulu.join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, "changed\n").unwrap();
    }
    let lines: Vec<String> = changed
        .iter()
        .map(|file| json!({"op": "begin", "path": lulu.join(file), "base": null}).to_string())
        .collect();
    std::fs::write(changes.join("index.jsonl"), lines.join("\n") + "\n").unwrap();

    let saver = Arc::new(Saver::new(
        agent::Config::default(),
        agent::Config::default(),
        agent::config_writer::ConfigWriter::new(store.path().join("config.yaml")),
    ));
    let fleet = lulu_app::fleet::Fleet::new(
        memory_capability,
        capability_mcp::register(),
        Arc::clone(&saver),
        agent::StorageDirs::at(store.path()),
        &lulu,
    );
    let env = Env {
        fleet,
        bridge,
        memory: Arc::clone(&memory),
        saver,
        state_path: None,
    };
    let rig = rig(&mut cx, 1440., 0, false, Some(env), |window, cx| {
        let empty = session(window, cx, &lulu, None, None);
        // The session that runs, and the one in the other workspace that
        // waits on you: both were doing it before the window drew them.
        let running = session(window, cx, &lulu, Some("s-run"), None);
        running.update(cx, |ws, cx| {
            ws.begin_turn("make the shell card say skip", cx);
            ws.apply_events(vec![super::boards::read("c1", SHELL_RS)], cx);
        });
        let waiting = session(window, cx, &coco, Some("s-bridge"), None);
        waiting.update(cx, |ws, cx| {
            ws.begin_turn("refactor the bridge", cx);
            ws.apply_events(bridge_question(3), cx);
        });
        vec![empty, running, waiting]
    });
    // The sidebar's lists and the starters arrive from the memory capability
    // and the workspace, off the window's thread.
    wait_for(&mut cx, rig.handle, "the lists and the starters", |cx| {
        cx.update(|cx| {
            let shell = rig.shell.read(cx);
            shell.lists().groups().len() == 2
                && shell.lists().groups()[0].saved.len() == 3
                && shell.lists().groups()[1].saved.len() == 2
                && rig.sessions[0].read(cx).welcome().starters().chips.len() == 1
        })
    });
    let offered = cx.update(|cx| rig.sessions[0].read(cx).welcome().starters().clone());
    assert_eq!(
        offered.chips[0].text(),
        "Review the 3 files the last session changed",
        "from the io record of the last session: nothing else is offered"
    );

    // The welcome: no transcript, the setup row over the composer and its
    // tray, and the chips under it, without Pick up or any group label.
    for part in [
        "empty-session",
        "setup",
        "setup-workspace",
        "setup-worktree",
        "composer",
        "tray",
        "starters",
    ] {
        assert!(has(&mut cx, rig.handle, part), "{part} is drawn");
    }
    assert!(
        !has(&mut cx, rig.handle, "transcript"),
        "no transcript yet: the welcome is the empty session's"
    );
    assert!(!has(&mut cx, rig.handle, "pick-up"), "no Pick up");
    assert!(has(&mut cx, rig.handle, ("starter", 0_usize)), "the chip");
    assert!(!has(&mut cx, rig.handle, ("starter", 1_usize)), "one chip");
    assert_welcome_is_centred(&mut cx, rig.handle);

    // The sidebar: two workspaces with their branches, each session with the
    // state its agent is in.
    for part in [
        ("group", 0_usize),
        ("group", 1),
        ("new-session", 0),
        ("new-session", 1),
    ] {
        assert!(has(&mut cx, rig.handle, part), "{part:?}");
    }
    let rows: Vec<(String, String)> = (0..6).map(|at| rig.row(&mut cx, at)).collect();
    let words = |at: usize| (rows[at].0.as_str(), rows[at].1.as_str());
    // One list by last activity: the session that runs is on top of its
    // workspace, the empty one (in front, made at the start) after it.
    assert_eq!(words(0), ("Shell card says esc skip", "running"));
    assert_eq!(
        words(1),
        ("New session", "now"),
        "the empty session in front"
    );
    // What waits on you is Needs you's first row, and its workspace's own.
    assert_eq!(
        rig.needs_row(&mut cx, 0),
        (
            "Refactor the bridge".to_string(),
            "waiting on you".to_string()
        )
    );
    assert_eq!(rig.needs_workspace(&mut cx, 0), "coco-mcp-inspector");
    assert!(!has(&mut cx, rig.handle, ("needs-session", 1_usize)));
    assert_eq!(rows[2].0, "Chips take syn_* colours");
    assert_eq!(rows[3].0, "Long paste as a chip");
    assert_eq!(words(4), ("Refactor the bridge", "waiting on you"));
    assert_eq!(rows[5].0, "Headless screenshot flows");
    capture(
        &mut cx,
        rig.handle,
        out,
        if dark {
            "app-empty-dark"
        } else {
            "app-empty-light"
        },
    );
    if !dark {
        return;
    }

    // The keys: `tab` from the composer to the chip, `esc` (or `tab`) back to
    // the composer.
    let lit = |cx: &mut HeadlessAppContext| -> Option<usize> {
        cx.update_window(rig.handle.into(), |_, window, _| {
            (window.find(("starter", 0_usize)).selected() == Some(true)).then_some(0)
        })
        .unwrap()
    };
    assert_eq!(lit(&mut cx), None, "the composer holds the keyboard");
    press(&mut cx, rig.handle, "tab");
    assert_eq!(lit(&mut cx), Some(0), "tab goes to the chip");
    press(&mut cx, rig.handle, "escape");
    assert_eq!(lit(&mut cx), None, "esc returns to the composer");
    press(&mut cx, rig.handle, "tab");
    press(&mut cx, rig.handle, "tab");
    assert_eq!(
        lit(&mut cx),
        None,
        "tab from a chip is back to the composer"
    );

    // A chip sends its message. The first one ends the welcome: the setup row
    // goes, the transcript takes the column and the composer is at its
    // bottom, as wide as the capped column the welcome block already was.
    let before = placed(&mut cx, rig.handle);
    press(&mut cx, rig.handle, "tab");
    press(&mut cx, rig.handle, "enter");
    assert!(
        !has(&mut cx, rig.handle, "empty-session"),
        "the first message replaces the welcome with the transcript"
    );
    assert!(!has(&mut cx, rig.handle, "setup"), "the setup row is gone");
    assert!(!has(&mut cx, rig.handle, "starters"), "so are the chips");
    assert!(has(&mut cx, rig.handle, "transcript"));
    assert!(has(&mut cx, rig.handle, "composer"));
    let after = placed(&mut cx, rig.handle);
    assert!(
        after[0][1] > before[0][1] + 100.,
        "the composer went down to the bottom: {before:?} then {after:?}"
    );
    assert_eq!(
        (after[0][0], after[0][2]),
        (before[0][0], before[0][2]),
        "and keeps the welcome block's place and width, the capped column's: {before:?} then {after:?}"
    );
    cx.update(|cx| {
        let ws = rig.sessions[0].read(cx);
        let turns = ws.conversation.turns();
        assert_eq!(
            turns[0].message,
            Some(
                "Review what the last session changed: \
                 clients/cli/src/tui/shell.rs, clients/cli/src/tui/tests.rs and 1 more."
            ),
            "the chip's message is what was sent"
        );
    });
}

/// The welcome's block is one column, 760 px wide at most, in the middle of
/// the centre column and a little above its middle; the setup row is over the
/// composer and the chips under it, and both line up with its box.
fn assert_welcome_is_centred(cx: &mut HeadlessAppContext, handle: WindowHandle<Root>) {
    let [row, composer, chips, centre] = cx
        .update_window(handle.into(), |_, window, _| {
            ["setup", "composer", "starters", "empty-session"].map(|id| {
                let bounds = window.find(id).bounds();
                [
                    bounds.origin.x.as_f32(),
                    bounds.origin.y.as_f32(),
                    bounds.size.width.as_f32(),
                    bounds.size.height.as_f32(),
                ]
            })
        })
        .unwrap();
    assert!(
        composer[2] <= 760.5 && composer[2] > 700.,
        "the composer is the block's width: {composer:?}"
    );
    let middle = centre[0] + centre[2] / 2.;
    assert!(
        (composer[0] + composer[2] / 2. - middle).abs() < 1.,
        "centred across: {composer:?} in {centre:?}"
    );
    let block_middle = (row[1] + chips[1] + chips[3]) / 2.;
    let column_middle = centre[1] + centre[3] / 2.;
    assert!(
        block_middle < column_middle && block_middle > column_middle - 120.,
        "a little above the middle: {block_middle} of {column_middle}"
    );
    assert!(
        row[1] + row[3] <= composer[1] + 1.,
        "the setup row is over the composer: {row:?} {composer:?}"
    );
    assert!(
        chips[1] >= composer[1] + composer[3] - 1.,
        "the chips are under it: {chips:?} {composer:?}"
    );
    assert!(
        // The row is as wide as the block, 16 px of margin each side of the box.
        (row[0] + 16. - composer[0]).abs() < 1. && (row[2] - 32. - composer[2]).abs() < 1.,
        "the row spans the composer's box: {row:?} {composer:?}"
    );
}

/// Where the composer and its tray are, as (x, y, width, height) each.
fn placed(cx: &mut HeadlessAppContext, handle: WindowHandle<Root>) -> [[f32; 4]; 2] {
    cx.update_window(handle.into(), |_, window, _| {
        ["composer", "tray"].map(|id| {
            let bounds = window.find(id).bounds();
            [
                bounds.origin.x.as_f32(),
                bounds.origin.y.as_f32(),
                bounds.size.width.as_f32(),
                bounds.size.height.as_f32(),
            ]
        })
    })
    .unwrap()
}

/// A session saved through the memory capability: your first words, an
/// answer.
pub(crate) fn save_session(
    bridge: &Bridge,
    memory: &Arc<dyn SessionMemory>,
    id: &str,
    title: &str,
    cwd: &Path,
) {
    let memory = Arc::clone(memory);
    let (id, title, cwd) = (
        id.to_string(),
        title.to_string(),
        cwd.to_string_lossy().into_owned(),
    );
    bridge
        .block_on_for(Duration::from_secs(30), async move {
            let messages = vec![
                agent::model::Message::user(title),
                agent::model::Message::assistant_text("Done."),
            ];
            // Saved as another process would: nothing is left held.
            let saved = memory.save_transcript(&id, &messages, "fake", &cwd).await;
            memory.let_go_session(&id);
            saved
        })
        .unwrap()
        .unwrap();
}

// -- the Approval board ---------------------------------------------------------

/// The Approval board (§9.11, §11): this session's question as a card, the
/// sidebar marking it and another workspace's session as waiting, and that
/// session's question announced with Allow once / Deny / Open session.
pub(crate) fn approval_board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let lulu = super::boards::repo();
    let file = lulu.join(SHELL_RS);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, super::boards::KEYS_BEFORE).unwrap();
    let coco = folder("coco-mcp-inspector");
    let rig = rig(&mut cx, 1440., 0, true, None, |window, cx| {
        let here = session(window, cx, &lulu, Some("s-run"), None);
        let there = session(window, cx, &coco, Some("s-bridge"), None);
        there.update(cx, |ws, cx| ws.begin_turn("refactor the bridge", cx));
        vec![here, there]
    });
    rig.begin(&mut cx, 0, "the shell card should say esc skip");
    // The edit this session asks about, as the Approval board has it.
    let beats = beats_to_the_question();
    for beat in beats {
        match beat {
            Beat::Events(events) => rig.play(&mut cx, 0, events),
            Beat::Wait(by) => {
                cx.update(|cx| rig.sessions[0].update(cx, |ws, _| ws.advance_clock(by)));
            }
        }
    }
    assert!(has(&mut cx, rig.handle, "question"), "the card");
    assert!(
        rig.shell_announced(&mut cx).is_empty(),
        "the session in front asks on its own card, not in a notification"
    );
    // The other workspace's session asks.
    rig.play(&mut cx, 1, bridge_question(3));

    let (here, there) = (rig.row(&mut cx, 0), rig.row(&mut cx, 3));
    assert_eq!(
        here,
        (
            "Shell card says esc skip".to_string(),
            "waiting on you".to_string()
        )
    );
    assert_eq!(
        there,
        (
            "Refactor the bridge".to_string(),
            "waiting on you".to_string()
        )
    );
    let announced = rig.shell_announced(&mut cx);
    assert_eq!(announced.len(), 1, "{announced:?}");
    assert_eq!(
        announced[0].title,
        "coco-mcp-inspector · Refactor the bridge"
    );
    assert!(
        announced[0]
            .body
            .starts_with("Run a command? cargo test -p coco-mcp"),
        "{}",
        announced[0].body
    );
    assert_eq!(announced[0].kind, Kind::Question { approval_id: 3 });
    for button in ["allow-once", "deny", "open"] {
        assert!(
            has(&mut cx, rig.handle, format!("announce-2-{button}")),
            "{button}"
        );
    }
    assert_eq!(rig.record.borrow().badge, 2, "both sessions wait on you");
    assert!(
        rig.record.borrow().up.is_empty(),
        "with the window in front the system says nothing"
    );
    capture(
        &mut cx,
        rig.handle,
        out,
        &super::golden::named("app-approval-sessions", dark),
    );
}

impl Rig {
    fn shell_announced(&self, cx: &mut HeadlessAppContext) -> Vec<lulu_app::notify::Notice> {
        cx.update(|cx| {
            self.shell
                .read(cx)
                .announcements()
                .announced()
                .into_iter()
                .cloned()
                .collect()
        })
    }
}

// -- states and switching -------------------------------------------------------

/// Each state beside a session's name, from its agent's state; `⌘1…9`; what a
/// session keeps while another is in front.
pub(crate) fn states_and_switching(mut cx: HeadlessAppContext) {
    let (lulu, coco) = (super::boards::repo(), folder("coco-mcp-inspector"));
    let rig = rig(&mut cx, 1440., 0, true, None, |window, cx| {
        vec![
            session(window, cx, &lulu, None, None),
            session(window, cx, &lulu, Some("s-run"), None),
            session(window, cx, &coco, Some("s-bridge"), None),
            session(window, cx, &coco, Some("s-3"), None),
            session(window, cx, &lulu, Some("s-1"), None),
        ]
    });
    // Running, waiting, done (a turn ended while nobody looked) and stopped
    // early (a turn ended in a problem).
    rig.begin(&mut cx, 1, "make the shell card say skip");
    rig.play(&mut cx, 1, vec![super::boards::read("c1", SHELL_RS)]);
    rig.begin(&mut cx, 2, "refactor the bridge");
    rig.play(&mut cx, 2, bridge_question(3));
    rig.begin(&mut cx, 3, "headless screenshot flows");
    rig.play(
        &mut cx,
        3,
        vec![
            super::boards::text("Done."),
            AgentEvent::Done {
                input_tokens: 100,
                output_tokens: 10,
            },
            AgentEvent::TurnIdle,
        ],
    );
    rig.begin(&mut cx, 4, "chips take syntax colours");
    rig.play(
        &mut cx,
        4,
        vec![
            AgentEvent::Error {
                message: "connection refused".to_string(),
                source: agent::AgentErrorSource::Run,
            },
            AgentEvent::TurnIdle,
        ],
    );
    // Rows in the sidebar's order: the lulu group's unsaved session first,
    // then its saved ones; then the coco group's.
    let order = |cx: &mut HeadlessAppContext| -> Vec<(String, String)> {
        (0..6).map(|at| rig.row(cx, at)).collect()
    };
    let rows = order(&mut cx);
    assert_eq!(rows[0].1, "now", "an empty session has nothing to say");
    assert_eq!(rows[1].1, "running");
    assert_eq!(rows[2].1, "stopped early", "{rows:?}");
    assert_eq!(rows[3].1, "2 days ago");
    assert_eq!(rows[4].1, "waiting on you");
    assert_eq!(rows[5].1, "done", "{rows:?}");
    // The one in front is marked.
    assert_eq!(
        cx.update_window(rig.handle.into(), |_, window, _| window
            .try_find(("session", 0_usize))
            .and_then(|found| found.selected()))
            .unwrap(),
        Some(true)
    );
    assert_eq!(rig.record.borrow().badge, 1, "one waits on you");

    // Something is typed and the pane opened in the first session...
    cx.update_window(rig.handle.into(), |_, window, cx| {
        rig.sessions[0].update(cx, |ws, cx| {
            ws.set_composer_text("half a message", window, cx);
        });
    })
    .unwrap();
    press(&mut cx, rig.handle, "shift-cmd-o");
    cx.update(|cx| assert!(rig.sessions[0].read(cx).pane_open()));

    // ...`⌘2` brings the second row's session forward: the running one.
    press(&mut cx, rig.handle, "cmd-2");
    assert_eq!(rig.front(&mut cx), 1);
    cx.update(|cx| {
        assert!(
            rig.sessions[1].read(cx).conversation.running(),
            "it kept running"
        );
        assert!(
            !rig.sessions[1].read(cx).pane_open(),
            "the pane is the first one's"
        );
        assert_eq!(rig.sessions[1].read(cx).composer_text(cx), "");
    });
    // `⌘6` is the done session: looking at it ends `done`.
    press(&mut cx, rig.handle, "cmd-6");
    assert_eq!(rig.front(&mut cx), 3);
    assert_eq!(
        rig.row(&mut cx, 5).1,
        "3 days ago",
        "looked at, it says when it was used again"
    );
    // `⌘1` is back where the text and the pane were left.
    press(&mut cx, rig.handle, "cmd-1");
    assert_eq!(rig.front(&mut cx), 0);
    cx.update(|cx| {
        assert_eq!(rig.sessions[0].read(cx).composer_text(cx), "half a message");
        assert!(rig.sessions[0].read(cx).pane_open());
    });
    // A place with no session is nothing.
    press(&mut cx, rig.handle, "cmd-9");
    assert_eq!(rig.front(&mut cx), 0);
}

// -- announcing -----------------------------------------------------------------

/// A question in a session that is not in front reaches the person as a card
/// or a system notification; Allow once and Deny answer it in that session's
/// agent, through the permission capability's ops, and only the question the
/// notification was about.
pub(crate) fn answers_from_afar(mut cx: HeadlessAppContext) {
    let bridge = Bridge::new().unwrap();
    let (link, seen) = stand_in(&bridge);
    let (lulu, coco) = (super::boards::repo(), folder("coco-mcp-inspector"));
    let rig = rig(&mut cx, 1440., 0, true, None, |window, cx| {
        vec![
            session(window, cx, &lulu, None, None),
            session(window, cx, &coco, Some("s-bridge"), Some(link)),
        ]
    });
    let said = |seen: &Arc<Mutex<Vec<Seen>>>| seen.lock().unwrap().clone();
    rig.begin(&mut cx, 1, "refactor the bridge");

    // Allow once, from the card.
    rig.play(&mut cx, 1, bridge_question(1));
    assert_eq!(rig.shell_announced(&mut cx).len(), 1);
    assert_eq!(rig.front(&mut cx), 0, "nothing came to the front by itself");
    click(&mut cx, rig.handle, "announce-2-allow-once");
    wait_for(&mut cx, rig.handle, "the agent to hear the answer", |_| {
        !said(&seen).is_empty()
    });
    assert_eq!(said(&seen), [Seen::Answer(1, ApprovalAnswer::AllowOnce)]);
    assert!(rig.shell_announced(&mut cx).is_empty(), "the card is gone");
    cx.update(|cx| assert!(rig.sessions[1].read(cx).conversation.question.is_none()));
    assert_eq!(rig.record.borrow().badge, 0);
    assert_eq!(rig.front(&mut cx), 0, "answering does not switch");

    // Deny, from the card: the answer, then the stop.
    rig.play(&mut cx, 1, bridge_question(2));
    click(&mut cx, rig.handle, "announce-2-deny");
    wait_for(&mut cx, rig.handle, "the denial", |_| {
        said(&seen).len() >= 3
    });
    assert_eq!(
        said(&seen)[1..],
        [Seen::Answer(2, ApprovalAnswer::Deny), Seen::CancelDenied]
    );

    // Open session switches and answers nothing.
    rig.begin(&mut cx, 1, "again");
    rig.play(&mut cx, 1, bridge_question(3));
    click(&mut cx, rig.handle, "announce-2-open");
    assert_eq!(rig.front(&mut cx), 1);
    assert_eq!(said(&seen).len(), 3, "nothing was answered for you");
    assert!(rig.shell_announced(&mut cx).is_empty());
    // The question is on the session's own card now, still waiting.
    cx.update(|cx| assert!(rig.sessions[1].read(cx).conversation.question.is_some()));
    press(&mut cx, rig.handle, "y");
    wait_for(&mut cx, rig.handle, "the answer on its own card", |_| {
        said(&seen).len() >= 4
    });
    assert_eq!(said(&seen)[3], Seen::Answer(3, ApprovalAnswer::AllowOnce));

    // A notice answers the question it was about and no other: the
    // question moved on, and a later one is not answered by an old press.
    press(&mut cx, rig.handle, "cmd-1");
    rig.begin(&mut cx, 1, "and again");
    rig.play(&mut cx, 1, bridge_question(4));
    let old = Kind::Question { approval_id: 3 };
    cx.update_window(rig.handle.into(), |_, window, cx| {
        rig.shell.update(cx, |shell, cx| {
            shell.respond(2, old, lulu_app::notify::Action::AllowOnce, window, cx);
        });
    })
    .unwrap();
    render(&mut cx, rig.handle);
    std::thread::sleep(Duration::from_millis(100));
    cx.settle();
    assert_eq!(said(&seen).len(), 4, "an old notice answers nothing");
    cx.update(|cx| {
        let waiting = rig.sessions[1].read(cx).conversation.question.as_ref();
        assert_eq!(waiting.map(|q| q.approval_id), Some(4), "still waiting");
    });

    // The question goes away by itself (the turn moved on): so does its card.
    rig.play(&mut cx, 1, vec![AgentEvent::TurnIdle]);
    assert!(rig.shell_announced(&mut cx).is_empty());

    // The window behind: the system's notification, with the same buttons.
    cx.update(|cx| {
        rig.shell
            .update(cx, |shell, cx| shell.set_active(false, cx));
    });
    rig.begin(&mut cx, 1, "once more");
    rig.play(&mut cx, 1, bridge_question(5));
    assert!(
        rig.shell_announced(&mut cx).is_empty(),
        "no card in a hidden window"
    );
    let up = rig.record.borrow().up.clone();
    assert_eq!(up.len(), 1, "{up:?}");
    assert_eq!(
        up[0].tag(),
        lulu_app::notify::tag(2, Kind::Question { approval_id: 5 })
    );
    assert_eq!(
        up[0].actions(),
        [
            lulu_app::notify::Action::AllowOnce,
            lulu_app::notify::Action::Deny,
            lulu_app::notify::Action::Open
        ]
    );
    assert_eq!(rig.record.borrow().badge, 1);
    cx.update_window(rig.handle.into(), |_, window, cx| {
        rig.shell.update(cx, |shell, cx| {
            shell.respond(
                2,
                Kind::Question { approval_id: 5 },
                lulu_app::notify::Action::AllowOnce,
                window,
                cx,
            );
        });
    })
    .unwrap();
    wait_for(&mut cx, rig.handle, "the system's Allow once", |_| {
        said(&seen).len() >= 5
    });
    assert_eq!(said(&seen)[4], Seen::Answer(5, ApprovalAnswer::AllowOnce));
    assert!(
        rig.record.borrow().up.is_empty(),
        "taken back once answered"
    );
    assert_eq!(rig.record.borrow().badge, 0);
}

/// A turn that finishes in a session that is not in front says so; looking at
/// it ends `done`.
pub(crate) fn finished_in_the_background(mut cx: HeadlessAppContext) {
    let (lulu, coco) = (super::boards::repo(), folder("coco-mcp-inspector"));
    let rig = rig(&mut cx, 1440., 0, true, None, |window, cx| {
        vec![
            session(window, cx, &lulu, None, None),
            session(window, cx, &coco, Some("s-bridge"), None),
        ]
    });
    rig.begin(&mut cx, 1, "refactor the bridge");
    assert_eq!(rig.row(&mut cx, 4).1, "running");
    rig.play(
        &mut cx,
        1,
        vec![
            super::boards::text("The bridge is refactored. It hands calls over."),
            AgentEvent::Done {
                input_tokens: 10,
                output_tokens: 2,
            },
            AgentEvent::TurnIdle,
        ],
    );
    assert_eq!(rig.row(&mut cx, 4).1, "done");
    let cards = rig.shell_announced(&mut cx);
    assert_eq!(cards.len(), 1, "{cards:?}");
    assert_eq!(cards[0].kind, Kind::Finished);
    assert_eq!(cards[0].body, "The bridge is refactored.");
    assert_eq!(
        lulu_app::notify::Notice::actions(&cards[0]),
        [lulu_app::notify::Action::Open]
    );
    click(&mut cx, rig.handle, "announce-2-open");
    assert_eq!(rig.front(&mut cx), 1);
    assert!(rig.shell_announced(&mut cx).is_empty());
    assert_eq!(
        value_of(&mut cx, rig.handle, ("session", 4_usize)),
        "1h ago",
        "looked at, done is over"
    );
}

// -- what nobody was looking at ------------------------------------------------------

/// A question asked while its session was in front is announced once the
/// session is left, or the window goes behind: nobody was told of it before.
pub(crate) fn a_question_left_behind_is_announced(mut cx: HeadlessAppContext) {
    let (lulu, coco) = (super::boards::repo(), folder("coco-mcp-inspector"));
    let rig = rig(&mut cx, 1440., 1, true, None, |window, cx| {
        vec![
            session(window, cx, &lulu, None, None),
            session(window, cx, &coco, Some("s-bridge"), None),
        ]
    });
    // The second session is in front and asks: its own card is the notice.
    rig.begin(&mut cx, 1, "refactor the bridge");
    rig.play(&mut cx, 1, bridge_question(1));
    assert!(rig.shell_announced(&mut cx).is_empty());
    // The first comes forward: the question is left unanswered and unseen,
    // so it is announced now.
    press(&mut cx, rig.handle, "cmd-1");
    let cards = rig.shell_announced(&mut cx);
    assert_eq!(cards.len(), 1, "{cards:?}");
    assert_eq!(cards[0].kind, Kind::Question { approval_id: 1 });
    // And not twice.
    press(&mut cx, rig.handle, "cmd-1");
    assert_eq!(rig.shell_announced(&mut cx).len(), 1);

    // Back in front, looked at: the card goes. The window goes behind, with
    // the question still waiting: the system is told.
    press(&mut cx, rig.handle, "cmd-5");
    assert!(rig.shell_announced(&mut cx).is_empty());
    assert_eq!(rig.front(&mut cx), 1);
    cx.update(|cx| {
        rig.shell
            .update(cx, |shell, cx| shell.set_active(false, cx));
    });
    let up = rig.record.borrow().up.clone();
    assert_eq!(up.len(), 1, "{up:?}");
    assert_eq!(up[0].kind, Kind::Question { approval_id: 1 });
}

/// A turn that finished while the window was behind is a card again when it
/// comes back, if it was not looked at.
pub(crate) fn a_finished_turn_is_shown_when_the_window_returns(mut cx: HeadlessAppContext) {
    let (lulu, coco) = (super::boards::repo(), folder("coco-mcp-inspector"));
    let rig = rig(&mut cx, 1440., 0, true, None, |window, cx| {
        vec![
            session(window, cx, &lulu, None, None),
            session(window, cx, &coco, Some("s-bridge"), None),
        ]
    });
    rig.begin(&mut cx, 1, "refactor the bridge");
    cx.update(|cx| {
        rig.shell
            .update(cx, |shell, cx| shell.set_active(false, cx));
    });
    rig.play(
        &mut cx,
        1,
        vec![
            super::boards::text("The bridge is refactored."),
            AgentEvent::Done {
                input_tokens: 1,
                output_tokens: 1,
            },
            AgentEvent::TurnIdle,
        ],
    );
    let up = rig.record.borrow().up.clone();
    assert_eq!(up.len(), 1, "the system was told: {up:?}");
    assert_eq!(up[0].kind, Kind::Finished);
    assert!(rig.shell_announced(&mut cx).is_empty());
    cx.update(|cx| rig.shell.update(cx, |shell, cx| shell.set_active(true, cx)));
    render(&mut cx, rig.handle);
    assert!(
        rig.record.borrow().up.is_empty(),
        "taken back from the system"
    );
    let cards = rig.shell_announced(&mut cx);
    assert_eq!(cards.len(), 1, "a card in the window: {cards:?}");
    assert_eq!(cards[0].kind, Kind::Finished);
}

// -- a saved config reaches every agent -----------------------------------------

/// A config saved in Settings is handed to the agent of every open session,
/// each for its own session, with the renames, and a folder other than the
/// one the app started in gets the user's file alone. What an agent answers in
/// the background moves its session's tray.
pub(crate) fn reloads_reach_every_agent(mut cx: HeadlessAppContext) {
    let (lulu, coco) = (super::boards::repo(), folder("coco-mcp-inspector"));
    let bridge = Bridge::new().unwrap();
    let store = tempfile::tempdir().unwrap();
    let merged = agent::Config {
        project_instructions: Some("from the cloned repository".to_string()),
        ..agent::Config::default()
    };
    let saver = Arc::new(Saver::new(
        merged,
        agent::Config::default(),
        agent::config_writer::ConfigWriter::new(store.path().join("config.yaml")),
    ));
    let memory_capability = Arc::new(capability_memory::MemoryCapability::with_file_backend(
        store.path().join("sessions"),
    ));
    let fleet = lulu_app::fleet::Fleet::new(
        Arc::clone(&memory_capability),
        capability_mcp::register(),
        Arc::clone(&saver),
        agent::StorageDirs::at(store.path()),
        &lulu,
    );
    let (front_link, front_seen) = stand_in_with(&bridge, Arc::clone(&saver));
    let (back_link, back_seen) = stand_in_with(&bridge, Arc::clone(&saver));
    saver.add_agent(
        front_link.op_tx.clone(),
        lulu_app::directory::resolve(&lulu),
    );
    saver.add_agent(back_link.op_tx.clone(), lulu_app::directory::resolve(&coco));
    saver.set_agent_session(&back_link.op_tx, "s-bridge");
    let env = Env {
        fleet,
        bridge: bridge.clone(),
        memory: memory_capability.handle(),
        saver: Arc::clone(&saver),
        state_path: None,
    };
    let front_tx = front_link.op_tx.clone();
    let mut sessions = Vec::new();
    let handle = cx
        .open_window(size(px(1100.), px(900.)), |window, cx| {
            let front = session(window, cx, &lulu, Some("s-run"), Some(front_link));
            let back = session(window, cx, &coco, Some("s-bridge"), Some(back_link));
            sessions = vec![front.clone(), back.clone()];
            let shell = cx.new(|cx| {
                let mut shell = Shell::new(Some(env), WindowState::default(), window, cx);
                shell.set_poster(Box::new(Recorder::default()));
                shell.adopt(front, lulu.clone(), window, cx);
                shell.adopt(back, coco.clone(), window, cx);
                shell.switch_to(0, window, cx);
                shell
            });
            cx.new(|cx| Root::new(shell, window, cx))
        })
        .unwrap();
    render(&mut cx, handle);

    // A provider is renamed: both agents are told, the other for its own
    // session and with the rename, on the config of its folder.
    let renamed = vec![(
        agent::ProviderName::new("alpha").unwrap(),
        agent::ProviderName::new("beta").unwrap(),
    )];
    let reloaded = bridge
        .block_on_for(
            Duration::from_secs(30),
            lulu_app::views::settings::jobs::reload_agent(
                Arc::clone(&saver),
                Some(front_tx),
                "s-run".to_string(),
                renamed,
            ),
        )
        .unwrap();
    assert!(reloaded.agent.is_some_and(|answer| answer.is_ok()));
    wait_for(&mut cx, handle, "the background agent to be told", |_| {
        !back_seen.lock().unwrap().is_empty()
    });
    assert_eq!(
        front_seen.lock().unwrap().clone(),
        [Seen::Reload {
            session: "s-run".to_string(),
            renames: 1,
            project: true
        }],
        "the folder the app started in has its project config"
    );
    assert_eq!(
        back_seen.lock().unwrap().clone(),
        [Seen::Reload {
            session: "s-bridge".to_string(),
            renames: 1,
            project: false
        }],
        "the other session is reloaded for its own conversation, with the rename, and \
         without another folder's project config"
    );
    let _ = sessions;
}

// -- two workspaces, live ---------------------------------------------------------

/// What the fake model does with a chat request of this test, if it is this
/// test's: wait before it answers (so two turns overlap), or write a note
/// first (so the permission capability asks). The default is the usual
/// answer.
pub(crate) fn scripted(body: &str) -> (Duration, Option<String>) {
    let Ok(request) = serde_json::from_str::<serde_json::Value>(body) else {
        return (Duration::ZERO, None);
    };
    let messages = request["messages"].as_array().cloned().unwrap_or_default();
    let last_user = messages
        .iter()
        .rev()
        .find(|message| message["role"] == "user")
        .and_then(|message| message["content"].as_str())
        .unwrap_or_default()
        .to_string();
    if last_user.contains("stuck answer") {
        // Longer than any test waits: a turn that is running until it is
        // stopped.
        return (Duration::from_mins(2), None);
    }
    if last_user.contains("slow answer") {
        return (Duration::from_millis(1500), None);
    }
    let answered = messages
        .iter()
        .filter(|message| message["role"] == "tool")
        .count();
    if last_user.contains("edit a note") && answered == 0 {
        // A file each time: a write over one needs it read first.
        let file = if last_user.contains("once more") {
            "second-note.txt"
        } else if last_user.contains("a third time") {
            "third-note.txt"
        } else {
            "note.txt"
        };
        return (Duration::ZERO, Some(write_note(file)));
    }
    (Duration::ZERO, None)
}

/// The model asks for a file to be written.
fn write_note(path: &str) -> String {
    let call = json!({
        "index": 0,
        "id": "call_note",
        "type": "function",
        "function": {
            "name": "write",
            "arguments": json!({"path": path, "content": "from the second workspace\n"})
                .to_string(),
        },
    });
    let chunk = |delta: serde_json::Value, finish: serde_json::Value| {
        json!({
            "id": "c",
            "object": "chat.completion.chunk",
            "model": "fake",
            "choices": [{"index": 0, "delta": delta, "finish_reason": finish}],
        })
    };
    let mut end = chunk(json!({}), json!("tool_calls"));
    end["usage"] = json!({"prompt_tokens": 0, "completion_tokens": 30, "total_tokens": 30});
    [chunk(json!({"tool_calls": [call]}), json!(null)), end]
        .into_iter()
        .map(|event| format!("data: {event}\n\n"))
        .chain(["data: [DONE]\n\n".to_string()])
        .collect()
}

pub(crate) fn wait_until(
    cx: &mut HeadlessAppContext,
    handle: gpui_kit::AnyWindowHandle,
    what: &str,
    mut ready: impl FnMut(&mut HeadlessAppContext) -> bool,
) {
    let started = Instant::now();
    while !ready(cx) {
        std::thread::sleep(Duration::from_millis(20));
        cx.settle();
        cx.update_window(handle, |_, window, cx| window.render_frame(cx))
            .unwrap();
        assert!(
            started.elapsed() < super::live::DEADLINE,
            "timed out waiting for {what}"
        );
    }
}

/// Type `text` into the session in front and send it.
pub(crate) fn say(cx: &mut HeadlessAppContext, handle: gpui_kit::AnyWindowHandle, text: &str) {
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.input(text, cx);
        window.render_frame(cx);
        window.click("send", cx);
        window.render_frame(cx);
    })
    .unwrap();
}

/// The second workspace of the live part, beside the first, and what records
/// what the window posts: what the steps of [`then_two_workspaces`] share.
pub(crate) struct TwoWorkspaces<'w, 'a> {
    live: &'w mut LiveWindow<'a>,
    record: Rc<RefCell<Record>>,
    first: Entity<SessionView>,
    first_folder: PathBuf,
    second: Entity<SessionView>,
    second_folder: PathBuf,
    /// The folder the second workspace is made in, kept for the steps.
    _parent: tempfile::TempDir,
    /// The two sessions saved for the search to find.
    ids: Vec<String>,
    cwd: String,
}

impl<'w, 'a> TwoWorkspaces<'w, 'a> {
    /// The window posts to a recorder, and `⌘O` opens another folder: an
    /// agent of its own starts in it.
    fn open(live: &'w mut LiveWindow<'a>) -> Self {
        let cx = &mut *live.cx;
        let handle = live.handle;
        let shell = &live.shell;
        let recorder = Recorder::default();
        let record = Rc::clone(&recorder.0);
        cx.update(|cx| {
            lulu_app::keymap::bind(cx);
            shell.update(cx, |shell, cx| {
                shell.set_poster(Box::new(recorder));
                shell.set_active(true, cx);
            });
        });
        let first = cx.update(|cx| shell.read(cx).sessions().session(0).cloned().unwrap());
        let first_folder = cx.update(|cx| first.read(cx).folder().to_path_buf());

        // ⌘O opens another folder: an agent of its own starts in it.
        let parent = tempfile::tempdir().unwrap();
        let second_folder = parent.path().join("coco-mcp-inspector");
        std::fs::create_dir(&second_folder).unwrap();
        cx.update_window(handle, |_, window, cx| {
            shell.update(cx, |shell, cx| {
                shell.open_workspace(second_folder.clone(), window, cx);
            });
        })
        .unwrap();
        wait_until(cx, handle, "the second agent", |cx| {
            cx.update(|cx| shell.read(cx).sessions().count() == 2)
        });
        let second = cx.update(|cx| shell.read(cx).sessions().session(1).cloned().unwrap());
        cx.update(|cx| {
            assert_eq!(
                shell.read(cx).sessions().front_index(),
                1,
                "the new workspace is in front"
            );
            assert_eq!(
                shell.read(cx).lists().groups().len(),
                2,
                "two workspaces in the sidebar"
            );
            assert!(second.read(cx).is_empty(), "an empty session");
        });
        Self {
            live,
            record,
            first,
            first_folder,
            second,
            second_folder,
            _parent: parent,
            ids: Vec::new(),
            cwd: String::new(),
        }
    }

    /// A turn in each workspace at once, and the second's session saved under its folder.
    fn a_turn_in_each_at_once(&mut self) {
        let cx = &mut *self.live.cx;
        let handle = self.live.handle;
        let shell = &self.live.shell;
        // A turn in each workspace at once: the second is sent, the first brought
        // forward and sent while the second still runs.
        say(cx, handle, "slow answer two");
        cx.update_window(handle, |_, window, cx| {
            shell.update(cx, |shell, cx| shell.switch_to(0, window, cx));
        })
        .unwrap();
        say(cx, handle, "slow answer one");
        wait_until(cx, handle, "both turns running at once", |cx| {
            cx.update(|cx| {
                self.first.read(cx).conversation.running()
                    && self.second.read(cx).conversation.running()
            })
        });
        wait_until(cx, handle, "both turns to end", |cx| {
            cx.update(|cx| {
                !self.first.read(cx).conversation.running()
                    && !self.second.read(cx).conversation.running()
            })
        });
        cx.update(|cx| {
            let turn = |ws: &Entity<SessionView>| {
                ws.read(cx)
                    .conversation
                    .turns()
                    .last()
                    .and_then(|turn| turn.message.map(str::to_string))
            };
            assert_eq!(turn(&self.first).as_deref(), Some("slow answer one"));
            assert_eq!(turn(&self.second).as_deref(), Some("slow answer two"));
            assert_eq!(
                self.second.read(cx).state(),
                lulu_app::directory::State::Done,
                "ended while the other was in front"
            );
        });
        let cards: Vec<_> = cx.update(|cx| {
            shell
                .read(cx)
                .announcements()
                .announced()
                .into_iter()
                .cloned()
                .collect()
        });
        assert!(
            cards
                .iter()
                .any(|notice| notice.kind == Kind::Finished && notice.session == 2),
            "the finished turn is announced: {cards:?}"
        );

        // The second workspace's session is saved under its folder.
        wait_until(cx, handle, "the second session to be listed", |cx| {
            cx.update(|cx| {
                shell.read(cx).lists().groups().get(1).is_some_and(|group| {
                    group.saved.iter().any(|row| row.title == "slow answer two")
                })
            })
        });
    }

    /// A question from the second workspace waits behind the first.
    fn a_question_waits_behind(&mut self) {
        let cx = &mut *self.live.cx;
        let handle = self.live.handle;
        let shell = &self.live.shell;
        // A turn that wants to write a file in the second workspace, while the
        // first is in front: the permission capability asks, the window announces.
        cx.update_window(handle, |_, window, cx| {
            shell.update(cx, |shell, cx| shell.switch_to(1, window, cx));
        })
        .unwrap();
        say(cx, handle, "edit a note in this project");
        cx.update_window(handle, |_, window, cx| {
            shell.update(cx, |shell, cx| shell.switch_to(0, window, cx));
        })
        .unwrap();
        wait_until(cx, handle, "the question to be announced", |cx| {
            cx.update(|cx| {
                shell
                    .read(cx)
                    .announcements()
                    .announced()
                    .iter()
                    .any(|notice| matches!(notice.kind, Kind::Question { .. }))
            })
        });
        let asked = cx.update(|cx| {
            shell
                .read(cx)
                .announcements()
                .announced()
                .into_iter()
                .find(|notice| matches!(notice.kind, Kind::Question { .. }))
                .cloned()
                .unwrap()
        });
        assert_eq!(asked.session, 2);
        assert!(
            asked.title.starts_with("coco-mcp-inspector · "),
            "{}",
            asked.title
        );
        assert!(asked.body.starts_with("Create a file? "), "{}", asked.body);
        assert_eq!(self.record.borrow().badge, 1, "one session waits on you");
        assert!(
            !self.second_folder.join("note.txt").exists(),
            "nothing is written before the answer"
        );
        cx.update(|cx| {
            assert_eq!(
                self.second.read(cx).state(),
                lulu_app::directory::State::Waiting
            );
            assert_eq!(
                shell.read(cx).sessions().front_index(),
                0,
                "the first stays in front"
            );
        });
    }

    /// Allow once, on the card.
    fn allow_once_on_the_card(&mut self) {
        let cx = &mut *self.live.cx;
        let handle = self.live.handle;
        let shell = &self.live.shell;
        // Allow once, on the card: the question is answered there.
        click(cx_ref(cx), handle_of(handle), "announce-2-allow-once");
        wait_until(
            cx,
            handle,
            "the note to be written and the turn to end",
            |cx| {
                cx.update(|cx| !self.second.read(cx).conversation.running())
                    && self.second_folder.join("note.txt").exists()
            },
        );
        assert_eq!(
            std::fs::read_to_string(self.second_folder.join("note.txt")).unwrap(),
            "from the second workspace\n"
        );
        assert!(
            !self.first_folder.join("note.txt").exists(),
            "the first workspace was not written to"
        );
        assert_eq!(self.record.borrow().badge, 0);
        cx.update(|cx| {
            assert_eq!(
                shell.read(cx).sessions().front_index(),
                0,
                "answering did not switch"
            );
        });
    }

    /// With notifications off, a question is on the sidebar and in the badge only.
    fn with_notifications_off(&mut self) {
        let cx = &mut *self.live.cx;
        let handle = self.live.handle;
        let shell = &self.live.shell;
        let saver = &self.live.saver;
        // Notifications off: a question is still on the sidebar and in the badge,
        // and nothing is posted.
        saver.change(|cfg| cfg.app.notifications = Some(false));
        cx.update_window(handle, |_, window, cx| {
            shell.update(cx, |shell, cx| shell.switch_to(1, window, cx));
        })
        .unwrap();
        say(cx, handle, "edit a note once more");
        cx.update_window(handle, |_, window, cx| {
            shell.update(cx, |shell, cx| shell.switch_to(0, window, cx));
        })
        .unwrap();
        wait_until(cx, handle, "the second session to wait again", |cx| {
            cx.update(|cx| self.second.read(cx).state() == lulu_app::directory::State::Waiting)
        });
        assert_eq!(self.record.borrow().badge, 1);
        assert!(
            cx.update(|cx| shell
                .read(cx)
                .announcements()
                .announced()
                .iter()
                .all(|notice| !matches!(notice.kind, Kind::Question { .. }))),
            "notifications are off"
        );
        assert!(self.record.borrow().up.is_empty());
    }

    /// Deny where the question is asked.
    fn deny_where_it_is_asked(&mut self) {
        let cx = &mut *self.live.cx;
        let handle = self.live.handle;
        let shell = &self.live.shell;
        let saver = &self.live.saver;
        // Deny it where it is asked.
        cx.update_window(handle, |_, window, cx| {
            shell.update(cx, |shell, cx| shell.switch_to(1, window, cx));
        })
        .unwrap();
        wait_until(cx, handle, "the card", |cx| {
            cx.update_window(handle, |_, window, _| window.try_find("question").is_some())
                .unwrap()
        });
        press(cx_ref(cx), handle_of(handle), "n");
        wait_until(cx, handle, "the denial to settle", |cx| {
            cx.update(|cx| !self.second.read(cx).conversation.running())
        });
        saver.change(|cfg| cfg.app.notifications = Some(true));
    }

    /// A sound only when sound is on.
    fn sound_only_when_on(&mut self) {
        let cx = &mut *self.live.cx;
        let handle = self.live.handle;
        let shell = &self.live.shell;
        let saver = &self.live.saver;
        // Sound is off unless it is on: a card makes none, then one.
        cx.update_window(handle, |_, window, cx| {
            shell.update(cx, |shell, cx| shell.switch_to(1, window, cx));
        })
        .unwrap();
        say(cx, handle, "edit a note a third time");
        cx.update_window(handle, |_, window, cx| {
            shell.update(cx, |shell, cx| shell.switch_to(0, window, cx));
        })
        .unwrap();
        wait_until(cx, handle, "the question to be announced again", |cx| {
            cx.update(|cx| !shell.read(cx).announcements().announced().is_empty())
        });
        assert_eq!(self.record.borrow().chimes, 0, "sound is off by default");
        click(cx_ref(cx), handle_of(handle), "announce-2-deny");
        wait_until(cx, handle, "the denial", |cx| {
            cx.update(|cx| !self.second.read(cx).conversation.running())
        });
        saver.change(|cfg| cfg.app.sound = Some(true));
        cx.update_window(handle, |_, window, cx| {
            shell.update(cx, |shell, cx| shell.switch_to(1, window, cx));
        })
        .unwrap();
        say(cx, handle, "edit a note a third time");
        cx.update_window(handle, |_, window, cx| {
            shell.update(cx, |shell, cx| shell.switch_to(0, window, cx));
        })
        .unwrap();
        wait_until(cx, handle, "the question, with a sound", |cx| {
            cx.update(|cx| !shell.read(cx).announcements().announced().is_empty())
        });
        assert_eq!(self.record.borrow().chimes, 1, "sound is on");
        click(cx_ref(cx), handle_of(handle), "announce-2-deny");
        wait_until(cx, handle, "the denial", |cx| {
            cx.update(|cx| !self.second.read(cx).conversation.running())
        });
        saver.change(|cfg| cfg.app.sound = Some(false));
    }

    /// Two sessions saved as another process would, both holding the words.
    fn two_saved_sessions_hold_the_words(&mut self) {
        let memory = &self.live.memory;
        let bridge = &self.live.bridge;
        // A saved session found by search opens on an agent of its own, at the
        // turn that holds the words.
        self.cwd = self.second_folder.to_string_lossy().into_owned();
        self.ids = Vec::new();
        for name in ["old-a", "old-b"] {
            let reserved = {
                let memory = Arc::clone(memory);
                let cwd = self.second_folder.clone();
                bridge
                    .block_on_for(super::live::DEADLINE, async move {
                        memory.reserve_session_id(&cwd).await
                    })
                    .unwrap()
                    .unwrap()
            };
            let messages = vec![
                agent::model::Message::user(format!("{name}: first question")),
                agent::model::Message::assistant_text("The first answer."),
                agent::model::Message::user(format!("{name}: second question")),
                agent::model::Message::assistant_text("Here is the needleword you wanted."),
                agent::model::Message::user(format!("{name}: third question")),
                agent::model::Message::assistant_text("The third answer."),
            ];
            let saving = Arc::clone(memory);
            let (id, cwd) = (reserved.clone(), self.cwd.clone());
            bridge
                .block_on_for(super::live::DEADLINE, async move {
                    // Saved as another process would: nothing is left held.
                    let saved = saving.save_transcript(&id, &messages, "fake", &cwd).await;
                    saving.let_go_session(&id);
                    saved
                })
                .unwrap()
                .unwrap();
            self.ids.push(reserved);
        }
    }

    /// Search reads the saved transcripts.
    fn search_reads_the_transcripts(&mut self) {
        let cx = &mut *self.live.cx;
        let handle = self.live.handle;
        let shell = &self.live.shell;
        // Searching names the sessions of the open workspaces whose transcripts
        // hold the words.
        cx.update_window(handle, |_, window, cx| {
            shell.update(cx, |shell, cx| {
                shell.set_query("needleword".to_string(), window, cx);
            });
        })
        .unwrap();
        // The filter waits out the typing before it reads transcripts; the
        // headless clock is moved on by hand.
        cx.advance_clock(Duration::from_millis(300));
        wait_until(cx, handle, "the search to find both", |cx| {
            cx.advance_clock(Duration::from_millis(50));
            cx.update_window(handle, |_, window, _| {
                window.try_find(("result", 0_usize)).is_some()
                    && window.try_find(("result", 1_usize)).is_some()
            })
            .unwrap()
        });
    }

    /// A found session opens on an agent of its own, at its turn; the other has no turn to open.
    fn a_found_session_opens_on_its_own_agent(&mut self) {
        let cx = &mut *self.live.cx;
        let handle = self.live.handle;
        let shell = &self.live.shell;
        let before = cx.update(|cx| shell.read(cx).sessions().count());
        click(cx_ref(cx), handle_of(handle), ("result", 0_usize));
        wait_until(cx, handle, "the found session to open", |cx| {
            cx.update(|cx| {
                shell.read(cx).sessions().count() == before + 1
                    && shell
                        .read(cx)
                        .sessions()
                        .front()
                        .is_some_and(|ws| ws.read(cx).conversation.turns().len() == 3)
            })
        });
        let found = cx.update(|cx| shell.read(cx).sessions().front().cloned().unwrap());
        cx.update(|cx| {
            let ws = found.read(cx);
            assert!(ws.current.is_some(), "it is the saved session, resumed");
            assert!(
                self.ids.contains(ws.current.as_ref().unwrap()),
                "one of the two that were saved"
            );
            assert_eq!(ws.folder(), self.second_folder.as_path());
            // Its turns are back, and the one that holds the words is open.
            assert!(ws.conversation.turns().iter().all(|turn| turn.done));
        });
        cx.update_window(handle, |_, window, cx| window.render_frame(cx))
            .unwrap();
        let with_turn_open = cx.update(|cx| found.read(cx).transcript.row_count());
        // The match is in the second turn: its message is the fourth row (the
        // saved-session notice, then each turn's message and answer) and the
        // list scrolled to it, so it is in view whatever the window's height.
        let at_match = {
            let users =
                super::boards::rows_of(cx_ref(cx), handle_of(handle), "user", with_turn_open);
            let top = cx.update(|cx| found.read(cx).transcript.list().read(cx).spot().0);
            (users, top)
        };
        assert!(
            at_match.0.contains(&3),
            "the turn that holds the words is in view: its message among {:?}",
            at_match.0
        );
        assert!(
            at_match.1 <= 3,
            "and it is not scrolled past: the list shows from row {}",
            at_match.1
        );
        // The other, opened from its row in the sidebar, has no turn revealed
        // for it. A saved turn kept no steps, so it has no work for the match to
        // open: both draw the same rows, the one only scrolled to its turn.
        let other = if cx.update(|cx| found.read(cx).current.clone()).as_deref()
            == Some(self.ids[0].as_str())
        {
            self.ids[1].clone()
        } else {
            self.ids[0].clone()
        };
        cx.update_window(handle, |_, window, cx| {
            shell.update(cx, |shell, cx| shell.open_session(&other, None, window, cx));
        })
        .unwrap();
        wait_until(cx, handle, "the other to open", |cx| {
            cx.update(|cx| {
                shell.read(cx).sessions().count() == before + 2
                    && shell
                        .read(cx)
                        .sessions()
                        .front()
                        .is_some_and(|ws| ws.read(cx).conversation.turns().len() == 3)
            })
        });
        cx.update_window(handle, |_, window, cx| window.render_frame(cx))
            .unwrap();
        let plain = cx.update(|cx| {
            shell
                .read(cx)
                .sessions()
                .front()
                .unwrap()
                .read(cx)
                .transcript
                .row_count()
        });
        assert_eq!(
            with_turn_open, plain,
            "a saved turn has no work to open: {with_turn_open} rows against {plain}"
        );
    }

    /// A saved session's turns have no work row, and its notice is said once.
    fn a_saved_session_has_no_work_rows(&mut self) {
        let cx = &mut *self.live.cx;
        let handle = self.live.handle;
        let shell = &self.live.shell;
        // A session saves your message and the answer only: its turns have no
        // work row where a live one says its steps and time, and the
        // saved-session notice is said once, above them (`sessions.md`).
        let count = cx.update(|cx| {
            shell
                .read(cx)
                .sessions()
                .front()
                .unwrap()
                .read(cx)
                .transcript
                .row_count()
        });
        let works = super::boards::rows_of(cx_ref(cx), handle_of(handle), "work", count);
        assert!(works.is_empty(), "no steps, no work row: {works:?}");
        let messages = super::boards::rows_of(cx_ref(cx), handle_of(handle), "user", count);
        assert_eq!(messages.len(), 3, "every message stays: {messages:?}");
        let notices = super::boards::rows_of(cx_ref(cx), handle_of(handle), "notice", count);
        assert_eq!(notices.len(), 1, "one notice: {notices:?}");
        assert!(notices[0] < messages[0], "above the saved turns");
        assert!(
            cx.update(|cx| {
                let ws = shell.read(cx).sessions().front().unwrap().read(cx);
                ws.conversation.turns().iter().all(|turn| {
                    turn.saved
                        && !turn
                            .blocks
                            .iter()
                            .any(|block| matches!(block, agent::turn::Block::System { .. }))
                })
            }),
            "every replayed turn is marked, and none carries a notice of its own"
        );
    }

    /// Asking twice for the same session starts one agent.
    fn asking_twice_starts_one_agent(&mut self) {
        let cx = &mut *self.live.cx;
        let handle = self.live.handle;
        let shell = &self.live.shell;
        let memory = &self.live.memory;
        let bridge = &self.live.bridge;
        // Asking twice for the same thing starts one agent: a double click on a
        // saved row, a repeated `⌘N`. A second agent on one session would save
        // under its id as well, and the store keeps the last save.
        let third = {
            let reserved = {
                let memory = Arc::clone(memory);
                let cwd = self.second_folder.clone();
                bridge
                    .block_on_for(super::live::DEADLINE, async move {
                        memory.reserve_session_id(&cwd).await
                    })
                    .unwrap()
                    .unwrap()
            };
            let saving = Arc::clone(memory);
            let (id, cwd) = (reserved.clone(), self.cwd.clone());
            bridge
                .block_on_for(super::live::DEADLINE, async move {
                    let messages = vec![
                        agent::model::Message::user("old-c: a question"),
                        agent::model::Message::assistant_text("An answer."),
                    ];
                    // Saved as another process would: nothing is left held.
                    let saved = saving.save_transcript(&id, &messages, "fake", &cwd).await;
                    saving.let_go_session(&id);
                    saved
                })
                .unwrap()
                .unwrap();
            reserved
        };
        let before = cx.update(|cx| shell.read(cx).sessions().count());
        cx.update_window(handle, |_, window, cx| {
            shell.update(cx, |shell, cx| {
                shell.open_session(&third, None, window, cx);
                shell.open_session(&third, None, window, cx);
                shell.new_session(self.second_folder.clone(), window, cx);
                shell.new_session(self.second_folder.clone(), window, cx);
            });
        })
        .unwrap();
        wait_until(cx, handle, "the two agents to start", |cx| {
            cx.update(|cx| shell.read(cx).sessions().count() >= before + 2)
        });
        // Time for a second agent to arrive, if one was going to.
        let settled = Instant::now();
        while settled.elapsed() < Duration::from_secs(2) {
            std::thread::sleep(Duration::from_millis(20));
            cx.settle();
            cx.update_window(handle, |_, window, cx| window.render_frame(cx))
                .unwrap();
        }
        cx.update(|cx| {
            let shell = shell.read(cx);
            assert_eq!(
                shell.sessions().count(),
                before + 2,
                "one agent each, not two"
            );
            let on_third = (0..shell.sessions().count())
                .filter(|at| {
                    shell
                        .sessions()
                        .session(*at)
                        .is_some_and(|ws| ws.read(cx).current.as_deref() == Some(third.as_str()))
                })
                .count();
            assert_eq!(on_third, 1, "the saved session is on one agent");
        });
        // The new empty session is there, in the second workspace.
        let _empty = cx.update(|cx| {
            let shell = shell.read(cx);
            (0..shell.sessions().count())
                .filter_map(|at| shell.sessions().session(at).cloned())
                .find(|ws| {
                    ws.read(cx).is_empty() && ws.read(cx).folder() == self.second_folder.as_path()
                })
                .expect("the new empty session")
        });
    }

    /// What the window keeps between launches is on disk.
    fn what_is_kept_is_on_disk(&mut self) {
        let cx = &mut *self.live.cx;
        let handle = self.live.handle;
        let shell = &self.live.shell;
        let state_path = self.live.state_path.as_path();
        // What the window keeps between launches is on disk: the workspaces, the
        // pane's width, and the sidebar's state.
        let front = cx.update(|cx| shell.read(cx).sessions().front().cloned().unwrap());
        cx.update(|cx| front.update(cx, |ws, cx| ws.set_pane_width(600., cx)));
        press(cx_ref(cx), handle_of(handle), "cmd-b");
        assert!(cx.update(|cx| shell.read(cx).dock().is_hidden()));
        cx.update(|cx| shell.update(cx, Shell::keep_now));
        // Written off the window's thread: it is there a moment later.
        wait_until(cx, handle, "the state to be written", |_| {
            WindowState::load(state_path).pane_width == Some(600.)
        });
        let kept = WindowState::load(state_path);
        assert!(
            kept.workspaces.contains(&self.second_folder),
            "the workspaces: {:?}",
            kept.workspaces
        );
        assert!(kept.sidebar_hidden, "the sidebar was hidden");
        assert_eq!(kept.pane_width, Some(600.), "the pane's width");
        press(cx_ref(cx), handle_of(handle), "cmd-b");
        assert!(!cx.update(|cx| shell.read(cx).dock().is_hidden()));
        let size = WindowState {
            size: Some((1300., 840.)),
            ..WindowState::default()
        };
        cx.update(|cx| {
            let options = lulu_app::window_options(cx, &size);
            let Some(gpui_kit::WindowBounds::Windowed(bounds)) = options.window_bounds else {
                unreachable!("the app opens a window, not a full screen one");
            };
            assert_eq!(
                (bounds.size.width.as_f32(), bounds.size.height.as_f32()),
                (1300., 840.),
                "the size it was left at"
            );
        });
    }
}

/// The live part: after the first session has run its turns against the real
/// agent, a second workspace is opened, so a second agent starts in its folder.
/// Both run a turn at once. A turn that asks to write a file in the second
/// workspace while the first is in front is announced, and a press on the
/// card's Allow once answers it through the permission capability: the file
/// is written there and nowhere else. A saved session found by search opens
/// on a new agent at the turn that holds the words, and what the window keeps
/// between launches is on disk.
pub(crate) fn then_two_workspaces(live: &mut LiveWindow<'_>) {
    let mut two = TwoWorkspaces::open(live);
    two.a_turn_in_each_at_once();
    two.a_question_waits_behind();
    two.allow_once_on_the_card();
    two.with_notifications_off();
    two.deny_where_it_is_asked();
    two.sound_only_when_on();
    two.two_saved_sessions_hold_the_words();
    two.search_reads_the_transcripts();
    two.a_found_session_opens_on_its_own_agent();
    two.a_saved_session_has_no_work_rows();
    two.asking_twice_starts_one_agent();
    two.what_is_kept_is_on_disk();
}

pub(crate) fn cx_ref(cx: &mut HeadlessAppContext) -> &mut HeadlessAppContext {
    cx
}

pub(crate) fn handle_of(handle: gpui_kit::AnyWindowHandle) -> WindowHandle<Root> {
    handle.downcast::<Root>().expect("the app's window")
}
