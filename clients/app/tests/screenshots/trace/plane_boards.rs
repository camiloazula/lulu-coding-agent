//! The Trace view's boards: a turn done, a fan, crowded, running, the switch, mid, far, follow.

use super::*;

/// How tall the Far board is: the running line is as tall as its critter (46
/// px, where the ring's was 22), and the plane, which follows the running
/// turn, needs the room to keep the saved turn in view.
const FAR_HEIGHT: f32 = 940.;

/// Done: a saved turn under the quiet row that says what it keeps, then a
/// short turn this launch ran, the plane opened on it.
pub(crate) fn done_board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    // A board as tall as the session: the saved turn's quiet row, its
    // frame and the turn after it (whose first request has its Prompt node)
    // all show.
    let mut session_view = None;
    let handle = open_sized(&mut cx, 1440., 1180., repo(), &mut session_view);
    let session_view = session_view.unwrap();
    let saved = [
        agent::model::Message::user("what does the bridge do?"),
        agent::model::Message::assistant_text(
            "It runs the agent on a runtime of its own and hands calls over as futures.",
        ),
    ];
    cx.update(|cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.resume_saved(
                "s-0".to_string(),
                &saved,
                &agent::turn::trace::Recorded::default(),
                cx,
            );
        });
    });
    cx.update(|cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.begin_turn("explain the turn reducer", cx);
        });
    });
    play(&mut cx, handle, &session_view, short_turn());
    cx.update(|cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.set_view(CentreColumn::Trace, cx);
        });
    });
    render(&mut cx, handle);

    assert!(has(&mut cx, handle, "trace-plane"));
    assert!(
        !has(&mut cx, handle, "transcript"),
        "the plane takes its place"
    );
    assert!(
        has(&mut cx, handle, "composer"),
        "the composer stays under it"
    );
    assert!(
        has(&mut cx, handle, "trace-saved"),
        "the saved turn says so"
    );
    // In view, not only drawn: the quiet row and the first frame's title
    // below the controls, the last frame's foot above the composer.
    let (composer, controls) = (
        bounds_of(&mut cx, handle, "composer"),
        bounds_of(&mut cx, handle, "trace-zoom"),
    );
    let saved_row = bounds_of(&mut cx, handle, "trace-saved");
    assert!(
        saved_row.top() >= controls.bottom(),
        "{saved_row:?} {controls:?}"
    );
    let first = bounds_of(&mut cx, handle, ("trace-frame", 0usize));
    assert!(
        first.top() >= saved_row.bottom(),
        "the first frame's title shows"
    );
    let last = bounds_of(&mut cx, handle, ("trace-frame", 1usize));
    assert!(last.bottom() <= composer.top(), "{last:?} {composer:?}");
    assert_eq!(selected(&mut cx, handle, "view-trace"), Some(true));
    assert_eq!(selected(&mut cx, handle, "view-chat"), Some(false));
    assert_eq!(label_of(&mut cx, handle, ("trace-frame", 0usize)), "Turn 1");
    assert_eq!(
        label_of(&mut cx, handle, ("trace-frame", 1usize)),
        "Turn 2 · 2.7s · 9.8k → 142"
    );
    let model = node_of(&mut cx, &session_view, |node| {
        matches!(node.kind, NodeKind::Request(_))
    });
    assert_eq!(
        label_of(&mut cx, handle, card(model)),
        "Model: The turn reducer folds the agent's events into the blocks every frontend draws."
    );
    assert_eq!(
        value_of(&mut cx, handle, card(model)),
        "2.7s · thought 1.2s",
        "its thought marked on its card"
    );
    capture(
        &mut cx,
        handle,
        out,
        &crate::golden::named("app-trace-done", dark),
    );
}

/// Fan: three calls side by side under their request, the wait on the edge
/// into the run it held, and the run chosen with a click, which opens its
/// step in the pane beside the plane.
pub(crate) fn fan_board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let (handle, session_view) = fan_session(&mut cx, 1100.);
    let (node_a, node_b, node_c) = (
        node_of(&mut cx, &session_view, call("a")),
        node_of(&mut cx, &session_view, call("b")),
        node_of(&mut cx, &session_view, call("c")),
    );
    let (left, middle, right) = (
        bounds_of(&mut cx, handle, card(node_a)),
        bounds_of(&mut cx, handle, card(node_b)),
        bounds_of(&mut cx, handle, card(node_c)),
    );
    assert_eq!(left.top(), middle.top(), "one row");
    assert_eq!(middle.top(), right.top());
    assert!(
        left.right() < middle.left() && middle.right() < right.left(),
        "side by side"
    );
    let plane = bounds_of(&mut cx, handle, "trace-plane");
    let spine = plane.center().x.as_f32();
    assert!(
        (middle.center().x.as_f32() - spine).abs() < 1.,
        "the middle call on the spine"
    );
    let wait_id = node_of(&mut cx, &session_view, |node| {
        matches!(node.kind, NodeKind::Waiting { .. })
    });
    let wait_key = ("trace-wait", usize::try_from(wait_id.0).unwrap());
    assert_eq!(
        value_of(&mut cx, handle, wait_key),
        "3.1s",
        "how long it waited"
    );
    let chip = bounds_of(&mut cx, handle, wait_key);
    assert!(
        chip.center().y < right.top() && chip.center().x.as_f32() > spine,
        "on the edge into the run, between the rows"
    );
    assert_eq!(
        label_of(&mut cx, handle, card(node_b)),
        "Search: \"leave out\""
    );
    let first = node_of(
        &mut cx,
        &session_view,
        |node| matches!(&node.kind, NodeKind::Request(facts) if facts.n == 1),
    );
    assert_eq!(
        label_of(&mut cx, handle, card(first)),
        "Model: Called 3 tools",
        "a request that wrote nothing says what it did"
    );
    cx.update_window(handle.into(), |_, window, cx| {
        window.click(card(node_c), cx);
    })
    .unwrap();
    render(&mut cx, handle);
    cx.update(|cx| {
        let session_view = session_view.read(cx);
        assert_eq!(session_view.trace_state().chosen(), Some(node_c));
        assert!(
            session_view.pane_open(),
            "the click opens the pane beside the plane"
        );
    });
    assert_eq!(selected(&mut cx, handle, card(node_c)), Some(true));
    capture(
        &mut cx,
        handle,
        out,
        &crate::golden::named("app-trace-fan", dark),
    );
}

/// Crowded: the fold, the long titles cut with `…`, the hook aside its row
/// and the failed run with its cross and its `err` edge.
pub(crate) fn crowded_board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let (handle, session_view) = trace_of(
        &mut cx,
        1440.,
        "tidy the shell card's words everywhere they are said",
        crowded_turn(),
    );
    let fold = node_of(&mut cx, &session_view, |node| {
        matches!(node.kind, NodeKind::Fold { .. })
    });
    assert_eq!(label_of(&mut cx, handle, card(fold)), "Read: 6 files");
    for at in 0..6 {
        let read = node_of(
            &mut cx,
            &session_view,
            |node| matches!(&node.kind, NodeKind::Tool(facts) if facts.call.id == format!("r{at}")),
        );
        assert!(
            !has(&mut cx, handle, card(read)),
            "a folded read is in its fold"
        );
    }
    let failed = node_of(&mut cx, &session_view, call("e3"));
    assert_eq!(value_of(&mut cx, handle, card(failed)), "failed");
    let hook = node_of(&mut cx, &session_view, |node| {
        matches!(node.kind, NodeKind::Hook)
    });
    assert!(has(
        &mut cx,
        handle,
        ("trace-aside", usize::try_from(hook.0).unwrap())
    ));
    // The long title is cut inside its card.
    let first = node_of(
        &mut cx,
        &session_view,
        |node| matches!(&node.kind, NodeKind::Request(facts) if facts.n == 1),
    );
    let model = bounds_of(&mut cx, handle, card(first));
    assert!((model.size.width.as_f32() - 222.).abs() < 0.5, "{model:?}");
    capture(
        &mut cx,
        handle,
        out,
        &crate::golden::named("app-trace-crowded", dark),
    );
}

/// Running: the plane following the turn, the running run with the ring at
/// its right end and the `accent` edge into it, and under the plane the live
/// line with Stop, as under the transcript.
pub(crate) fn running_board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let (handle, session_view) =
        trace_of(&mut cx, 1440., "run the shell card tests", running_turn());
    assert!(has(&mut cx, handle, "liveline"), "the live line stays");
    assert!(!has(&mut cx, handle, "stop"), "with no Stop of its own");
    let (done, running) = (
        node_of(&mut cx, &session_view, call("a")),
        node_of(&mut cx, &session_view, call("b")),
    );
    assert_eq!(value_of(&mut cx, handle, card(running)), "running");
    assert_eq!(value_of(&mut cx, handle, card(done)), "20ms");
    assert_eq!(
        label_of(&mut cx, handle, ("trace-frame", 0usize)),
        "Turn 1 · running · 8.2k → 120"
    );
    let model = node_of(&mut cx, &session_view, |node| {
        matches!(node.kind, NodeKind::Request(_))
    });
    assert_eq!(
        label_of(&mut cx, handle, card(model)),
        "Model: The tests first, and the card while they run."
    );
    cx.update(|cx| {
        let state = session_view.read(cx).trace_state();
        assert!(state.is_following());
        assert_eq!(state.chosen(), None);
        let plane = state.plane().unwrap();
        let live: Vec<_> = plane.edges.iter().filter(|edge| edge.live).collect();
        assert_eq!(live.len(), 1, "one live edge");
        assert_eq!(live[0].to, running, "into the run");
    });
    // The whole turn is in view, its frame under the plane's top.
    let (frame, plane) = (
        bounds_of(&mut cx, handle, ("trace-frame", 0usize)),
        bounds_of(&mut cx, handle, "trace-plane"),
    );
    assert!(frame.top() > plane.top() && frame.bottom() < plane.bottom());
    capture(
        &mut cx,
        handle,
        out,
        &crate::golden::named("app-trace-running", dark),
    );
}

/// The switch: the Done board's window on the chat, the pointer on Trace
/// with its tooltip, its name alone.
pub(crate) fn switch_board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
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
    render(&mut cx, handle);
    assert_eq!(selected(&mut cx, handle, "view-chat"), Some(true));
    assert_eq!(label_of(&mut cx, handle, "view-chat"), "Chat");
    assert_eq!(label_of(&mut cx, handle, "view-trace"), "Trace");
    cx.update_window(handle.into(), |_, window, cx| {
        window.hover("view-trace", cx);
    })
    .unwrap();
    for _ in 0..4 {
        cx.advance_clock(Duration::from_millis(250));
        cx.settle();
        render(&mut cx, handle);
    }
    capture(
        &mut cx,
        handle,
        out,
        &crate::golden::named("app-trace-switch", dark),
    );
}

/// The value the zoom control says: the step's name.
fn step_of(cx: &mut HeadlessAppContext, handle: WindowHandle<Root>) -> String {
    value_of(cx, handle, "trace-zoom-step")
}

/// Mid: the zoom control's `−` takes the plane a step out, and Fit puts the
/// turn in the middle; every node a chip of its tile and its word, the fan
/// side by side, the wait a glyph on its edge, the fold one chip, the failed
/// run's `err` edge.
pub(crate) fn mid_board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let (handle, session_view) = shapes_session(&mut cx, 1440.);
    assert_eq!(step_of(&mut cx, handle), "Near");
    click(&mut cx, handle, "trace-zoom-out");
    assert_eq!(step_of(&mut cx, handle), "Mid");
    click(&mut cx, handle, "trace-fit");
    assert_eq!(
        step_of(&mut cx, handle),
        "Mid",
        "the turn does not fit at Near"
    );
    // The pointer off the control, on the ground.
    press_ground(&mut cx, handle);
    let run = node_of(&mut cx, &session_view, call("c"));
    let chip = bounds_of(&mut cx, handle, card(run));
    assert!((chip.size.height.as_f32() - 28.).abs() < 0.5, "{chip:?}");
    assert_eq!(value_of(&mut cx, handle, card(run)), "failed");
    let fold = node_of(&mut cx, &session_view, |node| {
        matches!(node.kind, NodeKind::Fold { .. })
    });
    assert!(has(&mut cx, handle, card(fold)));
    let wait_id = node_of(&mut cx, &session_view, |node| {
        matches!(node.kind, NodeKind::Waiting { .. })
    });
    let wait_key = ("trace-wait", usize::try_from(wait_id.0).unwrap());
    let glyph = bounds_of(&mut cx, handle, wait_key);
    assert!(
        glyph.size.width.as_f32() <= 24.,
        "the glyph alone: {glyph:?}"
    );
    // The whole turn is in view.
    let (frame, plane) = (
        bounds_of(&mut cx, handle, ("trace-frame", 0usize)),
        bounds_of(&mut cx, handle, "trace-plane"),
    );
    assert!(frame.top() > plane.top() && frame.bottom() < plane.bottom());
    capture(
        &mut cx,
        handle,
        out,
        &crate::golden::named("app-trace-mid", dark),
    );
}

/// Far: the keys `-` twice take the plane to Far, where the session is a
/// column of blocks: the saved turn's mark and one bar under the quiet row,
/// a turn's model bars in two tones, a failed run's bar in `err`, the
/// running turn's run in `accent`; a click on a block chooses its turn.
pub(crate) fn far_board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let (handle, session_view) = sessions_sized(
        &mut cx,
        FAR_HEIGHT,
        vec![
            ("explain the turn reducer", short_turn()),
            ("run the shell card tests", calls_turn()),
            ("and again, with the fixture", running_turn()),
        ],
    );
    press_ground(&mut cx, handle);
    press_key(&mut cx, handle, "-");
    press_key(&mut cx, handle, "-");
    assert_eq!(step_of(&mut cx, handle), "Far");
    assert!(has(&mut cx, handle, "trace-saved"), "the quiet row stays");
    click(&mut cx, handle, ("trace-frame", 2usize));
    // The click opened the turn's facts in the pane; `esc` closes it and
    // the turn stays chosen.
    cx.update(|cx| {
        assert_eq!(session_view.read(cx).pane_step(), Some(StepKey::Turn(2)));
    });
    press_key(&mut cx, handle, "escape");
    cx.update(|cx| assert!(!session_view.read(cx).pane_open()));
    assert_eq!(
        selected(&mut cx, handle, ("trace-frame", 2usize)),
        Some(true)
    );
    cx.update(|cx| assert_eq!(session_view.read(cx).trace_state().marked_turn(), Some(2)));
    let plane = cx.update(|cx| session_view.read(cx).trace_state().plane().unwrap());
    assert!(plane.nodes.is_empty(), "no node at Far");
    let (first, last, view) = (
        bounds_of(&mut cx, handle, ("trace-frame", 0usize)),
        bounds_of(&mut cx, handle, ("trace-frame", 3usize)),
        bounds_of(&mut cx, handle, "trace-plane"),
    );
    assert!(
        first.top() > view.top() && last.bottom() < view.bottom(),
        "the session"
    );
    capture(
        &mut cx,
        handle,
        out,
        &crate::golden::named("app-trace-far", dark),
    );
}

/// Follow: a turn runs and the reader has moved the plane up, away from its
/// newest: the `Follow` chip at the plane's foot.
pub(crate) fn follow_board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let (handle, session_view) = sessions_of(
        &mut cx,
        vec![
            ("explain the turn reducer", short_turn()),
            ("run the shell card tests", calls_turn()),
            ("run them again", running_turn()),
        ],
    );
    assert!(!has(&mut cx, handle, "trace-follow"), "it follows");
    cx.update(|cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.pan_trace(0., 1_400., cx);
        });
    });
    render(&mut cx, handle);
    assert!(has(&mut cx, handle, "trace-follow"));
    capture(
        &mut cx,
        handle,
        out,
        &crate::golden::named("app-trace-follow", dark),
    );
}

/// The Trace view's boards, in `dark` or light.
pub(crate) fn boards(context: fn() -> HeadlessAppContext, out: &Path, dark: bool) {
    done_board(context(), out, dark);
    fan_board(context(), out, dark);
    crowded_board(context(), out, dark);
    running_board(context(), out, dark);
    switch_board(context(), out, dark);
    mid_board(context(), out, dark);
    far_board(context(), out, dark);
    follow_board(context(), out, dark);
    mid_board_large(context(), out, dark);
    call_board(context(), out, dark);
    request_board(context(), out, dark);
    end_board(context(), out, dark);
    caption_boards(context(), out, dark);
    caption_mid_board(context(), out, dark);
    walk_board(context(), out, dark);
    thought_board(context(), out, dark);
    facts_narrow_board(context(), out, dark);
    prompt_board(context(), out, dark);
    prompt_diff_board(context(), out, dark);
    prompt_tools_board(context(), out, dark);
    nudge_board(context(), out, dark);
    settings_board(context(), out, dark);
    tools_added_board(context(), out, dark);
    shed_board(context(), out, dark);
    recorded_trace_board(context(), out, dark);
    recorded_chat_board(context(), out, dark);
}

/// Mid at the largest text size (`app-trace-mid-large`): the Mid board's
/// turn with the size in force before the window opens, every chip's word
/// whole.
pub(crate) fn mid_board_large(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    cx.update(|cx| {
        let look = lulu_app::theme::look(cx)
            .clone()
            .with_size(lulu_app::theme::TextSize::MAX);
        lulu_app::theme::apply(look, None, cx);
    });
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let (handle, session_view) = shapes_session(&mut cx, 1440.);
    click(&mut cx, handle, "trace-zoom-out");
    click(&mut cx, handle, "trace-fit");
    press_ground(&mut cx, handle);
    assert_eq!(step_of(&mut cx, handle), "Mid");
    let run = node_of(&mut cx, &session_view, call("c"));
    let chip = bounds_of(&mut cx, handle, card(run));
    assert!((chip.size.height.as_f32() - 34.).abs() < 0.5, "{chip:?}");
    capture(
        &mut cx,
        handle,
        out,
        &crate::golden::named("app-trace-mid-large", dark),
    );
}
