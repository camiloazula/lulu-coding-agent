//! `/status`, `/clear`, `/copy` and `/skills` (`app.md` §10), headless: each
//! one runs from the composer, the palette and the menu bar, which all go
//! through the one dispatcher, and says what the terminal says. The live flow
//! (`live.rs`) runs them against a started agent too.

use crate::Settle as _;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use super::live::LiveWindow;
use agent::commands::Builtin;
use agent::{AgentEvent, StatusReport, StatusRow};
use gpui_kit::component::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    px, size, AppContext as _, ElementId, Entity, HeadlessAppContext, SharedString, WindowHandle,
};
use lulu_app::facts::Facts;
use lulu_app::keymap::{Act, Do};
use lulu_app::views::{Link, SessionView, TrayFact};

#[path = "commands/clear.rs"]
mod clear;
#[path = "commands/project_and_archive.rs"]
mod project_and_archive;
#[path = "commands/status_and_copy.rs"]
mod status_and_copy;
use clear::{clear, clear_behind_a_turn, clear_with_the_agent_stopped};
use project_and_archive::{archive, project};
use status_and_copy::{copy, copy_each_part, status};

/// How a command is asked for.
#[derive(Clone, Copy, Debug)]
enum Route {
    /// Typed in the composer and sent.
    Composer,
    /// `⌘K`, the name, `enter`.
    Palette,
    /// The action a menu bar item, a button or a key dispatches.
    Menu,
}

const ROUTES: [Route; 3] = [Route::Composer, Route::Palette, Route::Menu];

fn window(
    cx: &mut HeadlessAppContext,
    folder: PathBuf,
) -> (WindowHandle<Root>, Entity<SessionView>) {
    window_with(cx, folder, None)
}

fn window_with(
    cx: &mut HeadlessAppContext,
    folder: PathBuf,
    link: Option<Link>,
) -> (WindowHandle<Root>, Entity<SessionView>) {
    cx.update(|cx| {
        lulu_app::keymap::bind(cx);
        lulu_app::views::on_app_action(cx);
    });
    let model: agent::ModelRef = "openai:nemotron-3.5-lightning".parse().unwrap();
    let facts = Facts::new(agent::Config::default(), Some(model));
    let mut entity = None;
    let handle = cx
        .open_window(
            size(px(lulu_app::WINDOW_SIZE.0), px(lulu_app::WINDOW_SIZE.1)),
            |window, cx| {
                let workspace = cx.new(|cx| {
                    let mut session_view = SessionView::new(link, None, facts, folder, window, cx);
                    session_view.hold_clock_still();
                    session_view
                });
                entity = Some(workspace.clone());
                let shell = lulu_app::views::Shell::over(workspace, window, cx);
                cx.new(|cx| Root::new(shell, window, cx))
            },
        )
        .unwrap();
    (handle, entity.unwrap())
}

fn frame(cx: &mut HeadlessAppContext, handle: WindowHandle<Root>) {
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        window.render_frame(cx);
    })
    .unwrap();
}

fn press(cx: &mut HeadlessAppContext, handle: WindowHandle<Root>, key: &str) {
    cx.update_window(handle.into(), |_, window, cx| window.press(key, cx))
        .unwrap();
    frame(cx, handle);
}

fn type_text(cx: &mut HeadlessAppContext, handle: WindowHandle<Root>, text: &str) {
    cx.update_window(handle.into(), |_, window, cx| window.input(text, cx))
        .unwrap();
}

fn has(cx: &mut HeadlessAppContext, handle: WindowHandle<Root>, id: impl Into<ElementId>) -> bool {
    let id: ElementId = id.into();
    cx.update_window(handle.into(), |_, window, _| window.try_find(id).is_some())
        .unwrap()
}

/// Ask for `builtin` by `route`.
fn ask(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    session_view: &Entity<SessionView>,
    builtin: Builtin,
    route: Route,
) {
    frame(cx, handle);
    match route {
        Route::Composer => {
            cx.update_window(handle.into(), |_, window, cx| {
                session_view.update(cx, |session_view, cx| {
                    session_view.set_composer_text(&format!("/{}", builtin.name()), window, cx);
                });
            })
            .unwrap();
            press(cx, handle, "enter");
        }
        Route::Palette => {
            press(cx, handle, "cmd-k");
            type_text(cx, handle, builtin.name());
            frame(cx, handle);
            press(cx, handle, "enter");
        }
        Route::Menu => {
            cx.update_window(handle.into(), |_, window, cx| {
                window.dispatch_action(Box::new(Do(Act::Command(builtin))), cx);
            })
            .unwrap();
            frame(cx, handle);
        }
    }
}

fn saying(cx: &mut HeadlessAppContext, session_view: &Entity<SessionView>) -> Option<String> {
    cx.update(|cx| session_view.read(cx).saying(cx))
}

fn turns(cx: &mut HeadlessAppContext, session_view: &Entity<SessionView>) -> usize {
    cx.update(|cx| session_view.read(cx).conversation.turns().len())
}

fn text(data: &str) -> AgentEvent {
    AgentEvent::TextDelta {
        data: data.to_string(),
    }
}

/// A turn that said `answer` and ended.
fn answered(
    cx: &mut HeadlessAppContext,
    session_view: &Entity<SessionView>,
    answer: &[AgentEvent],
) {
    cx.update(|cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.begin_turn("what is it?", cx);
            let mut events = answer.to_vec();
            events.extend([
                AgentEvent::Done {
                    input_tokens: 10,
                    output_tokens: 5,
                },
                AgentEvent::TurnIdle,
            ]);
            session_view.apply_events(events, cx);
        });
    });
}

/// What a stand-in agent was asked.
#[derive(Clone, Debug, PartialEq)]
enum Seen {
    NewSession,
    Chat { session: String, text: String },
    Reload,
}

/// A link to a stand-in agent that writes down what it is asked, reserves
/// `s-new` for a session and answers a config reload with `reloaded_model`. With
/// `running` false the agent has stopped: its end of the channel is dropped.
fn stand_in(
    running: bool,
    reloaded_model: Option<agent::ModelRef>,
) -> (Link, Arc<Mutex<Vec<Seen>>>, tempfile::TempDir) {
    use agent::AgentOp;
    let bridge = lulu_app::bridge::Bridge::new().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let saver = Arc::new(lulu_app::settings::Saver::new(
        agent::Config::default(),
        agent::Config::default(),
        agent::config_writer::ConfigWriter::new(dir.path().join("config.yaml")),
    ));
    let (op_tx, mut op_rx) = tokio::sync::mpsc::channel::<AgentOp>(64);
    let seen = Arc::new(Mutex::new(Vec::new()));
    if running {
        let log = Arc::clone(&seen);
        drop(bridge.run(async move {
            while let Some(op) = op_rx.recv().await {
                match op {
                    AgentOp::ReserveSessionId { reply, .. } => {
                        let _ = reply.send(Ok("s-new".to_string()));
                    }
                    AgentOp::NewSession => log.lock().unwrap().push(Seen::NewSession),
                    AgentOp::Chat {
                        session_id, text, ..
                    } => log.lock().unwrap().push(Seen::Chat {
                        session: session_id,
                        text,
                    }),
                    AgentOp::ReloadConfig { reply, .. } => {
                        log.lock().unwrap().push(Seen::Reload);
                        let _ = reply.send(Ok(reloaded_model.clone()));
                    }
                    _ => {}
                }
            }
        }));
    } else {
        drop(op_rx);
    }
    let memory =
        capability_memory::MemoryCapability::with_file_backend(dir.path().join("sessions"));
    let link = Link {
        bridge,
        op_tx,
        memory: memory.session_memory(),
        saver,
    };
    (link, seen, dir)
}

/// Let the stand-in agent and the window's tasks run.
fn settle(cx: &mut HeadlessAppContext) {
    for _ in 0..10 {
        std::thread::sleep(std::time::Duration::from_millis(20));
        cx.settle();
    }
}

fn seen(log: &Arc<Mutex<Vec<Seen>>>) -> Vec<Seen> {
    log.lock().unwrap().clone()
}

pub(crate) fn run(context: impl Fn() -> HeadlessAppContext) {
    project(context());
    status(context());
    copy(context());
    copy_each_part(context());
    clear(context());
    clear_behind_a_turn(context());
    clear_with_the_agent_stopped(context());
    archive(context());
}

/// The four commands against a started agent, in the live flow: `/status`
/// shows the agent's own report, `/skills` opens Settings on its skills,
/// `/copy` takes the answer its last turn streamed, and `/clear` resets the
/// agent, so the next message is saved as a session of its own.
pub(crate) fn then_run_them_live(live: &mut LiveWindow<'_>) {
    let cx = &mut *live.cx;
    let handle = live.handle;
    let shell = &live.shell;
    let session_view = &live.session_view;
    let wait = |cx: &mut HeadlessAppContext,
                what: &str,
                ready: &dyn Fn(&mut HeadlessAppContext) -> bool| {
        let started = std::time::Instant::now();
        while !ready(cx) {
            std::thread::sleep(std::time::Duration::from_millis(20));
            cx.settle();
            cx.update_window(handle, |_, window, cx| window.render_frame(cx))
                .unwrap();
            assert!(
                started.elapsed() < super::live::DEADLINE,
                "timed out waiting for {what}"
            );
        }
    };
    let typed = |cx: &mut HeadlessAppContext, line: &str| {
        cx.update_window(handle, |_, window, cx| {
            session_view.update(cx, |session_view, cx| {
                session_view.set_composer_text(line, window, cx);
            });
            window.render_frame(cx);
            window.press("enter", cx);
            window.render_frame(cx);
        })
        .unwrap();
    };
    cx.update_window(handle, |_, window, cx| {
        shell.update(cx, |shell, cx| shell.switch_to(0, window, cx));
        window.render_frame(cx);
    })
    .unwrap();
    wait(cx, "the first session to be idle", &|cx| {
        cx.update(|cx| !session_view.read(cx).conversation.running())
    });
    let before = cx.update(|cx| session_view.read(cx).conversation.turns().len());
    assert!(before > 0, "the live flow said something");
    let old_id = cx
        .update(|cx| session_view.read(cx).current.clone())
        .expect("a saved session");

    // /status: the agent's report, asked for on the session's id.
    typed(cx, "/status");
    wait(cx, "the report", &|cx| {
        cx.update_window(handle, |_, window, _| {
            window.try_find("popover-row-Project/cwd").is_some()
        })
        .unwrap()
    });
    cx.update_window(handle, |_, window, cx| {
        for row in ["Model/model", "Capabilities/changed files"] {
            assert!(
                window
                    .try_find(SharedString::from(format!("popover-row-{row}")))
                    .is_some(),
                "the agent's report has {row}"
            );
        }
        window.press("escape", cx);
        window.render_frame(cx);
    })
    .unwrap();

    // /skills: Settings opens on Skills, Reload under its folders.
    typed(cx, "/skills");
    wait(cx, "Settings › Skills", &|cx| {
        cx.update_window(handle, |_, window, _| {
            window.try_find("skills-reload-row").is_some()
        })
        .unwrap()
    });
    cx.update_window(handle, |_, window, cx| {
        window.press("escape", cx);
        window.render_frame(cx);
    })
    .unwrap();

    // /copy: what the last turn streamed.
    typed(cx, "/copy");
    let copied = cx
        .update(|cx| cx.read_from_clipboard().and_then(|item| item.text()))
        .expect("the answer is on the clipboard");
    assert!(!copied.is_empty());
    assert_eq!(
        cx.update(|cx| session_view.read(cx).saying(cx)),
        Some(agent::present::copied_last_response(copied.chars().count()))
    );

    // /clear: the agent resets and answers, and the next message is a new
    // session's.
    typed(cx, "/clear");
    wait(cx, "the conversation to clear", &|cx| {
        cx.update(|cx| session_view.read(cx).conversation.turns().is_empty())
    });
    cx.update(|cx| assert_eq!(session_view.read(cx).current, None));
    cx.update_window(handle, |_, window, cx| {
        window.input("and again", cx);
        window.render_frame(cx);
        window.click("send", cx);
        window.render_frame(cx);
    })
    .unwrap();
    wait(cx, "the new session to be saved", &|cx| {
        cx.update(|cx| {
            let session_view = session_view.read(cx);
            !session_view.conversation.running() && session_view.current.is_some()
        })
    });
    cx.update(|cx| {
        let session_view = session_view.read(cx);
        assert_ne!(session_view.current.as_deref(), Some(old_id.as_str()));
        assert_eq!(
            session_view.conversation.turns().len(),
            1,
            "only the new message"
        );
    });
}
