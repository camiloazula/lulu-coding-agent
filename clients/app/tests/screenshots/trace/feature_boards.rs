//! The boards of a feature each: settings, tools added, shed, the same ids, a recording.

use super::*;

/// Two turns, and between them the model switched and the web search tool
/// turned off: drawn after the end of the turn they followed.
fn settings_session(cx: &mut HeadlessAppContext) -> (WindowHandle<Root>, Entity<SessionView>) {
    let mut session_view = None;
    let handle = open(cx, 1440., repo(), &mut session_view);
    let session_view = session_view.unwrap();
    cx.update(|cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.begin_turn("explain the turn reducer", cx);
        });
    });
    play(cx, handle, &session_view, short_turn());
    play(
        cx,
        handle,
        &session_view,
        vec![
            wait(2_000),
            Beat::Events(vec![AgentEvent::ModelChanged {
                was: "deepseek:deepseek-flash".parse().ok(),
                is: format!("omlx:{MODEL}").parse().ok(),
            }]),
            wait(8_000),
            Beat::Events(vec![AgentEvent::ToolsChanged {
                added: Vec::new(),
                removed: vec!["web_search".to_string()],
                changed: Vec::new(),
            }]),
            wait(20_000),
        ],
    );
    cx.update(|cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.begin_turn("and the trace?", cx);
        });
    });
    play(cx, handle, &session_view, updated_turn());
    cx.update(|cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.set_view(CentreColumn::Trace, cx);
        });
    });
    render(cx, handle);
    (handle, session_view)
}

/// The settings between two turns: `Model changed` and `Tool removed` after
/// the first turn's end, joined to nothing, `sliders-vertical` in
/// `chip_paste`; the model change chosen, its page saying was and is.
pub(crate) fn settings_board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let (handle, session_view) = settings_session(&mut cx);
    let (model, removed) = cx.update(|cx| {
        let trace = session_view.read(cx).conversation.trace();
        let of = |word: &str| {
            trace.turns[0]
                .nodes
                .iter()
                .find(
                    |node| matches!(&node.kind, NodeKind::Setting(change) if change.word() == word),
                )
                .expect("the change, in the turn it followed")
                .id
        };
        (of("Model changed"), of("Tool removed"))
    });
    open_node(&mut cx, handle, &session_view, 0, model);
    assert_eq!(one_selection(&mut cx, &session_view).node, model);
    assert_eq!(
        label_of(&mut cx, handle, card(model)),
        "Model changed: deepseek-flash → nemotron-3.5-lightning"
    );
    assert_eq!(
        label_of(&mut cx, handle, card(removed)),
        "Tool removed: web_search"
    );
    capture(
        &mut cx,
        handle,
        out,
        &crate::golden::named("app-trace-settings", dark),
    );
}

/// The 32 tools a browser plugin's MCP server offers, by their full names.
fn chrome_tools() -> Vec<String> {
    [
        "click",
        "close_page",
        "drag",
        "emulate",
        "evaluate_script",
        "fill",
        "fill_form",
        "get_console_message",
        "get_css_styles",
        "get_network_request",
        "handle_dialog",
        "hover",
        "lighthouse_audit",
        "list_console_messages",
        "list_network_requests",
        "list_pages",
        "navigate_page",
        "new_page",
        "performance_analyze_insight",
        "performance_start_trace",
        "performance_stop_trace",
        "press_key",
        "resize_page",
        "screencast_start",
        "screencast_stop",
        "select_page",
        "take_screenshot",
        "take_snapshot",
        "type_text",
        "upload_file",
        "wait_for",
        "scroll",
    ]
    .iter()
    .map(|tool| format!("mcp__lulu-chrome__chrome_{tool}"))
    .collect()
}

/// A plugin's MCP server added 32 tools before a turn: its card titled by
/// the server and the count, its caption a line a fact (the list counted),
/// its page a Details section and an `Added` section that lists the first
/// eight under their shared prefix, then `Show all 32`; each section folds
/// and copies.
pub(crate) fn tools_added_board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let mut session_view = None;
    let handle = open(&mut cx, 1440., repo(), &mut session_view);
    let session_view = session_view.unwrap();
    cx.update(|cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.begin_turn("explain the turn reducer", cx);
        });
    });
    play(&mut cx, handle, &session_view, short_turn());
    play(
        &mut cx,
        handle,
        &session_view,
        vec![
            wait(2_000),
            Beat::Events(vec![AgentEvent::ToolsChanged {
                added: chrome_tools(),
                removed: Vec::new(),
                changed: Vec::new(),
            }]),
            wait(2_000),
        ],
    );
    cx.update(|cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.set_view(CentreColumn::Trace, cx);
        });
    });
    render(&mut cx, handle);
    let added = node_of(
        &mut cx,
        &session_view,
        |node| matches!(&node.kind, NodeKind::Setting(change) if change.word() == "Tools added"),
    );
    assert_eq!(
        label_of(&mut cx, handle, card(added)),
        "Tools added: lulu-chrome · 32 tools"
    );
    rest_on(&mut cx, handle, card(added));
    assert_eq!(
        value_of(&mut cx, handle, "trace-caption"),
        "Added: 32 tools · Applies from: the next turn",
        "the list counted, never listed"
    );
    open_node(&mut cx, handle, &session_view, 0, added);
    let expanded = |cx: &mut HeadlessAppContext, id: &'static str| {
        cx.update_window(handle.into(), |_, window, _| {
            window.try_find(id).and_then(|found| found.expanded())
        })
        .unwrap()
    };
    assert_eq!(expanded(&mut cx, "pane-section-details"), Some(true));
    assert_eq!(expanded(&mut cx, "pane-section-list-added"), Some(true));
    assert!(has(&mut cx, handle, "pane-list-all-list-added"), "Show all");
    assert_eq!(
        label_of(&mut cx, handle, "pane-list-all-list-added"),
        "Show all 32"
    );
    capture(
        &mut cx,
        handle,
        out,
        &crate::golden::named("app-trace-tools-added", dark),
    );
    // The copy button puts the list whole on the clipboard, a name a line.
    click(&mut cx, handle, "pane-section-copy-list-added");
    let copied = cx.update(|cx| cx.read_from_clipboard().and_then(|item| item.text()));
    assert_eq!(copied, Some(chrome_tools().join("\n")));
    assert_eq!(
        expanded(&mut cx, "pane-section-list-added"),
        Some(true),
        "a copy never folds it"
    );
    // Show all, then a press on the header folds it; the fold is kept.
    click(&mut cx, handle, "pane-list-all-list-added");
    assert!(!has(&mut cx, handle, "pane-list-all-list-added"));
    click(&mut cx, handle, "pane-section-list-added");
    assert_eq!(expanded(&mut cx, "pane-section-list-added"), Some(false));
    assert!(!has(&mut cx, handle, "pane-list-list-added"));
    click(&mut cx, handle, "pane-section-details");
    assert!(!has(&mut cx, handle, "pane-facts"), "Details folded");
    click(&mut cx, handle, "pane-section-details");
    assert!(has(&mut cx, handle, "pane-facts"));
}

/// A turn whose third request was shed of two old tool results to fit.
fn shed_turn() -> Vec<Beat> {
    vec![
        Beat::Events(vec![request(1)]),
        wait(900),
        Beat::Events(vec![called(1, 14_000, 96, 9_000, 420)]),
        Beat::Events(vec![run("a", "ls -la")]),
        wait(30),
        Beat::Events(vec![crate::boards::run_end("a")]),
        Beat::Events(vec![request(2)]),
        wait(1_100),
        Beat::Events(vec![called(2, 21_000, 80, 14_000, 380)]),
        Beat::Events(vec![run("b", "find . -name '*.html'")]),
        wait(30),
        Beat::Events(vec![crate::boards::run_end("b")]),
        Beat::Events(vec![AgentEvent::Shed {
            n: 3,
            results: 2,
            tokens: 6_100,
            calls: vec![
                "Run ls -la".to_string(),
                "Run find . -name '*.html'".to_string(),
            ],
        }]),
        Beat::Events(vec![request(3)]),
        wait(1_800),
        Beat::Events(vec![text(
            "This project is a résumé site: three static pages, no build step.",
        )]),
        wait(600),
        Beat::Events(vec![answered(3, 29_000, 1_020, 24_000, 400)]),
        Beat::Events(done(64_000, 1_196)),
    ]
}

/// A shed aside on the request it was for: `Shed 2 old tool results`,
/// `6.1k freed`, chosen, its page naming the two runs it cut.
pub(crate) fn shed_board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let (handle, session_view) = trace_of(&mut cx, 1440., "explain this project", shed_turn());
    let shed = node_of(&mut cx, &session_view, |node| {
        matches!(
            node.kind,
            NodeKind::Context(agent::turn::trace::ContextAside::Shed(_))
        )
    });
    let aside = ("trace-aside", usize::try_from(shed.0).unwrap());
    open_node(&mut cx, handle, &session_view, 0, shed);
    assert_eq!(one_selection(&mut cx, &session_view).node, shed);
    assert_eq!(
        label_of(&mut cx, handle, aside),
        "Context: Shed 2 old tool results"
    );
    capture(
        &mut cx,
        handle,
        out,
        &crate::golden::named("app-trace-shed", dark),
    );
}

/// A turn that gives its calls the ids every turn gives them, `call_0` and
/// `call_1`, the second asked about before it runs.
fn same_ids_turn() -> Vec<Beat> {
    vec![
        Beat::Events(vec![request(1)]),
        wait(500),
        Beat::Events(vec![called(1, 9_000, 80, 6_000, 300)]),
        Beat::Events(vec![
            read("call_0", "src/lib.rs"),
            run("call_1", "cargo test"),
        ]),
        wait(20),
        Beat::Events(vec![read_end("call_0", 40)]),
        Beat::Events(vec![asks_to_run(9, "call_1", "cargo test")]),
    ]
}

/// The rest of [`same_ids_turn`] once the run is allowed.
fn same_ids_after() -> Vec<Beat> {
    vec![
        wait(30),
        Beat::Events(vec![crate::boards::run_end("call_1")]),
        Beat::Events(vec![request(2)]),
        wait(600),
        Beat::Events(vec![text("The tests pass.")]),
        Beat::Events(vec![answered(2, 9_500, 20, 8_000, 300)]),
        Beat::Events(done(18_500, 100)),
    ]
}

/// The calls on a walk, in its order.
fn calls_on(walk: &[WalkStop]) -> Vec<StepKey> {
    walk.iter()
        .map(StepKey::of_stop)
        .filter(|key| matches!(key, StepKey::Call(_)))
        .collect()
}

/// A call is one call: two turns that give their calls the
/// same ids. A press on each turn's call, the pane's previous and next, the
/// walk and a step opened from the conversation each land on that turn's
/// call; the question on the second turn's run is that run's, and its wait
/// sits on it.
pub(crate) fn a_call_is_one_call_across_turns(mut cx: HeadlessAppContext) {
    cx.update(lulu_app::keymap::bind);
    let mut session_view = None;
    let handle = open(&mut cx, 1440., repo(), &mut session_view);
    let session_view = session_view.unwrap();
    for (turn, prompt) in ["test it", "test it again"].into_iter().enumerate() {
        cx.update(|cx| {
            session_view.update(cx, |session_view, cx| session_view.begin_turn(prompt, cx));
        });
        play(&mut cx, handle, &session_view, same_ids_turn());
        // The question is this turn's run, and the row asked about is too.
        cx.update(|cx| {
            let session_view = session_view.read(cx);
            let question = session_view.conversation.question.as_ref().expect("asked");
            assert_eq!(question.call_id.as_deref(), Some("call_1"));
            let trace = session_view.conversation.trace();
            let wait = trace.turns[turn]
                .nodes
                .iter()
                .find(|node| matches!(node.kind, NodeKind::Waiting { .. }))
                .expect("the wait on the run");
            assert_eq!(
                wait.step,
                Some(agent::turn::trace::StepRef::Call(
                    agent::turn::trace::CallRef::new(turn, "call_1")
                ))
            );
            assert!(
                trace.turns[..turn].iter().all(|earlier| !earlier
                    .nodes
                    .iter()
                    .any(|node| matches!(node.kind, NodeKind::Waiting { .. })
                        && node.status == agent::turn::trace::NodeStatus::Waiting)),
                "no earlier call waits"
            );
        });
        cx.update_window(handle.into(), |_, window, cx| {
            window.click(("choice", 0usize), cx);
        })
        .unwrap();
        render(&mut cx, handle);
        play(&mut cx, handle, &session_view, same_ids_after());
    }
    cx.update(|cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.set_view(CentreColumn::Trace, cx);
        });
    });
    render(&mut cx, handle);
    let call_in = |cx: &mut HeadlessAppContext, turn: usize, id: &str| {
        cx.update(|cx| {
            session_view.read(cx).conversation.trace().turns[turn]
                .nodes
                .iter()
                .find(|node| matches!(&node.kind, NodeKind::Tool(facts) if facts.call.id == id))
                .expect("the call")
                .id
        })
    };
    for turn in [0, 1] {
        // A press on the turn's own `call_0`.
        let read = call_in(&mut cx, turn, "call_0");
        // The timeline takes the plane to the turn; a press on its read.
        click(&mut cx, handle, ("timeline-turn", turn));
        click(&mut cx, handle, card(read));
        assert_eq!(
            one_selection(&mut cx, &session_view).node,
            read,
            "turn {turn}"
        );
        assert_eq!(
            pane_step(&mut cx, &session_view),
            Some(call_key(turn, "call_0"))
        );
        // Next: the wait on the turn's own run, then the run.
        click(&mut cx, handle, "pane-next");
        let wait = one_selection(&mut cx, &session_view);
        assert_eq!(wait.turn, turn);
        click(&mut cx, handle, "pane-next");
        let run = call_in(&mut cx, turn, "call_1");
        assert_eq!(
            one_selection(&mut cx, &session_view).node,
            run,
            "turn {turn}"
        );
        assert_eq!(
            pane_step(&mut cx, &session_view),
            Some(call_key(turn, "call_1"))
        );
        // Previous comes back through the wait to the read.
        click(&mut cx, handle, "pane-previous");
        click(&mut cx, handle, "pane-previous");
        assert_eq!(one_selection(&mut cx, &session_view).node, read);
    }
    // A step opened from the conversation: the first turn's run.
    cx.update(|cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.set_view(CentreColumn::Chat, cx);
        });
    });
    render(&mut cx, handle);
    cx.update_window(handle.into(), |_, window, cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.open_step(call_key(0, "call_1"), window, cx);
        });
    })
    .unwrap();
    render(&mut cx, handle);
    let first_run = call_in(&mut cx, 0, "call_1");
    assert_eq!(one_selection(&mut cx, &session_view).node, first_run);
    assert_eq!(
        one_selection(&mut cx, &session_view).turn,
        0,
        "the first turn's"
    );
    // The walk holds each call once.
    let walk = cx.update(|cx| session_view.read(cx).conversation.trace().walk());
    assert_eq!(
        calls_on(&walk),
        [
            call_key(0, "call_0"),
            call_key(0, "call_1"),
            call_key(1, "call_0"),
            call_key(1, "call_1")
        ]
    );
}

/// A session an earlier launch saved: its first turn from before the record
/// was kept (your words and the answer), its second with its record
/// (`shed_turn`, run `r2`), opened as the sidebar opens it.
fn recorded_session(
    cx: &mut HeadlessAppContext,
    width: f32,
    height: f32,
) -> (WindowHandle<Root>, Entity<SessionView>) {
    let mut scratch = agent::turn::Transcript::new();
    let t0 = Instant::now();
    scratch.set_clock_origin(
        t0,
        std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(1_764_431_089),
    );
    let mut at = t0;
    scratch.begin_at(
        Some(agent::turn::UserMessage {
            text: "explain this project".to_string(),
            verb_len: None,
        }),
        at,
    );
    for beat in shed_turn() {
        match beat {
            Beat::Events(events) => {
                for event in events {
                    scratch.apply_at(&event, at);
                }
            }
            Beat::Wait(gap) => at += gap,
        }
    }
    let recorded = agent::turn::trace::Recorded::of(&scratch, &["r2"]);
    let answer = scratch.turn_view(0).unwrap().answer();
    let run: Arc<str> = Arc::from("r2");
    let saved = [
        agent::model::Message::user("what does the bridge do?"),
        agent::model::Message::assistant_text(
            "It runs the agent on a runtime of its own and hands calls over as futures.",
        ),
        agent::model::Message::user("explain this project").stamped(Some(&run), None),
        agent::model::Message::assistant_text(answer).stamped(Some(&run), None),
    ];
    let mut session_view = None;
    let handle = open_sized(cx, width, height, repo(), &mut session_view);
    let session_view = session_view.unwrap();
    cx.update(|cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.resume_saved("s-0".to_string(), &saved, &recorded, cx);
        });
    });
    render(cx, handle);
    (handle, session_view)
}

/// The saved session on the plane: the quiet row over the first turn only,
/// which kept no record, and the second drawn whole from its record.
pub(crate) fn recorded_trace_board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let (handle, session_view) = recorded_session(&mut cx, 1440., 1560.);
    cx.update(|cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.set_view(CentreColumn::Trace, cx);
        });
    });
    render(&mut cx, handle);
    assert!(
        has(&mut cx, handle, "trace-saved"),
        "over the unrecorded turn"
    );
    let trace = cx.update(|cx| session_view.read(cx).conversation.transcript().trace());
    assert!(trace.turns[0].saved && !trace.turns[1].saved);
    assert!(
        trace.turns[1].nodes.iter().any(|node| matches!(
            node.kind,
            NodeKind::Context(agent::turn::trace::ContextAside::Shed(_))
        )),
        "the record keeps the shed aside"
    );
    capture(
        &mut cx,
        handle,
        out,
        &crate::golden::named("app-trace-recorded", dark),
    );
}

/// The same session in the conversation: the saved turn as its message and
/// answer, the recorded one open on its step rows, its answer and its
/// footer, as a turn this launch ran is.
pub(crate) fn recorded_chat_board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let (handle, session_view) = recorded_session(&mut cx, 1440., 1000.);
    let turns = cx.update(|cx| {
        session_view
            .read(cx)
            .conversation
            .turns()
            .iter()
            .map(|turn| (turn.saved, turn.steps))
            .collect::<Vec<_>>()
    });
    assert_eq!(turns, [(true, 0), (false, 2)]);
    // The saved turn kept no steps, so it has no work row; the recorded one
    // ran two steps, which is under the three rows that fold: it is shown
    // open on its step rows, its answer and its footer, finished as it is.
    assert!(
        crate::boards::rows_of(&mut cx, handle, "work", 40).is_empty(),
        "no work row: the saved turn ran no step, the recorded one's work is two rows"
    );
    capture(
        &mut cx,
        handle,
        out,
        &crate::golden::named("app-chat-recorded", dark),
    );
    // Once a turn after it begins, its work is still two rows, under the
    // three that fold: it is left as it is, its steps still rows.
    cx.update(|cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.begin_turn("and the tests?", cx);
        });
    });
    render(&mut cx, handle);
    assert!(
        crate::boards::rows_of(&mut cx, handle, "work", 40).is_empty(),
        "two rows of work are left as they are"
    );
    assert_eq!(
        crate::boards::rows_of(&mut cx, handle, "step", 40).len(),
        2,
        "the recorded turn's two steps"
    );
}
