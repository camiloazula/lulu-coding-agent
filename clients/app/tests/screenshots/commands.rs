//! `/status`, `/clear`, `/copy` and `/skills` (`app.md` §10), headless: each
//! one runs from the composer, the palette and the menu bar, which all go
//! through the one dispatcher, and says what the terminal says. The live flow
//! (`live.rs`) runs them against a started agent too.

use crate::Settle as _;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use agent::commands::Builtin;
use agent::{AgentEvent, StatusReport, StatusRow};
use gpui_kit::component::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    px, size, AppContext as _, ElementId, Entity, HeadlessAppContext, SharedString, WindowHandle,
};
use lulu_app::facts::Facts;
use lulu_app::keymap::{Act, Do};
use lulu_app::views::{Link, Which, Workspace};

/// How a command is asked for.
#[derive(Clone, Copy, Debug)]
enum Route {
    /// Typed in the composer and sent.
    Composer,
    /// `⌘K`, the name, `enter`.
    Palette,
    /// The menu bar's item (and the sidebar's, the keys': the action).
    Menu,
}

const ROUTES: [Route; 3] = [Route::Composer, Route::Palette, Route::Menu];

fn window(cx: &mut HeadlessAppContext, folder: PathBuf) -> (WindowHandle<Root>, Entity<Workspace>) {
    window_with(cx, folder, None)
}

fn window_with(
    cx: &mut HeadlessAppContext,
    folder: PathBuf,
    link: Option<Link>,
) -> (WindowHandle<Root>, Entity<Workspace>) {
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
                    let mut ws = Workspace::new(link, None, facts, folder, window, cx);
                    ws.hold_clock_still();
                    ws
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
    ws: &Entity<Workspace>,
    builtin: Builtin,
    route: Route,
) {
    frame(cx, handle);
    match route {
        Route::Composer => {
            cx.update_window(handle.into(), |_, window, cx| {
                ws.update(cx, |ws, cx| {
                    ws.set_composer_text(&format!("/{}", builtin.name()), window, cx);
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

fn saying(cx: &mut HeadlessAppContext, ws: &Entity<Workspace>) -> Option<String> {
    cx.update(|cx| ws.read(cx).saying(cx))
}

fn turns(cx: &mut HeadlessAppContext, ws: &Entity<Workspace>) -> usize {
    cx.update(|cx| ws.read(cx).conversation.turns().len())
}

fn text(data: &str) -> AgentEvent {
    AgentEvent::TextDelta {
        data: data.to_string(),
    }
}

/// A turn that said `answer` and ended.
fn answered(cx: &mut HeadlessAppContext, ws: &Entity<Workspace>, answer: &[AgentEvent]) {
    cx.update(|cx| {
        ws.update(cx, |ws, cx| {
            ws.begin_turn("what is it?", cx);
            let mut events = answer.to_vec();
            events.extend([
                AgentEvent::Done {
                    input_tokens: 10,
                    output_tokens: 5,
                },
                AgentEvent::TurnIdle,
            ]);
            ws.apply_events(events, cx);
        });
    });
}

/// `/status` opens the report as a read-only popover, the SDK's groups and
/// rows (`changed files` among the capabilities', the `Limits` group), and
/// opens on the first warning.
fn status(mut cx: HeadlessAppContext) {
    let (handle, ws) = window(&mut cx, PathBuf::from("/Users/you/lulu-coding-agent"));
    for route in ROUTES {
        ask(&mut cx, handle, &ws, Builtin::Status, route);
        cx.update(|cx| {
            assert_eq!(
                ws.read(cx).open_popover_kind(),
                Some(Which::Status),
                "{route:?}"
            );
        });
        let report = StatusReport {
            workspace: vec![StatusRow::new("cwd", "lulu-coding-agent")],
            model: vec![StatusRow::new("max tokens", "4096")],
            limits: vec![StatusRow::new(
                "context window",
                "32768 tokens (from the engine)",
            )],
            openai: Vec::new(),
            capabilities: vec![StatusRow::new("changed files", "2 (1 modified, 1 added)")],
            checks: vec![StatusRow::new("grounding", "off")],
            warnings: vec!["No API key is set for openai.".to_string()],
        };
        cx.update(|cx| ws.update(cx, |ws, cx| ws.show_status_report(&report, cx)));
        frame(&mut cx, handle);
        for row in [
            "Workspace/cwd",
            "Model/max tokens",
            "Limits/context window",
            "Capabilities/changed files",
            "Checks/grounding",
            "warning/0",
        ] {
            assert!(
                has(&mut cx, handle, format!("popover-row-{row}")),
                "{route:?}: the {row} row"
            );
        }
        assert!(!has(&mut cx, handle, "popover-row-OpenAI/strict tools"));
        // A read-only report has no filter: a letter jumps to the next row
        // that starts with it (and never narrows the list), `space` does
        // nothing.
        assert!(!has(&mut cx, handle, "popover-filter"), "{route:?}");
        press(&mut cx, handle, "m");
        cx.update(|cx| {
            assert_eq!(
                ws.read(cx).open_popover_focus().as_deref(),
                Some("Model/max tokens"),
                "{route:?}"
            );
        });
        press(&mut cx, handle, "c");
        cx.update(|cx| {
            assert_eq!(
                ws.read(cx).open_popover_focus().as_deref(),
                Some("Limits/context window"),
                "{route:?}"
            );
        });
        press(&mut cx, handle, "space");
        cx.update(|cx| {
            assert_eq!(
                ws.read(cx).open_popover_focus().as_deref(),
                Some("Limits/context window"),
                "{route:?}"
            );
        });
        assert!(
            has(&mut cx, handle, "popover-row-Workspace/cwd"),
            "{route:?}"
        );
        // Read only: `enter` on a fact does nothing, `esc` closes.
        press(&mut cx, handle, "enter");
        cx.update(|cx| assert_eq!(ws.read(cx).open_popover_kind(), Some(Which::Status)));
        press(&mut cx, handle, "escape");
        cx.update(|cx| assert_eq!(ws.read(cx).open_popover_kind(), None));
    }

    // With no agent to ask, the sheet stays on its reading line until a
    // report is handed in.
    ask(&mut cx, handle, &ws, Builtin::Status, Route::Menu);
    assert!(has(&mut cx, handle, "popover"));
    assert!(!has(&mut cx, handle, "popover-row-Workspace/cwd"));
}

/// `/copy` puts the reducer's last answer on the clipboard, scrubbed of what
/// a terminal would obey, and says so in the terminal's words.
fn copy(mut cx: HeadlessAppContext) {
    let (handle, ws) = window(&mut cx, PathBuf::from("/Users/you/lulu-coding-agent"));
    for route in ROUTES {
        // Before any answer there is nothing to copy.
        ask(&mut cx, handle, &ws, Builtin::Copy, route);
        assert_eq!(
            saying(&mut cx, &ws).as_deref(),
            Some(agent::present::NOTHING_TO_COPY),
            "{route:?}"
        );
    }

    // A thought in the middle of the answer does not cut it, and a control
    // sequence in the model's text does not reach the clipboard.
    answered(
        &mut cx,
        &ws,
        &[
            text("The bridge hands calls over. "),
            AgentEvent::ThinkingDelta {
                data: "wait, what else?".to_string(),
            },
            text("A `oneshot` returns\u{1b}[2J the reply."),
        ],
    );
    let expected = "The bridge hands calls over. A `oneshot` returns[2J the reply.";
    for route in ROUTES {
        cx.update(|cx| cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(String::new())));
        ask(&mut cx, handle, &ws, Builtin::Copy, route);
        let copied = cx.update(|cx| cx.read_from_clipboard().and_then(|item| item.text()));
        assert_eq!(copied.as_deref(), Some(expected), "{route:?}");
        assert_eq!(
            saying(&mut cx, &ws),
            Some(agent::present::copied_last_response(
                expected.chars().count()
            )),
            "{route:?}"
        );
    }
    assert_eq!(turns(&mut cx, &ws), 1, "no turn was started for it");
}

/// Every part of a turn copies on its own (`app.md` §15): your message, the
/// answer and a fenced block of it each from its own control, which then
/// says it copied; `/copy 2` reaches the answer before the last from the
/// keyboard.
fn copy_each_part(mut cx: HeadlessAppContext) {
    let (handle, ws) = window(&mut cx, PathBuf::from("/Users/you/lulu-coding-agent"));
    let clipboard = |cx: &mut HeadlessAppContext| {
        cx.update(|cx| cx.read_from_clipboard().and_then(|item| item.text()))
    };
    let label = |cx: &mut HeadlessAppContext, id: &str| {
        let id = ElementId::Name(SharedString::from(id.to_string()));
        cx.update_window(handle.into(), |_, window, _| {
            window
                .try_find(id)
                .and_then(|found| found.label().map(ToString::to_string))
        })
        .unwrap()
    };
    // A part's control shows while the pointer is over the part, as for a
    // person: the pointer goes there first.
    let hover = |cx: &mut HeadlessAppContext, id: ElementId| {
        cx.update_window(handle.into(), |_, window, cx| {
            window.hover(id, cx);
            window.render_frame(cx);
            window.render_frame(cx);
        })
        .unwrap();
    };
    answered(&mut cx, &ws, &[text("The first answer.")]);
    answered(
        &mut cx,
        &ws,
        &[text(
            "Run it:\n\n```sh\ncargo test\n```\n\nThen \u{1b}[2Jread.",
        )],
    );
    frame(&mut cx, handle);

    // The keyboard's way to an earlier answer.
    cx.update_window(handle.into(), |_, window, cx| {
        ws.update(cx, |ws, cx| ws.set_composer_text("/copy 2", window, cx));
    })
    .unwrap();
    press(&mut cx, handle, "enter");
    assert_eq!(clipboard(&mut cx).as_deref(), Some("The first answer."));
    assert_eq!(
        saying(&mut cx, &ws),
        Some(agent::present::copied_response_back(2, 17))
    );

    // The last turn is open (rows: the first turn folded, then this one's
    // message and answer): its message, its answer (block 1), and the code
    // in it, each alone.
    assert_eq!(
        label(&mut cx, "copy-message-1").as_deref(),
        Some("Copy your message")
    );
    hover(&mut cx, ElementId::from(("user", 1usize)));
    super::cards::click(&mut cx, handle, ElementId::Name("copy-message-1".into()));
    assert_eq!(clipboard(&mut cx).as_deref(), Some("what is it?"));
    assert_eq!(
        label(&mut cx, "copy-message-1").as_deref(),
        Some("Copied"),
        "the control says it copied"
    );
    hover(&mut cx, ElementId::from(("answer", 2usize)));
    super::cards::click(&mut cx, handle, ElementId::Name("copy-answer-1-1".into()));
    assert_eq!(
        clipboard(&mut cx).as_deref(),
        Some("Run it:\n\n```sh\ncargo test\n```\n\nThen [2Jread."),
        "the answer as the model wrote it, scrubbed"
    );
    assert_eq!(
        label(&mut cx, "copy-message-1").as_deref(),
        Some("Copy your message"),
        "one part says it copied at a time"
    );
    // The code block's control is keyed by where the block starts in the
    // answer.
    let code = (0..40)
        .map(|start| format!("copy-code-1-1-{start}"))
        .find(|id| label(&mut cx, id).is_some())
        .expect("the code block has its copy control");
    super::cards::click(&mut cx, handle, ElementId::Name(code.into()));
    assert_eq!(
        clipboard(&mut cx)
            .map(|code| code.trim_end().to_string())
            .as_deref(),
        Some("cargo test"),
        "the code alone"
    );
}

/// `/clear` starts a new conversation: the turns, the queue and the cards go,
/// the next message is a new session's. A turn that runs makes it ask first,
/// and `esc` keeps the conversation.
fn clear(mut cx: HeadlessAppContext) {
    let (handle, ws) = window(&mut cx, PathBuf::from("/Users/you/lulu-coding-agent"));
    for route in ROUTES {
        answered(&mut cx, &ws, &[text("An answer.")]);
        cx.update(|cx| {
            ws.update(cx, |ws, _| {
                ws.current = Some("s-1".to_string());
                ws.notices.push("an old notice".to_string());
            });
        });
        assert_eq!(turns(&mut cx, &ws), 1);
        ask(&mut cx, handle, &ws, Builtin::Clear, route);
        assert_eq!(
            turns(&mut cx, &ws),
            0,
            "{route:?}: the conversation is gone"
        );
        cx.update(|cx| {
            let ws = ws.read(cx);
            assert_eq!(
                ws.current, None,
                "{route:?}: the next message reserves an id"
            );
            assert!(ws.notices.is_empty());
            assert_eq!(
                ws.open_popover_kind(),
                None,
                "{route:?}: a turn that ended asks nothing"
            );
        });
        // With no agent to reset, the view is cleared all the same and says so.
        assert_eq!(
            saying(&mut cx, &ws).as_deref(),
            Some(agent::present::CLEARED_AGENT_GONE)
        );
    }

    // While a turn runs, with a message queued behind it and a side question
    // open, it asks first.
    cx.update(|cx| ws.update(cx, |ws, cx| ws.begin_turn("first", cx)));
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        window.input("second", cx);
        window.press("enter", cx);
        window.render_frame(cx);
    })
    .unwrap();
    assert!(
        has(&mut cx, handle, ("queued", 0usize)),
        "queued behind the turn"
    );
    for route in ROUTES {
        ask(&mut cx, handle, &ws, Builtin::Clear, route);
        cx.update(|cx| {
            assert_eq!(
                ws.read(cx).open_popover_kind(),
                Some(Which::Clear),
                "{route:?}"
            );
        });
        assert_eq!(
            turns(&mut cx, &ws),
            1,
            "nothing is cleared before the answer"
        );
        // The safe row has the focus: enter keeps the conversation.
        press(&mut cx, handle, "enter");
        cx.update(|cx| assert_eq!(ws.read(cx).open_popover_kind(), None));
        assert_eq!(turns(&mut cx, &ws), 1, "{route:?}: kept");
        assert!(has(&mut cx, handle, ("queued", 0usize)));
    }
    ask(&mut cx, handle, &ws, Builtin::Clear, Route::Composer);
    press(&mut cx, handle, "escape");
    assert_eq!(turns(&mut cx, &ws), 1, "esc keeps the conversation");
    ask(&mut cx, handle, &ws, Builtin::Clear, Route::Composer);
    cx.update_window(handle.into(), |_, window, cx| {
        window.click("popover-row-clear", cx);
        window.render_frame(cx);
    })
    .unwrap();
    assert_eq!(turns(&mut cx, &ws), 0, "cleared once confirmed");
    assert!(
        !has(&mut cx, handle, ("queued", 0usize)),
        "the queue is dropped"
    );
    cx.update(|cx| assert!(!ws.read(cx).conversation.running()));
}

/// `/skills`, the menu and the sidebar's Skills item open the sheet; a project
/// skill's switch pins and unpins its trust in the config in use, and the
/// sheet stays open; `/skills reload` narrows it to the Reload row.
fn skills(mut cx: HeadlessAppContext) {
    let folder = tempfile::tempdir().unwrap();
    let skill = folder.path().join(".agents/skills/demo");
    std::fs::create_dir_all(&skill).unwrap();
    std::fs::write(
        skill.join("SKILL.md"),
        "---\nname: demo\ndescription: A skill for the test\n---\nBody\n",
    )
    .unwrap();
    let (handle, ws) = window(&mut cx, folder.path().to_path_buf());
    let pins = |cx: &mut HeadlessAppContext| {
        cx.update(|cx| {
            use capability_skills::SkillsConfigExt as _;
            ws.read(cx).facts.config().skills_trusted_pins().len()
        })
    };
    for route in ROUTES {
        ask(&mut cx, handle, &ws, Builtin::Skills, route);
        cx.update(|cx| {
            assert_eq!(
                ws.read(cx).open_popover_kind(),
                Some(Which::Skills),
                "{route:?}"
            );
        });
        assert!(
            has(&mut cx, handle, "popover-row-project:demo"),
            "{route:?}"
        );
        assert!(has(&mut cx, handle, "popover-row-reload"), "{route:?}");
        // Skills is open-ended: it has a filter.
        assert!(has(&mut cx, handle, "popover-filter"), "{route:?}");
        press(&mut cx, handle, "escape");
    }

    // The act a button or the menu bar dispatches (the sidebar's foot, which
    // had a Skills item, is gone).
    cx.update_window(handle.into(), |_, window, cx| {
        window.dispatch_action(Box::new(Do(Act::Command(Builtin::Skills))), cx);
        window.render_frame(cx);
    })
    .unwrap();
    cx.update(|cx| {
        assert_eq!(
            ws.read(cx).open_popover_kind(),
            Some(Which::Skills),
            "the act"
        );
    });

    // Trust it, and the sheet is still there; trust it no more.
    assert_eq!(pins(&mut cx), 0);
    for (flipped, now) in [("trusted", 1), ("untrusted", 0)] {
        cx.update_window(handle.into(), |_, window, cx| {
            window.click("popover-row-project:demo", cx);
            window.render_frame(cx);
        })
        .unwrap();
        assert_eq!(pins(&mut cx), now, "{flipped}");
        cx.update(|cx| assert_eq!(ws.read(cx).open_popover_kind(), Some(Which::Skills)));
    }
    press(&mut cx, handle, "escape");

    // `/skills reload` fills the filter.
    cx.update_window(handle.into(), |_, window, cx| {
        ws.update(cx, |ws, cx| {
            ws.set_composer_text("/skills reload", window, cx);
        });
    })
    .unwrap();
    press(&mut cx, handle, "enter");
    cx.update(|cx| assert_eq!(ws.read(cx).open_popover_kind(), Some(Which::Skills)));
    assert!(has(&mut cx, handle, "popover-row-reload"));
    assert!(
        !has(&mut cx, handle, "popover-row-project:demo"),
        "the filter narrowed it"
    );
    press(&mut cx, handle, "enter");
    assert_eq!(
        saying(&mut cx, &ws),
        None,
        "with no agent to rebuild, nothing is refreshed and nothing is said"
    );
    assert_eq!(turns(&mut cx, &ws), 0, "no command started a turn");
}

/// What a stand-in agent was asked.
#[derive(Clone, Debug, PartialEq)]
enum Seen {
    NewSession,
    Chat { session: String, text: String },
    Reload,
}

/// A link to a stand-in agent that writes down what it is asked, reserves
/// `s-new` for a session and answers a config reload with `reload`. With
/// `running` false the agent has stopped: its end of the channel is dropped.
fn stand_in(
    running: bool,
    reload: Result<Option<agent::ModelRef>, String>,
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
                        let _ = reply.send(reload.clone());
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
        memory: memory.handle(),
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

/// `/clear` while a turn runs, with a message queued behind it: the queue and
/// the id go at once, what the old turn still sends is dropped, and a message
/// written meanwhile waits for the agent's `SessionCleared` and then goes
/// under a new session, never the old one.
fn clear_behind_a_turn(mut cx: HeadlessAppContext) {
    let (link, log, _dir) = stand_in(true, Ok(None));
    let (handle, ws) = window_with(&mut cx, PathBuf::from("/Users/you/lulu"), Some(link));
    cx.update(|cx| {
        ws.update(cx, |ws, cx| {
            ws.current = Some("s-old".to_string());
            ws.begin_turn("first", cx);
        });
    });
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        window.input("second", cx);
        window.press("enter", cx);
        window.render_frame(cx);
    })
    .unwrap();
    assert!(has(&mut cx, handle, ("queued", 0usize)));

    ask(&mut cx, handle, &ws, Builtin::Clear, Route::Composer);
    cx.update_window(handle.into(), |_, window, cx| {
        window.click("popover-row-clear", cx);
        window.render_frame(cx);
    })
    .unwrap();
    settle(&mut cx);
    assert_eq!(
        seen(&log),
        [Seen::NewSession],
        "the agent was asked to reset"
    );
    assert!(
        !has(&mut cx, handle, ("queued", 0usize)),
        "the queue went at once"
    );
    assert_eq!(turns(&mut cx, &ws), 0);
    cx.update(|cx| assert_eq!(ws.read(cx).current, None, "and the id"));
    assert_eq!(
        saying(&mut cx, &ws).as_deref(),
        Some(agent::present::CONVERSATION_CLEARED)
    );

    // Written while the agent still ends the old turn: it waits.
    cx.update_window(handle.into(), |_, window, cx| {
        window.input("third", cx);
        window.press("enter", cx);
        window.render_frame(cx);
    })
    .unwrap();
    assert!(
        has(&mut cx, handle, ("queued", 0usize)),
        "queued behind the clear"
    );

    // The cancelled turn ends in a batch of its own, as the pump can deliver
    // it, with what it still said and saved.
    cx.update(|cx| {
        ws.update(cx, |ws, cx| {
            ws.apply_events(vec![text("late words")], cx);
            ws.apply_events(
                vec![
                    AgentEvent::SessionSaved {
                        session_id: "s-old".to_string(),
                    },
                    AgentEvent::TurnIdle,
                ],
                cx,
            );
        });
    });
    settle(&mut cx);
    assert_eq!(
        seen(&log),
        [Seen::NewSession],
        "nothing went to the old session"
    );
    assert_eq!(turns(&mut cx, &ws), 0, "the old turn does not come back");
    cx.update(|cx| assert_eq!(ws.read(cx).current, None));
    assert!(has(&mut cx, handle, ("queued", 0usize)));

    // The agent answers: the queue goes, under a new session.
    cx.update(|cx| {
        ws.update(cx, |ws, cx| {
            ws.apply_events(vec![AgentEvent::SessionCleared], cx);
        });
    });
    settle(&mut cx);
    assert_eq!(
        seen(&log),
        [
            Seen::NewSession,
            Seen::Chat {
                session: "s-new".to_string(),
                text: "third".to_string()
            }
        ]
    );
    cx.update(|cx| assert_eq!(ws.read(cx).current.as_deref(), Some("s-new")));
}

/// `/clear` with the agent stopped clears the view and says so, not that it
/// cleared the conversation.
fn clear_with_the_agent_stopped(mut cx: HeadlessAppContext) {
    let (link, log, _dir) = stand_in(false, Ok(None));
    let (handle, ws) = window_with(&mut cx, PathBuf::from("/Users/you/lulu"), Some(link));
    answered(&mut cx, &ws, &[text("An answer.")]);
    cx.update(|cx| ws.update(cx, |ws, _| ws.current = Some("s-old".to_string())));
    ask(&mut cx, handle, &ws, Builtin::Clear, Route::Palette);
    assert_eq!(turns(&mut cx, &ws), 0, "the view is cleared all the same");
    cx.update(|cx| assert_eq!(ws.read(cx).current, None));
    assert_eq!(
        saying(&mut cx, &ws).as_deref(),
        Some(agent::present::CLEARED_AGENT_GONE)
    );
    assert!(seen(&log).is_empty());
}

fn block_on<F: std::future::Future>(work: F) -> F::Output {
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(work)
}

/// `/archive` puts the session away and starts a new one, as the terminal's
/// does, from the composer, the palette and the menu: the saved session is
/// kept and marked, the view is cleared as `/clear` clears it, and the tray says
/// what the SDK says. A turn that runs refuses it, and with nothing saved yet
/// it says to send a message first.
fn archive(mut cx: HeadlessAppContext) {
    let (link, log, _dir) = stand_in(true, Ok(None));
    let memory = Arc::clone(&link.memory);
    let (handle, ws) = window_with(&mut cx, PathBuf::from("/Users/you/lulu"), Some(link));
    for (n, route) in ROUTES.into_iter().enumerate() {
        let id = format!("s-{n}");
        block_on(memory.save_transcript(
            &id,
            &[agent::Message::user("fix the bridge")],
            "m",
            "/Users/you/lulu",
        ))
        .unwrap();
        answered(&mut cx, &ws, &[text("An answer.")]);
        cx.update(|cx| ws.update(cx, |ws, _| ws.current = Some(id.clone())));
        ask(&mut cx, handle, &ws, Builtin::Archive, route);
        settle(&mut cx);
        assert!(
            block_on(memory.session_meta(&id)).unwrap().archived,
            "{route:?}: kept, and put away"
        );
        assert_eq!(turns(&mut cx, &ws), 0, "{route:?}: the view is cleared");
        cx.update(|cx| assert_eq!(ws.read(cx).current, None, "{route:?}"));
        assert_eq!(
            saying(&mut cx, &ws).as_deref(),
            Some("Archived fix the bridge"),
            "{route:?}"
        );
        // The agent answers the reset, as it does, which ends the wait.
        cx.update(|cx| {
            ws.update(cx, |ws, cx| {
                ws.apply_events(vec![AgentEvent::SessionCleared], cx);
            });
        });
    }
    assert_eq!(seen(&log), vec![Seen::NewSession; 3]);

    // While a turn runs it is refused and nothing is cleared.
    block_on(memory.save_transcript(
        "s-busy",
        &[agent::Message::user("busy")],
        "m",
        "/Users/you/lulu",
    ))
    .unwrap();
    cx.update(|cx| {
        ws.update(cx, |ws, cx| {
            ws.current = Some("s-busy".to_string());
            ws.begin_turn("first", cx);
        });
    });
    ask(&mut cx, handle, &ws, Builtin::Archive, Route::Palette);
    settle(&mut cx);
    assert!(!block_on(memory.session_meta("s-busy")).unwrap().archived);
    assert_eq!(turns(&mut cx, &ws), 1, "nothing is cleared");
    cx.update(|cx| {
        assert_eq!(
            ws.read(cx).notices.last().map(String::as_str),
            Some(agent::present::session_in_use("s-busy").as_str())
        );
    });

    // Nothing saved yet: no id to put away.
    let (link, _log, _dir) = stand_in(true, Ok(None));
    let (handle, ws) = window_with(&mut cx, PathBuf::from("/Users/you/lulu"), Some(link));
    ask(&mut cx, handle, &ws, Builtin::Archive, Route::Composer);
    settle(&mut cx);
    cx.update(|cx| {
        assert_eq!(
            ws.read(cx).notices.last().map(String::as_str),
            Some(agent::present::ARCHIVE_NOTHING_SAVED)
        );
    });
}

/// A trust switch and Reload say `Skills refreshed.` once the agent has
/// rebuilt from the config, and why not when it refused or is not there.
fn skills_say_it_when_the_agent_has_taken_the_config(mut cx: HeadlessAppContext) {
    let folder = tempfile::tempdir().unwrap();
    let skill = folder.path().join(".agents/skills/demo");
    std::fs::create_dir_all(&skill).unwrap();
    std::fs::write(
        skill.join("SKILL.md"),
        "---\nname: demo\ndescription: A skill for the test\n---\nBody\n",
    )
    .unwrap();
    for (reload, said) in [
        (Ok(None), capability_skills::sheet::REFRESHED.to_string()),
        (
            Err("a turn is running".to_string()),
            "The agent could not use it: a turn is running".to_string(),
        ),
    ] {
        let (link, log, _dir) = stand_in(true, reload);
        let (handle, ws) = window_with(&mut cx, folder.path().to_path_buf(), Some(link));
        for row in ["popover-row-project:demo", "popover-row-reload"] {
            ask(&mut cx, handle, &ws, Builtin::Skills, Route::Menu);
            let before = seen(&log).len();
            cx.update_window(handle.into(), |_, window, cx| {
                window.click(row, cx);
                window.render_frame(cx);
            })
            .unwrap();
            settle(&mut cx);
            assert_eq!(seen(&log).len(), before + 1, "{row}: the agent rebuilt");
            assert_eq!(saying(&mut cx, &ws), Some(said.clone()), "{row}");
            press(&mut cx, handle, "escape");
        }
    }
}

pub(crate) fn run(context: impl Fn() -> HeadlessAppContext) {
    status(context());
    copy(context());
    copy_each_part(context());
    clear(context());
    clear_behind_a_turn(context());
    clear_with_the_agent_stopped(context());
    archive(context());
    skills(context());
    skills_say_it_when_the_agent_has_taken_the_config(context());
}

/// The four commands against a started agent, in the live flow: `/status`
/// shows the agent's own report, `/skills` lists what its folders hold,
/// `/copy` takes the answer its last turn streamed, and `/clear` resets the
/// agent, so the next message is saved as a session of its own.
pub(crate) fn then_run_them_live(
    cx: &mut HeadlessAppContext,
    handle: gpui_kit::AnyWindowHandle,
    shell: &Entity<lulu_app::views::Shell>,
    ws: &Entity<Workspace>,
) {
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
            ws.update(cx, |ws, cx| ws.set_composer_text(line, window, cx));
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
        cx.update(|cx| !ws.read(cx).conversation.running())
    });
    let before = cx.update(|cx| ws.read(cx).conversation.turns().len());
    assert!(before > 0, "the live flow said something");
    let old_id = cx
        .update(|cx| ws.read(cx).current.clone())
        .expect("a saved session");

    // /status: the agent's report, asked for on the session's id.
    typed(cx, "/status");
    wait(cx, "the report", &|cx| {
        cx.update_window(handle, |_, window, _| {
            window.try_find("popover-row-Workspace/cwd").is_some()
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

    // /skills: this folder has none; Reload is there.
    typed(cx, "/skills");
    cx.update_window(handle, |_, window, _| {
        assert!(window.try_find("popover-row-reload").is_some());
    })
    .unwrap();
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
        cx.update(|cx| ws.read(cx).saying(cx)),
        Some(agent::present::copied_last_response(copied.chars().count()))
    );

    // /clear: the agent resets and answers, and the next message is a new
    // session's.
    typed(cx, "/clear");
    wait(cx, "the conversation to clear", &|cx| {
        cx.update(|cx| ws.read(cx).conversation.turns().is_empty())
    });
    cx.update(|cx| assert_eq!(ws.read(cx).current, None));
    cx.update_window(handle, |_, window, cx| {
        window.input("and again", cx);
        window.render_frame(cx);
        window.click("send", cx);
        window.render_frame(cx);
    })
    .unwrap();
    wait(cx, "the new session to be saved", &|cx| {
        cx.update(|cx| {
            let ws = ws.read(cx);
            !ws.conversation.running() && ws.current.is_some()
        })
    });
    cx.update(|cx| {
        let ws = ws.read(cx);
        assert_ne!(ws.current.as_deref(), Some(old_id.as_str()));
        assert_eq!(ws.conversation.turns().len(), 1, "only the new message");
    });
}
