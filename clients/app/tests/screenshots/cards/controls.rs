//! The keys and buttons around a card: the esc ladder, the keyboard, a problem's buttons, stop.

use super::*;

// -- the esc ladder ---------------------------------------------------------

/// `esc` does the first of tui.md §6.2's rungs that applies: a popover, the
/// question's safe choice, the shell card, the aside card, the turn, the
/// text. One press never cancels a turn by accident.
pub(super) fn esc_walks_the_ladder(mut cx: HeadlessAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let agent = linked(&mut cx, dir.path().to_path_buf());
    let session_view = &agent.session_view;
    agent.begin(&mut cx, "work");
    agent.apply(&mut cx, vec![edit("e1", SHELL_RS), approval(1, "e1")]);
    let run = agent::shell::local_tool_block(
        "run",
        json!({"value": "ls"}),
        agent::turn::ToolStatus::Done,
        "a\nb",
        Some(4),
    );
    cx.update(|cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.shell_finished(run, cx);
            session_view.ask_aside("what is a hook?", "what is a hook?".to_string(), cx);
        });
    });
    render(&mut cx, agent.handle);
    assert!(has(&mut cx, agent.handle, "question"));
    assert!(has(&mut cx, agent.handle, "shell-card"));
    assert!(has(&mut cx, agent.handle, "aside-card"));

    // 1. The question first: its safe choice. The turn is stopped by the deny.
    press(&mut cx, agent.handle, "escape");
    assert_eq!(
        agent.wait_for_seen(&mut cx, 2),
        [Seen::Answer(1, ApprovalAnswer::Deny), Seen::CancelDenied]
    );
    assert!(!has(&mut cx, agent.handle, "question"));
    assert!(has(&mut cx, agent.handle, "shell-card"), "not yet");
    // 2. The shell card's runs are left out; the turn goes on.
    cx.update_window(agent.handle.into(), |_, window, cx| {
        window.input("a draft", cx);
        window.render_frame(cx);
    })
    .unwrap();
    press(&mut cx, agent.handle, "escape");
    assert!(!has(&mut cx, agent.handle, "shell-card"));
    assert!(has(&mut cx, agent.handle, "aside-card"));
    assert_eq!(agent.seen().len(), 2, "no stop yet");
    // 3. Then the aside.
    press(&mut cx, agent.handle, "escape");
    assert!(!has(&mut cx, agent.handle, "aside-card"));
    assert_eq!(agent.seen().len(), 2, "no stop yet");
    // 4. Then the turn (the typed text stays).
    press(&mut cx, agent.handle, "escape");
    assert_eq!(agent.wait_for_seen(&mut cx, 3)[2], Seen::Cancel);
    cx.update(|cx| assert_eq!(session_view.read(cx).draft(cx), "a draft"));
    // 5. Then the text, on the second press.
    agent.apply(&mut cx, vec![AgentEvent::TurnIdle]);
    press(&mut cx, agent.handle, "escape");
    cx.update(|cx| {
        assert_eq!(
            session_view.read(cx).draft(cx),
            "a draft",
            "the first only arms"
        );
    });
    press(&mut cx, agent.handle, "escape");
    cx.update(|cx| assert_eq!(session_view.read(cx).draft(cx), ""));
}

// -- the keyboard under a question -------------------------------------------

/// A key typed into the palette or a popover never answers a question that
/// arrives while it is open; `esc` closes it first; and once it is closed the
/// card has the keyboard back, whichever way it was closed.
pub(super) fn the_keyboard_is_never_the_questions_while_something_is_open(
    mut cx: HeadlessAppContext,
) {
    let dir = tempfile::tempdir().unwrap();
    let agent = linked(&mut cx, dir.path().to_path_buf());
    let session_view = &agent.session_view;
    cx.update(lulu_app::keymap::bind);
    agent.begin(&mut cx, "work");

    // The palette is open; the question arrives; keys typed there do nothing
    // to it, and `enter` picks nothing for it.
    cx.update_window(agent.handle.into(), |_, window, cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.open_palette(window, cx);
        });
        window.render_frame(cx);
    })
    .unwrap();
    agent.apply(&mut cx, vec![edit("e1", SHELL_RS), approval(1, "e1")]);
    for key in ["y", "a", "n", "enter"] {
        press(&mut cx, agent.handle, key);
    }
    std::thread::sleep(Duration::from_millis(100));
    assert!(agent.seen().is_empty(), "nothing reached the agent");
    cx.update(|cx| {
        assert!(session_view.read(cx).question().is_some(), "still waiting");
    });
    // `esc` closes the palette before it answers anything: the first clears
    // the filter the letters went into, the second closes it.
    press(&mut cx, agent.handle, "escape");
    press(&mut cx, agent.handle, "escape");
    cx.update(|cx| {
        let session_view = session_view.read(cx);
        assert!(session_view.palette().is_none(), "closed first");
        assert!(session_view.question().is_some(), "not denied");
    });
    assert!(agent.seen().is_empty());
    // Closed, the card has the keyboard back: a letter answers.
    render(&mut cx, agent.handle);
    render(&mut cx, agent.handle);
    press(&mut cx, agent.handle, "y");
    assert_eq!(
        agent.wait_for_seen(&mut cx, 1),
        [Seen::Answer(1, ApprovalAnswer::AllowOnce)]
    );

    // A popover opened from the card's own `why am I asked?` advice, then
    // closed by `esc`, leaves the keys working.
    agent.apply(&mut cx, vec![edit("e2", SHELL_RS), approval(2, "e2")]);
    cx.update_window(agent.handle.into(), |_, window, cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.open_popover(lulu_app::views::TrayFact::Mode, window, cx);
        });
        window.render_frame(cx);
    })
    .unwrap();
    press(&mut cx, agent.handle, "y");
    assert_eq!(
        agent.seen().len(),
        1,
        "a letter in the popover answers nothing"
    );
    press(&mut cx, agent.handle, "escape");
    cx.update(|cx| assert!(session_view.read(cx).open_popover_kind().is_none()));
    render(&mut cx, agent.handle);
    render(&mut cx, agent.handle);
    press(&mut cx, agent.handle, "n");
    assert_eq!(
        agent.wait_for_seen(&mut cx, 3)[1..],
        [Seen::Answer(2, ApprovalAnswer::Deny), Seen::CancelDenied]
    );
}

/// A question that arrives while Settings or Help is up does not take the
/// keyboard from the sheet: a letter typed there answers nothing, `esc` closes
/// the sheet before it answers anything, and the card has the keys back after.
pub(super) fn a_question_never_takes_the_keyboard_from_a_sheet(mut cx: HeadlessAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let agent = linked(&mut cx, dir.path().to_path_buf());
    let session_view = &agent.session_view;
    cx.update(lulu_app::keymap::bind);
    agent.begin(&mut cx, "work");
    for help in [false, true] {
        // The review pane is open under the sheet, and gives way to the
        // question: it must not take the keyboard from the sheet on its way out.
        cx.update_window(agent.handle.into(), |_, window, cx| {
            session_view.update(cx, |session_view, cx| {
                session_view.open_pane(lulu_app::views::Tab::Steps, window, cx);
            });
            window.render_frame(cx);
        })
        .unwrap();
        cx.update(|cx| assert!(session_view.read(cx).pane_open(), "the pane is open"));
        // The sheet goes up with the turn running; the question arrives under it.
        cx.update(|cx| {
            if help {
                lulu_app::views::help::open(lulu_app::help_sections::HelpSection::Keys, cx);
            } else {
                lulu_app::views::settings::open(lulu_app::views::settings::Show::default(), cx);
            }
        });
        render(&mut cx, agent.handle);
        let id = if help { 3 } else { 1 };
        agent.apply(
            &mut cx,
            vec![
                edit(&format!("e{id}"), SHELL_RS),
                approval(id, &format!("e{id}")),
            ],
        );
        render(&mut cx, agent.handle);
        render(&mut cx, agent.handle);
        for key in ["y", "a", "n", "enter"] {
            press(&mut cx, agent.handle, key);
        }
        std::thread::sleep(Duration::from_millis(100));
        let before = agent.seen().len();
        cx.update(|cx| {
            assert!(session_view.read(cx).question().is_some(), "still waiting");
            assert!(!session_view.read(cx).pane_open(), "the pane gave way");
            assert_eq!(
                session_view.read(cx).composer_text(cx),
                "",
                "the composer took no letters"
            );
            assert!(
                lulu_app::views::settings::current(cx).is_some() != help
                    && lulu_app::views::help::current(cx).is_some() == help,
                "the sheet is still up"
            );
        });
        // `esc` closes the sheet, not the question (Help's first clears the
        // filter the letters went into); then the card answers.
        for _ in 0..3 {
            let up = cx.update(|cx| {
                lulu_app::views::settings::current(cx).is_some()
                    || lulu_app::views::help::current(cx).is_some()
            });
            if !up {
                break;
            }
            press(&mut cx, agent.handle, "escape");
        }
        cx.update(|cx| {
            assert!(lulu_app::views::settings::current(cx).is_none());
            assert!(lulu_app::views::help::current(cx).is_none());
        });
        cx.update(|cx| assert!(session_view.read(cx).question().is_some(), "not denied"));
        assert_eq!(agent.seen().len(), before, "nothing reached the agent");
        render(&mut cx, agent.handle);
        render(&mut cx, agent.handle);
        press(&mut cx, agent.handle, "y");
        agent.wait_for_seen(&mut cx, before + 1);
    }
}

// -- outside a turn, and the pane ----------------------------------------------

/// A question outside a turn (the pane's own revert or commit asks the same
/// way) shows on the card, and a deny there sends the answer and the stop but
/// settles no step of a turn, since none runs. A question of the agent's
/// closes the pane, as the TUI closes its detail view; a reopened pane is
/// closed by `esc` before the question is answered.
pub(super) fn a_question_outside_a_turn_and_the_pane(mut cx: HeadlessAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let agent = linked(&mut cx, dir.path().to_path_buf());
    let session_view = &agent.session_view;
    agent.apply(&mut cx, vec![edit("p1", SHELL_RS), approval(1, "p1")]);
    assert!(has(&mut cx, agent.handle, "question"), "shown on the card");
    cx.update(|cx| assert!(!session_view.read(cx).conversation.running()));
    press(&mut cx, agent.handle, "n");
    assert_eq!(
        agent.wait_for_seen(&mut cx, 2),
        [Seen::Answer(1, ApprovalAnswer::Deny), Seen::CancelDenied]
    );
    let settled = agent.blocks(&mut cx).into_iter().any(|block| {
        matches!(
            block,
            Block::ToolCall { call_id, status, .. }
                if call_id == "p1" && status != agent::turn::ToolStatus::Running
        )
    });
    assert!(!settled, "no turn runs, so no step is marked denied");

    // The pane gives way to an agent's question, and esc closes it first when
    // it is reopened over one.
    agent.begin(&mut cx, "work");
    cx.update_window(agent.handle.into(), |_, window, cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.open_pane(lulu_app::views::Tab::Steps, window, cx);
        });
        window.render_frame(cx);
    })
    .unwrap();
    agent.apply(&mut cx, vec![edit("p2", SHELL_RS), approval(2, "p2")]);
    cx.update(|cx| assert!(!session_view.read(cx).pane_open(), "the pane gave way"));
    cx.update_window(agent.handle.into(), |_, window, cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.open_pane(lulu_app::views::Tab::Steps, window, cx);
        });
        window.render_frame(cx);
    })
    .unwrap();
    cx.update(|cx| assert!(session_view.read(cx).pane_open(), "reopened"));
    press(&mut cx, agent.handle, "y");
    assert_eq!(
        agent.seen().len(),
        2,
        "a key in the pane answers nothing: {:?}",
        agent.seen()
    );
    press(&mut cx, agent.handle, "escape");
    cx.update(|cx| {
        let session_view = session_view.read(cx);
        assert!(!session_view.pane_open(), "esc closed the pane first");
        assert!(session_view.question().is_some(), "and did not deny");
    });
}

/// The buttons after a problem: the first is primary and is what `enter`
/// does on an empty composer; the rest are the TUI's commands.
pub(super) fn problem_buttons_do_what_the_tui_offers(mut cx: HeadlessAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let agent = linked(&mut cx, dir.path().to_path_buf());
    let ways = |cx: &mut HeadlessAppContext| -> Vec<String> {
        (0..4_usize)
            .filter_map(|at| {
                (0..8_usize).find_map(|index| label_of(cx, agent.handle, ("way", index * 8 + at)))
            })
            .collect()
    };

    // Stopped early: Resume / Start over / Try another model…
    agent.begin(&mut cx, "run the suite");
    agent.apply(
        &mut cx,
        vec![
            stalled(false),
            AgentEvent::Done {
                input_tokens: 10,
                output_tokens: 3,
            },
            AgentEvent::TurnIdle,
        ],
    );
    assert_eq!(
        ways(&mut cx),
        ["Resume", "Start over", "Try another model…"]
    );
    // `enter` on an empty composer is the first button: any message resumes.
    press(&mut cx, agent.handle, "enter");
    let seen = agent.wait_for_seen(&mut cx, 1);
    assert_eq!(
        seen[0],
        Seen::Chat {
            text: "continue".to_string(),
            images: Vec::new()
        }
    );
    // Once a turn runs again the problem has been answered: no buttons.
    assert!(ways(&mut cx).is_empty());

    // Out of memory: Try again / Compact the conversation / Cap the window…
    agent.apply(
        &mut cx,
        vec![AgentEvent::Error {
            message: "[prefill] 9,412 tokens exceed the 8,192-token guard".to_string(),
            source: AgentErrorSource::OutOfMemory,
        }],
    );
    assert_eq!(
        ways(&mut cx),
        [
            "Try again",
            "Compact the conversation",
            "Cap the context window…"
        ]
    );
    // Compact the conversation goes through the command dispatcher, as a
    // typed `/compact` does: one implementation, whose notice is the reducer's
    // `Compacted` event (the button adds none of its own).
    let base = way_base(&mut cx, &agent).expect("the buttons");
    click(&mut cx, agent.handle, ("way", base + 1));
    assert_eq!(agent.wait_for_seen(&mut cx, 2)[1], Seen::Compact);
    assert!(
        !agent.blocks(&mut cx).iter().any(|block| matches!(
            block,
            Block::System { text } if text.starts_with("Compacted")
        )),
        "no notice of the button's own"
    );
    // Try again: the question is run again, from scratch, as a turn nobody
    // asked for; the notice says so.
    let base = way_base(&mut cx, &agent).expect("the buttons are still there");
    click(&mut cx, agent.handle, ("way", base));
    assert_eq!(agent.wait_for_seen(&mut cx, 3)[2], Seen::Retry);
    cx.update(|cx| assert!(agent.session_view.read(cx).conversation.running()));
    assert!(agent.blocks(&mut cx).iter().any(|block| matches!(
        block,
        Block::System { text } if text == agent::present::RETRYING
    )));
    assert!(ways(&mut cx).is_empty(), "answered by the turn that began");

    // The second stall: nothing resumes it any more. Start over / Try another
    // model…; the second opens the picker over the composer.
    agent.apply(
        &mut cx,
        vec![
            stalled(true),
            AgentEvent::Done {
                input_tokens: 10,
                output_tokens: 3,
            },
            AgentEvent::TurnIdle,
        ],
    );
    assert_eq!(ways(&mut cx), ["Start over", "Try another model…"]);
    // Where the TUI has no `enter` (a second stall), neither has the app.
    press(&mut cx, agent.handle, "enter");
    assert_eq!(agent.seen().len(), 3, "enter does nothing here");
    let base = way_base(&mut cx, &agent).expect("the buttons");
    click(&mut cx, agent.handle, ("way", base + 1));
    cx.update(|cx| {
        assert_eq!(
            agent.session_view.read(cx).open_popover_kind(),
            Some(lulu_app::views::TrayFact::Model)
        );
    });
}

/// The id every button of the latest problem is numbered from.
fn way_base(cx: &mut HeadlessAppContext, agent: &Linked) -> Option<usize> {
    let handle = agent.handle;
    cx.update_window(handle.into(), |_, window, _| {
        (0..400_usize)
            .map(|index| index * 8)
            .find(|base| window.try_find(("way", *base)).is_some())
    })
    .unwrap()
}

/// What a `!cmd` printed, from the step that ended it.
fn shell_output(block: &Block) -> String {
    let Block::ToolCall {
        result: Some(result),
        ..
    } = block
    else {
        unreachable!("a run ends as a step with a result: {block:?}");
    };
    serde_json::from_str::<serde_json::Value>(result).unwrap()["summary"]
        .as_str()
        .unwrap_or_default()
        .to_string()
}

/// A `!cmd` runs in the folder of the session it was typed in: the window has
/// a folder for each workspace, so two sessions print two folders, and neither
/// is the one the app was started in (the Finder starts an app in `/`).
pub(super) fn a_shell_command_runs_in_the_sessions_own_folder(mut cx: HeadlessAppContext) {
    let started_in = std::env::current_dir().unwrap().canonicalize().unwrap();
    for _ in 0..2 {
        let dir = tempfile::tempdir().unwrap();
        let agent = linked(&mut cx, dir.path().to_path_buf());
        let session_view = &agent.session_view;
        cx.update_window(agent.handle.into(), |_, window, cx| {
            window.input("!pwd", cx);
            window.render_frame(cx);
        })
        .unwrap();
        press(&mut cx, agent.handle, "enter");
        wait_for(&mut cx, agent.handle, "the run's card", |cx| {
            cx.update(|cx| session_view.read(cx).shell_runs().is_asking())
        });
        let block = cx.update(|cx| session_view.read(cx).shell_runs().asking()[0].block.clone());
        let printed = PathBuf::from(shell_output(&block));
        assert_eq!(printed, dir.path().canonicalize().unwrap());
        assert_ne!(printed, started_in, "not the folder the app started in");
    }
}

/// Whether process `pid` is alive (`kill -0`).
fn alive(pid: &str) -> bool {
    std::process::Command::new("kill")
        .args(["-0", pid])
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

/// The pid `file` holds, once it holds one.
fn pid_in(file: &Path) -> Option<String> {
    std::fs::read_to_string(file)
        .ok()
        .map(|pid| pid.trim().to_string())
        .filter(|pid| !pid.is_empty())
}

/// The running line has no Stop of its own: the composer's send button is a
/// square Stop while a turn runs, in the transcript and under Trace alike, and
/// a press on it asks the agent to cancel the turn.
pub(super) fn the_composers_stop_ends_a_running_turn_in_both_views(mut cx: HeadlessAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let agent = linked(&mut cx, dir.path().to_path_buf());
    agent.begin(&mut cx, "work");
    for (n, view) in [
        lulu_app::views::CentreColumn::Chat,
        lulu_app::views::CentreColumn::Trace,
    ]
    .into_iter()
    .enumerate()
    {
        cx.update(|cx| {
            agent
                .session_view
                .update(cx, |session_view, cx| session_view.set_view(view, cx));
        });
        render(&mut cx, agent.handle);
        assert!(
            has(&mut cx, agent.handle, "liveline"),
            "{view:?}: a turn runs"
        );
        assert!(
            !has(&mut cx, agent.handle, "stop"),
            "{view:?}: no Stop on the line"
        );
        click(&mut cx, agent.handle, "send");
        let seen = agent.wait_for_seen(&mut cx, n + 1);
        assert_eq!(
            seen,
            vec![Seen::Cancel; n + 1],
            "{view:?}: the composer's Stop cancels the turn"
        );
        agent.apply(&mut cx, vec![AgentEvent::TurnIdle]);
        cx.update(|cx| assert!(!agent.session_view.read(cx).conversation.running()));
        // The next turn, for the other view.
        agent.begin(&mut cx, "again");
    }
}

/// The Stop button and `esc` stop a running `!cmd` (tui.md §6.2, §9.18): the
/// shell and the `sleep` it started are killed, and the run ends as the
/// stopped step, which asks nothing. While a turn runs the first press stops
/// the command and the turn goes on; the next stops the turn.
pub(super) fn stop_stops_a_running_command(mut cx: HeadlessAppContext) {
    for (stop, turn) in [
        ("send", false),
        ("escape", false),
        ("send", true),
        ("escape", true),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let agent = linked(&mut cx, dir.path().to_path_buf());
        let session_view = &agent.session_view;
        let press_stop = |cx: &mut HeadlessAppContext| {
            if stop == "send" {
                click(cx, agent.handle, "send");
            } else {
                press(cx, agent.handle, "escape");
            }
        };
        if turn {
            agent.begin(&mut cx, "work");
        }
        cx.update_window(agent.handle.into(), |_, window, cx| {
            window.input("!echo $$ > shell; sleep 30 & echo $! > child; wait", cx);
            window.render_frame(cx);
        })
        .unwrap();
        press(&mut cx, agent.handle, "enter");
        wait_for(&mut cx, agent.handle, "the command to start", |_| {
            pid_in(&dir.path().join("shell")).is_some()
                && pid_in(&dir.path().join("child")).is_some()
        });
        let shell = pid_in(&dir.path().join("shell")).unwrap();
        let child = pid_in(&dir.path().join("child")).unwrap();
        cx.update(|cx| assert!(session_view.read(cx).shell_running()));

        press_stop(&mut cx);
        // A run is going until its end is handed in, so this is the stopped
        // step delivered: what follows is about where it was put.
        wait_for(
            &mut cx,
            agent.handle,
            "the stopped step to be delivered",
            |cx| cx.update(|cx| !session_view.read(cx).shell_running()),
        );
        wait_for(
            &mut cx,
            agent.handle,
            "the shell and its child to die",
            |_| !alive(&shell) && !alive(&child),
        );
        let stopped_rows = |cx: &mut HeadlessAppContext| {
            agent
                .blocks(cx)
                .iter()
                .filter(|block| {
                    matches!(
                        block,
                        Block::ToolCall { name, result: Some(result), .. }
                            if name == "run" && agent::present::is_unfinished_step(result)
                    )
                })
                .count()
        };
        if turn {
            // The turn goes on, nothing was sent to the agent, and the run
            // waits out the turn instead of landing between its steps (it was
            // delivered above).
            cx.update(|cx| assert!(session_view.read(cx).conversation.running()));
            assert!(agent.seen().is_empty(), "{:?}", agent.seen());
            assert_eq!(stopped_rows(&mut cx), 0);
            press_stop(&mut cx);
            assert_eq!(agent.wait_for_seen(&mut cx, 1)[0], Seen::Cancel);
            agent.apply(&mut cx, vec![AgentEvent::TurnIdle]);
        } else {
            wait_for(&mut cx, agent.handle, "the stopped step", |cx| {
                stopped_rows(cx) == 1
            });
        }
        wait_for(&mut cx, agent.handle, "the stopped step", |cx| {
            stopped_rows(cx) == 1
        });
        cx.update(|cx| {
            assert!(
                !session_view.read(cx).shell_runs().is_asking(),
                "nothing to save"
            );
        });
    }
}

/// The Trace view's plane and the keys: a press on it takes the keyboard
/// and `esc` there walks the composer's ladder (it stops the running turn);
/// while a question waits, a press on the plane still pans but leaves the
/// keyboard with the question card, so `n` denies.
pub(crate) fn the_trace_plane_hears_esc_and_leaves_the_question_its_keys(
    mut cx: HeadlessAppContext,
) {
    let lulu = repo();
    let file = lulu.join(SHELL_RS);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, KEYS_BEFORE).unwrap();
    let agent = linked(&mut cx, lulu);
    agent.begin(&mut cx, "read the card");
    agent.apply(
        &mut cx,
        vec![
            AgentEvent::RequestStart {
                n: 1,
                model: "m".to_string(),
                sent: crate::trace::sent(),
            },
            read("r1", SHELL_RS),
        ],
    );
    cx.update(|cx| {
        agent.session_view.update(cx, |session_view, cx| {
            session_view.set_view(lulu_app::views::CentreColumn::Trace, cx);
        });
    });
    render(&mut cx, agent.handle);
    let ground = |cx: &mut HeadlessAppContext| {
        let plane = cx
            .update_window(agent.handle.into(), |_, window, _| {
                window.find("trace-plane").bounds()
            })
            .unwrap();
        gpui_kit::point(plane.left() + px(12.), plane.bottom() - px(12.))
    };
    let at = ground(&mut cx);
    cx.update_window(agent.handle.into(), |_, window, cx| {
        window.drag(at, gpui_kit::point(at.x, at.y - px(30.)), cx);
    })
    .unwrap();
    render(&mut cx, agent.handle);
    press(&mut cx, agent.handle, "escape");
    assert_eq!(
        agent.wait_for_seen(&mut cx, 1),
        [Seen::Cancel],
        "esc on the plane stops the turn"
    );

    // A question: a drag on the plane pans, and `n` still denies.
    agent.apply(&mut cx, vec![edit("e1", SHELL_RS), approval(1, "e1")]);
    assert!(has(&mut cx, agent.handle, "question"));
    let pan = cx
        .update(|cx| agent.session_view.read(cx).trace_state().pan())
        .unwrap();
    let at = ground(&mut cx);
    cx.update_window(agent.handle.into(), |_, window, cx| {
        window.drag(at, gpui_kit::point(at.x + px(40.), at.y - px(40.)), cx);
    })
    .unwrap();
    render(&mut cx, agent.handle);
    assert_ne!(
        cx.update(|cx| agent.session_view.read(cx).trace_state().pan())
            .unwrap(),
        pan,
        "the press pans"
    );
    press(&mut cx, agent.handle, "n");
    assert_eq!(
        agent.wait_for_seen(&mut cx, 2)[1],
        Seen::Answer(1, ApprovalAnswer::Deny),
        "the question kept the keyboard"
    );
}
