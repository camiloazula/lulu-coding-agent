//! One selection whichever way in, and the nudge's board.

use super::{
    answered, call, call_key, called, capture, card, chosen, click, done, fan_sized, json,
    label_of, node_of, one_selection, pane_step, place, play, press_ground, press_key, prompt_node,
    read, read_end, render, request, request_node, running_turn, sessions_of, short_turn, text,
    thought, trace_of, wait, AgentEvent, Beat, Entity, HeadlessAppContext, NodeKind, Path, Root,
    SessionView, StepKey, ToolLabel, WindowHandle,
};

/// The ways in `one_walk_one_selection` does not take, each leaving the
/// pane's stop and the plane's choice the same:
/// - a row of a page's calls opens its call;
/// - with the pane beside on Changes, the plane's arrows choose and leave the
///   tab, the stop being what Steps shows when the reader goes back;
/// - a call chosen that folds under the pane: the fold chosen, the pane on
///   the call;
/// - `⇧⌘O` after `esc` closed the pane and cleared the choice chooses again;
/// - at Far `↑↓` show each turn's end, and a running turn's page, whose
///   previous and next go to the stops around it;
/// - a step the trace has no node for (a thought before any request):
///   previous and next go to the pages around it, your message and the
///   request;
/// - `/expand` opens your own `!cmd` when it is the last step.
pub(crate) fn every_way_in_keeps_one_selection(mut cx: HeadlessAppContext) {
    cx.update(lulu_app::keymap::bind);
    let _rows = a_pages_row_then_changes(&mut cx);
    let _fold = a_call_under_its_fold(&mut cx);
    let _far = the_arrows_at_far(&mut cx);
    let (handle, session_view) = a_thought_before_any_request(&mut cx);
    your_own_run_expands(&mut cx, handle, &session_view);
}

/// A page's row, Changes beside the plane, and choosing again after `esc`.
fn a_pages_row_then_changes(
    cx: &mut HeadlessAppContext,
) -> (WindowHandle<Root>, Entity<SessionView>) {
    // A page's row, then Changes beside the plane.
    let (handle, session_view) = fan_sized(cx, 1440., 1080.);
    let (you, first, node_b) = (
        node_of(cx, &session_view, |node| matches!(node.kind, NodeKind::You)),
        node_of(cx, &session_view, request_node(1)),
        node_of(cx, &session_view, call("b")),
    );
    click(cx, handle, card(first));
    click(cx, handle, ("pane-call", 1usize));
    assert_eq!(
        one_selection(cx, &session_view).node,
        node_b,
        "the row's call"
    );
    click(cx, handle, card(you));
    click(cx, handle, "tab-changes");
    // A press on a control gives the plane the keys and chooses nothing.
    click(cx, handle, "trace-zoom-step");
    press_key(cx, handle, "down");
    cx.update(|cx| {
        assert_eq!(
            session_view.read(cx).pane_tab(),
            lulu_app::views::Tab::Changes
        );
    });
    // Down from your message is what the first request was sent.
    let sent = node_of(cx, &session_view, prompt_node);
    assert_eq!(one_selection(cx, &session_view).node, sent);
    click(cx, handle, "tab-steps");
    assert_eq!(
        pane_step(cx, &session_view),
        Some(StepKey::Node { turn: 0, id: sent }),
        "Steps shows the stop chosen"
    );
    // Reopening after the choice was cleared (the middle call: the run is
    // under the pane beside the plane).
    click(cx, handle, card(node_b));
    press_key(cx, handle, "escape");
    press_key(cx, handle, "escape");
    assert_eq!(chosen(cx, &session_view), None, "the choice cleared");
    press_key(cx, handle, "cmd-shift-o");
    cx.update(|cx| assert!(session_view.read(cx).pane_open()));
    assert_eq!(
        one_selection(cx, &session_view).node,
        node_b,
        "chosen again"
    );
    (handle, session_view)
}

/// A call chosen, then folded by the sixth call of its reply.
fn a_call_under_its_fold(cx: &mut HeadlessAppContext) -> (WindowHandle<Root>, Entity<SessionView>) {
    // A call chosen, and the sixth call of its reply folds it.
    let mut beats = vec![
        Beat::Events(vec![request(1)]),
        wait(300),
        Beat::Events(vec![called(1, 9_000, 80, 6_000, 300)]),
    ];
    for id in ["a", "b", "c", "d", "e"] {
        beats.push(Beat::Events(vec![read(id, &format!("src/{id}.rs"))]));
    }
    let (handle, session_view) = trace_of(cx, 1440., "read them all", beats);
    let node_a = node_of(cx, &session_view, call("a"));
    click(cx, handle, card(node_a));
    assert_eq!(one_selection(cx, &session_view).node, node_a);
    play(
        cx,
        handle,
        &session_view,
        vec![Beat::Events(vec![read("f", "src/f.rs")])],
    );
    render(cx, handle);
    let fold = node_of(cx, &session_view, |node| {
        matches!(node.kind, NodeKind::Fold { .. })
    });
    assert_eq!(pane_step(cx, &session_view), Some(call_key(0, "a")));
    let stop = one_selection(cx, &session_view);
    assert_eq!(
        (stop.node, stop.drawn_as),
        (node_a, fold),
        "the fold chosen"
    );
    (handle, session_view)
}

/// At Far, the arrows over each turn's end and a running turn's page.
fn the_arrows_at_far(cx: &mut HeadlessAppContext) -> (WindowHandle<Root>, Entity<SessionView>) {
    // Far: the arrows show each turn's end, then the running turn's page
    // (no call id said twice: a call is known by its id alone).
    let (handle, session_view) = sessions_of(
        cx,
        vec![
            ("explain the turn reducer", short_turn()),
            ("explain it again", short_turn()),
            ("run the shell card tests", running_turn()),
        ],
    );
    press_ground(cx, handle);
    press_key(cx, handle, "-");
    press_key(cx, handle, "-");
    click(cx, handle, ("trace-frame", 1usize));
    assert_eq!(pane_step(cx, &session_view), Some(StepKey::Turn(1)));
    one_selection(cx, &session_view);
    press_key(cx, handle, "down");
    assert_eq!(
        pane_step(cx, &session_view),
        Some(StepKey::Turn(2)),
        "the next end"
    );
    one_selection(cx, &session_view);
    press_key(cx, handle, "down");
    assert_eq!(
        pane_step(cx, &session_view),
        Some(StepKey::Turn(3)),
        "the running turn"
    );
    cx.update(|cx| {
        let state = session_view.read(cx).trace_state();
        assert_eq!((state.marked_turn(), state.chosen()), (Some(3), None));
    });
    assert_eq!(place(cx, handle), "turn 4");
    let walk = cx.update(|cx| session_view.read(cx).conversation.trace().walk());
    click(cx, handle, "pane-previous");
    assert_eq!(
        one_selection(cx, &session_view),
        walk[walk.len() - 1],
        "the last stop of the running turn"
    );
    (handle, session_view)
}

/// A step with no node: a thought before the turn's first request.
fn a_thought_before_any_request(
    cx: &mut HeadlessAppContext,
) -> (WindowHandle<Root>, Entity<SessionView>) {
    // A thought before any request: a step with no node.
    let early = vec![
        Beat::Events(vec![thought("Before any request.")]),
        wait(400),
        Beat::Events(vec![request(1)]),
        wait(300),
        Beat::Events(vec![called(1, 9_000, 80, 6_000, 300)]),
        Beat::Events(vec![read("a", "src/a.rs")]),
        Beat::Events(vec![read_end("a", 12)]),
        Beat::Events(vec![request(2)]),
        Beat::Events(vec![text("Done.")]),
        Beat::Events(vec![answered(2, 9_000, 10, 6_000, 300)]),
        Beat::Events(done(18_000, 90)),
    ];
    let (handle, session_view) = sessions_of(
        cx,
        vec![("explain the turn reducer", short_turn()), ("go on", early)],
    );
    let at = cx.update(|cx| {
        session_view.read(cx).conversation.turns()[2]
            .blocks
            .iter()
            .position(|block| matches!(block, agent::turn::Block::Thinking { .. }))
            .expect("the thought")
    });
    let thought_key = StepKey::Block(2, at);
    let open = |cx: &mut HeadlessAppContext| {
        cx.update_window(handle.into(), |_, window, cx| {
            session_view.update(cx, |session_view, cx| {
                session_view.open_step(thought_key.clone(), window, cx);
            });
        })
        .unwrap();
        render(cx, handle);
    };
    open(cx);
    assert_eq!(pane_step(cx, &session_view), Some(thought_key.clone()));
    assert_eq!(
        chosen(cx, &session_view),
        None,
        "nothing on the plane is it"
    );
    assert_eq!(place(cx, handle), "turn 3");
    let walk = cx.update(|cx| session_view.read(cx).conversation.trace().walk());
    let you = walk
        .iter()
        .position(|stop| stop.turn == 2 && stop.opens == agent::turn::trace::Opens::Page)
        .expect("the third turn's message");
    click(cx, handle, "pane-previous");
    assert_eq!(
        one_selection(cx, &session_view),
        walk[you],
        "your message before it"
    );
    click(cx, handle, "pane-next");
    assert_eq!(
        one_selection(cx, &session_view),
        walk[you + 1],
        "then the request, the next stop"
    );
    open(cx);
    click(cx, handle, "pane-next");
    assert_eq!(
        one_selection(cx, &session_view),
        walk[you + 1],
        "the request after it"
    );
    click(cx, handle, "pane-previous");
    assert_eq!(one_selection(cx, &session_view), walk[you]);
    (handle, session_view)
}

/// `/expand` opens your own `!cmd` when it is the last step.
fn your_own_run_expands(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    session_view: &Entity<SessionView>,
) {
    // Your own `!cmd`, the last step: `/expand` opens it.
    cx.update(|cx| {
        session_view.update(cx, |session_view, cx| {
            session_view
                .conversation
                .push_blocks([agent::turn::Block::ToolCall {
                    call_id: "shell-1".to_string(),
                    name: agent::turn::LOCAL_RUN.to_string(),
                    label: ToolLabel {
                        verb: "Run".to_string(),
                        target: agent::model::LabelTarget::Text("ls".to_string()),
                    },
                    args: json!({ "command": "ls" }),
                    status: agent::turn::ToolStatus::Done,
                    result: Some(json!({"code": "ok", "summary": "a b"}).to_string()),
                    progress: agent::turn::Progress::default(),
                    elapsed_ms: Some(5),
                }]);
            session_view.apply_events(Vec::new(), cx);
        });
    });
    press_key(cx, handle, "escape");
    cx.update_window(handle.into(), |_, window, cx| {
        session_view.update(cx, |session_view, cx| session_view.expand(window, cx));
    })
    .unwrap();
    render(cx, handle);
    assert_eq!(
        pane_step(cx, session_view),
        Some(call_key(2, "shell-1")),
        "the last step, your own run"
    );
}

// ── What the trace draws beside the chain ─────────────────────────────

/// A turn whose reply announced a read and made no call: lulu asks again,
/// and the model reads and answers.
fn nudged_turn() -> Vec<Beat> {
    vec![
        Beat::Events(vec![request(1)]),
        wait(600),
        Beat::Events(vec![text("Let me read the main HTML files:")]),
        wait(300),
        Beat::Events(vec![answered(1, 22_000, 31, 17_000, 410)]),
        Beat::Events(vec![AgentEvent::Nudged {
            kind: agent::NudgeKind::Announced,
            text: Some(
                "Your last reply made no tool call, so nothing ran. Make the tool call now."
                    .to_string(),
            ),
            calls: Vec::new(),
        }]),
        Beat::Events(vec![request(2)]),
        wait(1_900),
        Beat::Events(vec![called(2, 22_400, 120, 17_600, 380)]),
        Beat::Events(vec![read("a", "index-light.html")]),
        wait(14),
        Beat::Events(vec![read_end("a", 240)]),
        Beat::Events(vec![request(3)]),
        wait(800),
        Beat::Events(vec![text(
            "This project is a résumé site: three static pages, no build step.",
        )]),
        wait(400),
        Beat::Events(vec![answered(3, 23_100, 96, 22_000, 300)]),
        Beat::Events(done(67_500, 247)),
    ]
}

/// The Nudge node chosen: `Lulu asked again` on the spine between the
/// request that announced a read and the one that made it, `reply` in
/// `accent`; its page says why, and what lulu sent.
pub(crate) fn nudge_board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let (handle, session_view) = trace_of(&mut cx, 1440., "explain this project", nudged_turn());
    let nudge = node_of(&mut cx, &session_view, |node| {
        matches!(node.kind, NodeKind::Nudge(_))
    });
    assert_eq!(
        label_of(&mut cx, handle, card(nudge)),
        "Lulu asked again: Announced an action, made no call"
    );
    click(&mut cx, handle, card(nudge));
    assert_eq!(one_selection(&mut cx, &session_view).node, nudge);
    let sent = cx.update(|cx| {
        session_view
            .read(cx)
            .pane_lines()
            .iter()
            .map(|row| row.text.clone())
            .collect::<Vec<_>>()
            .join("\n")
    });
    assert!(
        sent.contains("Make the tool call now."),
        "what lulu sent, on its page: {sent}"
    );
    capture(
        &mut cx,
        handle,
        out,
        &crate::golden::named("app-trace-nudge", dark),
    );
}
