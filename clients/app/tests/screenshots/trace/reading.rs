//! Reading a node: the pane, the call, request and end boards, the captions, one walk.

use super::*;

fn caption_on(
    cx: &mut HeadlessAppContext,
    session_view: &Entity<SessionView>,
) -> Option<CaptionTarget> {
    cx.update(|cx| session_view.read(cx).trace_state().caption())
}

fn end_node(node: &TraceNode) -> bool {
    matches!(node.kind, NodeKind::End(_))
}

/// Reading a node: a click on each kind opens what it opens (a call its
/// step with its facts, a request its page and its calls, the end the
/// turn's facts), the plane keeping the keyboard; `←→` from a page go to
/// the steps around it; the arrows walk the turn with the caption on the
/// node; `enter` opens it; `esc` closes the pane, clears the choice, then
/// goes back to the chat; the search finds nodes and goes from hit to hit,
/// its field taking every key; the caption shows after a rest and goes.
#[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
pub(crate) fn reading_a_node(mut cx: HeadlessAppContext) {
    cx.update(lulu_app::keymap::bind);
    // As tall as the turn, so every card it presses is in view.
    let (handle, session_view) = fan_sized(&mut cx, 1440., 1080.);
    let zoom = |cx: &mut HeadlessAppContext, session_view: &Entity<SessionView>| {
        cx.update(|cx| session_view.read(cx).trace_state().zoom())
    };

    // A call: its step, with its facts over it; the plane keeps the keys.
    let run = node_of(&mut cx, &session_view, call("c"));
    click(&mut cx, handle, card(run));
    assert_eq!(pane_step(&mut cx, &session_view), Some(call_key(0, "c")));
    let facts = value_of(&mut cx, handle, "pane-facts");
    assert!(facts.contains("Waited on you: 3.1s, allowed"), "{facts}");
    assert!(facts.contains("Request: Request 1"), "{facts}");
    assert!(
        facts.contains("Started: 12:00:"),
        "the held clock's day: {facts}"
    );
    press_key(&mut cx, handle, "left");
    assert_eq!(
        chosen(&mut cx, &session_view),
        Some(node_of(&mut cx, &session_view, call("b"))),
        "the plane kept the keyboard"
    );

    // A request that wrote nothing: its page lists its calls, a row each,
    // and a row opens its call.
    let first = node_of(&mut cx, &session_view, request_node(1));
    click(&mut cx, handle, card(first));
    assert_eq!(
        pane_step(&mut cx, &session_view),
        Some(StepKey::Node { turn: 0, id: first })
    );
    assert!(has(&mut cx, handle, "pane-page"));
    let facts = value_of(&mut cx, handle, "pane-facts");
    assert!(facts.contains("Model: nemotron-3.5-lightning"), "{facts}");
    assert!(facts.contains("Cache read: 72%"), "{facts}");
    assert!(facts.contains("First token: 420ms"), "{facts}");
    assert!(!has(&mut cx, handle, "pane-find"), "no text: no search");
    // Its thought is its Thinking tab, searched as a text is; back on Reply
    // for the requests after it.
    click(&mut cx, handle, ("pane-view", 1usize));
    assert_eq!(value_of(&mut cx, handle, "pane-views"), "Thinking");
    assert!(has(&mut cx, handle, "pane-find"), "a thought: its search");
    click(&mut cx, handle, ("pane-view", 0usize));
    assert_eq!(value_of(&mut cx, handle, "pane-views"), "Reply");
    // `→` goes to its first call: the thought is no stop of its own.
    click(&mut cx, handle, "pane-next");
    assert_eq!(pane_step(&mut cx, &session_view), Some(call_key(0, "a")));
    click(&mut cx, handle, "pane-previous");
    assert_eq!(one_selection(&mut cx, &session_view).node, first);
    assert_eq!(
        label_of(&mut cx, handle, ("pane-call", 2usize)),
        "Run: rg -n 'leave out' docs"
    );
    click(&mut cx, handle, ("pane-call", 2usize));
    assert_eq!(pane_step(&mut cx, &session_view), Some(call_key(0, "c")));

    // A request that answered: its reply, searched as a step is; `←` goes
    // to the step before it, the run.
    let second = node_of(&mut cx, &session_view, request_node(2));
    click(&mut cx, handle, card(second));
    assert!(has(&mut cx, handle, "pane-find"), "a text: its search");
    assert!(has(&mut cx, handle, ("pane-row", 0usize)));
    click(&mut cx, handle, "pane-previous");
    assert_eq!(pane_step(&mut cx, &session_view), Some(call_key(0, "c")));

    // The end: the turn's facts and where its time went.
    let end = node_of(&mut cx, &session_view, end_node);
    click(&mut cx, handle, card(end));
    assert_eq!(pane_step(&mut cx, &session_view), Some(StepKey::Turn(0)));
    let facts = value_of(&mut cx, handle, "pane-facts");
    assert!(
        facts.contains("Requests: 2") && facts.contains("Calls: 3"),
        "{facts}"
    );
    assert!(has(&mut cx, handle, "pane-shares"));

    // The keys: from your message down the spine, into the fan's middle,
    // along it, on down; the caption is on the node the keys are on.
    let you = node_of(&mut cx, &session_view, |node| {
        matches!(node.kind, NodeKind::You)
    });
    click(&mut cx, handle, card(you));
    let (node_a, node_b) = (
        node_of(&mut cx, &session_view, call("a")),
        node_of(&mut cx, &session_view, call("b")),
    );
    let sent = node_of(&mut cx, &session_view, prompt_node);
    for (key, to) in [
        ("down", sent),
        ("down", first),
        ("down", node_b),
        ("right", run),
        ("left", node_b),
        ("left", node_a),
        ("down", second),
        ("down", end),
        ("up", second),
    ] {
        press_key(&mut cx, handle, key);
        assert_eq!(chosen(&mut cx, &session_view), Some(to), "{key}");
        assert_eq!(
            caption_on(&mut cx, &session_view),
            Some(CaptionTarget::Node(to)),
            "{key}"
        );
    }
    assert!(has(&mut cx, handle, "trace-caption"));
    press_key(&mut cx, handle, "enter");
    assert_eq!(
        pane_step(&mut cx, &session_view),
        Some(StepKey::Node {
            turn: 0,
            id: second
        })
    );
    assert_eq!(
        caption_on(&mut cx, &session_view),
        None,
        "opening puts it away"
    );

    // esc: the pane, then the choice, then the chat.
    press_key(&mut cx, handle, "escape");
    cx.update(|cx| assert!(!session_view.read(cx).pane_open(), "the pane closed"));
    assert_eq!(
        chosen(&mut cx, &session_view),
        Some(second),
        "the choice stays"
    );
    press_key(&mut cx, handle, "escape");
    assert_eq!(chosen(&mut cx, &session_view), None, "the choice cleared");
    cx.update(|cx| assert_eq!(session_view.read(cx).view(), CentreColumn::Trace));
    press_key(&mut cx, handle, "escape");
    cx.update(|cx| {
        assert_eq!(
            session_view.read(cx).view(),
            CentreColumn::Chat,
            "back to the chat"
        );
    });
    cx.update(|cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.set_view(CentreColumn::Trace, cx);
        });
    });
    render(&mut cx, handle);

    // The search: hits by title and type, one after the other.
    press_ground(&mut cx, handle);
    press_key(&mut cx, handle, "/");
    press_key(&mut cx, handle, "=");
    assert_eq!(
        zoom(&mut cx, &session_view),
        Zoom::Near,
        "the field takes the key"
    );
    cx.update_window(handle.into(), |_, window, cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.search_trace_for("leave out", window, cx);
        });
    })
    .unwrap();
    render(&mut cx, handle);
    // Your message says it, the search says it in its title, the run in
    // its command.
    for (place, hit) in [
        ("1 of 3", you),
        ("2 of 3", node_b),
        ("3 of 3", run),
        ("1 of 3", you),
    ] {
        assert_eq!(value_of(&mut cx, handle, "trace-find-place"), place);
        assert_eq!(chosen(&mut cx, &session_view), Some(hit), "{place}");
        cx.update_window(handle.into(), |_, _, cx| {
            session_view.update(cx, SessionView::next_trace_hit);
        })
        .unwrap();
        render(&mut cx, handle);
    }
    press_key(&mut cx, handle, "escape");
    assert_eq!(value_of(&mut cx, handle, "trace-find"), "", "cleared");
    press_key(&mut cx, handle, "-");
    assert_eq!(
        zoom(&mut cx, &session_view),
        Zoom::Mid,
        "the plane has the keys back"
    );
    press_key(&mut cx, handle, "=");

    // The caption: after a rest on a card, and gone once the pointer
    // leaves or the plane pans.
    press_ground(&mut cx, handle);
    rest_on(&mut cx, handle, card(node_a));
    assert_eq!(
        caption_on(&mut cx, &session_view),
        Some(CaptionTarget::Node(node_a))
    );
    assert_eq!(
        label_of(&mut cx, handle, "trace-caption"),
        "Read: clients/cli/src/tui/shell.rs"
    );
    let caption = bounds_of(&mut cx, handle, "trace-caption");
    let read = bounds_of(&mut cx, handle, card(node_a));
    assert!(
        caption.left() >= read.right()
            || caption.right() <= read.left()
            || caption.top() >= read.bottom(),
        "beside or under its card: {caption:?} {read:?}"
    );
    cx.update(|cx| session_view.update(cx, |session_view, cx| session_view.pan_trace(0., 10., cx)));
    render(&mut cx, handle);
    assert_eq!(
        caption_on(&mut cx, &session_view),
        None,
        "a pan puts it away"
    );
}

/// A call chosen at full width, the pane open beside the plane on its
/// step with its facts over it.
pub(crate) fn call_board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let (handle, session_view) = fan_session(&mut cx, 1440.);
    let run = node_of(&mut cx, &session_view, call("c"));
    click(&mut cx, handle, card(run));
    assert!(has(&mut cx, handle, "pane-facts"));
    capture(
        &mut cx,
        handle,
        out,
        &crate::golden::named("app-trace-call", dark),
    );
}

/// A request chosen: its page, its facts and the calls its reply made.
pub(crate) fn request_board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let (handle, session_view) = fan_sized(&mut cx, 1440., 1080.);
    let first = node_of(&mut cx, &session_view, request_node(1));
    click(&mut cx, handle, card(first));
    assert!(has(&mut cx, handle, ("pane-call", 2usize)));
    first_title_clear(&mut cx, handle);
    capture(
        &mut cx,
        handle,
        out,
        &crate::golden::named("app-trace-request", dark),
    );
}

/// The end chosen: the turn's facts and where its time went.
pub(crate) fn end_board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let (handle, session_view) = fan_session(&mut cx, 1440.);
    let end = node_of(&mut cx, &session_view, end_node);
    click(&mut cx, handle, card(end));
    assert!(has(&mut cx, handle, "pane-shares"));
    capture(
        &mut cx,
        handle,
        out,
        &crate::golden::named("app-trace-end", dark),
    );
}

/// The caption after a rest on a request, and on a call, at Near.
pub(crate) fn caption_boards(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let (handle, session_view) = fan_session(&mut cx, 1440.);
    let first = node_of(&mut cx, &session_view, request_node(1));
    rest_on(&mut cx, handle, card(first));
    assert_eq!(
        caption_on(&mut cx, &session_view),
        Some(CaptionTarget::Node(first))
    );
    let facts = value_of(&mut cx, handle, "trace-caption");
    assert_eq!(
        facts,
        "Took: 1.9s · Tokens: 12k → 96 · Cache read: 72% · Thought: 1.5s"
    );
    capture(
        &mut cx,
        handle,
        out,
        &crate::golden::named("app-trace-caption-request", dark),
    );
    let run = node_of(&mut cx, &session_view, call("c"));
    rest_on(&mut cx, handle, card(run));
    assert_eq!(
        caption_on(&mut cx, &session_view),
        Some(CaptionTarget::Node(run))
    );
    capture(
        &mut cx,
        handle,
        out,
        &crate::golden::named("app-trace-caption-call", dark),
    );
}

/// The caption on a chip at Mid.
pub(crate) fn caption_mid_board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let (handle, session_view) = shapes_session(&mut cx, 1440.);
    click(&mut cx, handle, "trace-zoom-out");
    click(&mut cx, handle, "trace-fit");
    press_ground(&mut cx, handle);
    let fold = node_of(&mut cx, &session_view, |node| {
        matches!(node.kind, NodeKind::Fold { .. })
    });
    rest_on(&mut cx, handle, card(fold));
    assert_eq!(
        caption_on(&mut cx, &session_view),
        Some(CaptionTarget::Node(fold))
    );
    capture(
        &mut cx,
        handle,
        out,
        &crate::golden::named("app-trace-caption-mid", dark),
    );
}

/// Asides, the caption's wait, search at Far, a page whose node is gone and
/// the pane's keys:
/// - a hook aside its row is chosen by a click (its page opens), shows its
///   caption, and the arrows go onto it and off it along its row;
/// - a pointer that leaves a node before the caption's wait is over shows
///   none;
/// - at Far a search hit marks its turn, brings that block into view and
///   shows the turn's caption;
/// - a page whose node is gone says so, with nothing to search or copy;
pub(crate) fn asides_far_search_and_gone(mut cx: HeadlessAppContext) {
    cx.update(lulu_app::keymap::bind);
    let (handle, session_view) = trace_of(
        &mut cx,
        1440.,
        "make the card, the sheet and the docs agree",
        crowded_turn(),
    );
    let hook = node_of(&mut cx, &session_view, |node| {
        matches!(node.kind, NodeKind::Hook)
    });
    let fold = node_of(&mut cx, &session_view, |node| {
        matches!(node.kind, NodeKind::Fold { .. })
    });
    let aside = ("trace-aside", usize::try_from(hook.0).unwrap());
    click(&mut cx, handle, aside);
    assert_eq!(chosen(&mut cx, &session_view), Some(hook));
    assert_eq!(
        pane_step(&mut cx, &session_view),
        Some(StepKey::Node { turn: 0, id: hook })
    );
    assert_eq!(selected(&mut cx, handle, aside), Some(true));
    // Still chosen after the trace is read again.
    cx.update(|cx| session_view.update(cx, |session_view, cx| session_view.pan_trace(0., 1., cx)));
    render(&mut cx, handle);
    assert_eq!(
        chosen(&mut cx, &session_view),
        Some(hook),
        "an aside stays chosen"
    );
    press_key(&mut cx, handle, "left");
    assert_eq!(
        chosen(&mut cx, &session_view),
        Some(fold),
        "off it, along its row"
    );
    press_key(&mut cx, handle, "right");
    assert_eq!(chosen(&mut cx, &session_view), Some(hook), "onto it");
    assert_eq!(
        caption_on(&mut cx, &session_view),
        Some(CaptionTarget::Node(hook))
    );
    assert!(
        has(&mut cx, handle, "trace-caption"),
        "an aside's caption draws"
    );
    press_key(&mut cx, handle, "escape");
    press_key(&mut cx, handle, "escape");
    assert_eq!(chosen(&mut cx, &session_view), None);

    // A pointer that leaves before the wait is over: no caption.
    let first = node_of(&mut cx, &session_view, request_node(1));
    cx.update_window(handle.into(), |_, window, cx| window.hover(card(first), cx))
        .unwrap();
    cx.advance_clock(Duration::from_millis(200));
    cx.settle();
    render(&mut cx, handle);
    cx.update_window(handle.into(), |_, window, cx| {
        window.hover("trace-zoom-step", cx);
    })
    .unwrap();
    cx.advance_clock(Duration::from_millis(400));
    cx.settle();
    render(&mut cx, handle);
    assert_eq!(
        caption_on(&mut cx, &session_view),
        None,
        "left before the wait was over"
    );

    // Search at Far: the hit's turn marked, in view, with the turn's caption.
    press_ground(&mut cx, handle);
    press_key(&mut cx, handle, "-");
    press_key(&mut cx, handle, "-");
    cx.update(|cx| assert_eq!(session_view.read(cx).trace_state().zoom(), Zoom::Far));
    cx.update_window(handle.into(), |_, window, cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.search_trace_for("redact-paths", window, cx);
        });
    })
    .unwrap();
    render(&mut cx, handle);
    assert_eq!(chosen(&mut cx, &session_view), Some(hook));
    cx.update(|cx| assert_eq!(session_view.read(cx).trace_state().marked_turn(), Some(0)));
    assert_eq!(
        caption_on(&mut cx, &session_view),
        Some(CaptionTarget::Turn(0))
    );
    assert!(has(&mut cx, handle, "trace-caption"));
    let (block, plane) = (
        bounds_of(&mut cx, handle, ("trace-frame", 0usize)),
        bounds_of(&mut cx, handle, "trace-plane"),
    );
    assert!(block.top() >= plane.top() && block.bottom() <= plane.bottom());

    // A page whose node is gone: its empty state, nothing to search or copy.
    cx.update_window(handle.into(), |_, window, cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.open_step(call_key(0, "r0"), window, cx);
            session_view.open_step(
                StepKey::Node {
                    turn: 0,
                    id: NodeId(u64::MAX),
                },
                window,
                cx,
            );
        });
    })
    .unwrap();
    render(&mut cx, handle);
    assert!(has(&mut cx, handle, "pane-empty"));
    assert!(!has(&mut cx, handle, "pane-find"), "nothing to search");
    press_key(&mut cx, handle, "y");
    assert!(!has(&mut cx, handle, "pane-notice"), "nothing copied");
}

/// The card of `id` is whole in the plane.
fn in_view(cx: &mut HeadlessAppContext, handle: WindowHandle<Root>, id: NodeId) -> bool {
    let (card, plane) = (
        bounds_of(cx, handle, card(id)),
        bounds_of(cx, handle, "trace-plane"),
    );
    card.top() >= plane.top()
        && card.bottom() <= plane.bottom()
        && card.left() >= plane.left()
        && card.right() <= plane.right()
}

/// One walk, one selection (`app.md` §14, §16): a press on a card, the
/// pane's previous and next, the plane's arrows with the pane open beside
/// and with it closed, `enter`, a search hit and a step opened from the
/// conversation all leave the pane's stop and the plane's choice the same;
/// previous then next comes back; a wait is a stop, a thought rides in its
/// request and is none; the buttons
/// are inert only at the ends; the walk crosses turns, a saved one's two
/// nodes counted, the rail following; Chat and Trace keep the stop.
#[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
pub(crate) fn one_walk_one_selection(mut cx: HeadlessAppContext) {
    cx.update(lulu_app::keymap::bind);
    let (handle, session_view) = fan_sized(&mut cx, 1440., 1080.);
    let (you, first, second, end) = (
        node_of(&mut cx, &session_view, |node| {
            matches!(node.kind, NodeKind::You)
        }),
        node_of(&mut cx, &session_view, request_node(1)),
        node_of(&mut cx, &session_view, request_node(2)),
        node_of(&mut cx, &session_view, end_node),
    );
    let sent = node_of(&mut cx, &session_view, prompt_node);
    let (node_b, run) = (
        node_of(&mut cx, &session_view, call("b")),
        node_of(&mut cx, &session_view, call("c")),
    );
    let wait = node_of(&mut cx, &session_view, |node| {
        matches!(node.kind, NodeKind::Waiting { .. })
    });

    // A press: the run, the seventh of nine (what the first request was
    // sent is a stop before it; its thought rides in it, no stop).
    click(&mut cx, handle, card(run));
    assert_eq!(value_of(&mut cx, handle, "tab-steps"), "9", "the stops");
    assert_eq!(one_selection(&mut cx, &session_view).node, run);
    assert_eq!(place(&mut cx, handle), "7 of 9 · turn 1");
    // Previous: the wait on it, a stop with a page of its own.
    click(&mut cx, handle, "pane-previous");
    let stop = one_selection(&mut cx, &session_view);
    assert_eq!(stop.node, wait);
    assert_eq!(
        pane_step(&mut cx, &session_view),
        Some(StepKey::Node { turn: 0, id: wait })
    );
    assert_eq!(place(&mut cx, handle), "6 of 9 · turn 1");
    assert_eq!(
        label_of(&mut cx, handle, ("pane-call", 0usize)),
        "Run: rg -n 'leave out' docs",
        "the call it held"
    );
    // Next comes back.
    click(&mut cx, handle, "pane-next");
    assert_eq!(one_selection(&mut cx, &session_view).node, run);
    // Back to the request, past the calls: its card is chosen, with no
    // caption, and nothing stands between it and its first call.
    for _ in 0..4 {
        click(&mut cx, handle, "pane-previous");
        one_selection(&mut cx, &session_view);
    }
    let stop = one_selection(&mut cx, &session_view);
    assert_eq!((stop.node, stop.drawn_as), (first, first));
    assert_eq!(caption_on(&mut cx, &session_view), None);
    assert_eq!(place(&mut cx, handle), "3 of 9 · turn 1");
    // What it was sent, a page of its own before it.
    click(&mut cx, handle, "pane-previous");
    assert_eq!(one_selection(&mut cx, &session_view).node, sent);
    assert_eq!(place(&mut cx, handle), "2 of 9 · turn 1");
    // The first stop: previous is inert there.
    click(&mut cx, handle, "pane-previous");
    assert_eq!(one_selection(&mut cx, &session_view).node, you);
    assert_eq!(place(&mut cx, handle), "1 of 9 · turn 1");
    click(&mut cx, handle, "pane-previous");
    assert_eq!(
        one_selection(&mut cx, &session_view).node,
        you,
        "nothing before the first"
    );
    // And the last: next is inert there.
    click(&mut cx, handle, card(end));
    assert_eq!(place(&mut cx, handle), "9 of 9 · turn 1");
    click(&mut cx, handle, "pane-next");
    assert_eq!(
        one_selection(&mut cx, &session_view).node,
        end,
        "nothing after the last"
    );

    // The plane's arrows with the pane open beside: the pane follows at
    // once; `↑` from the run goes onto its wait.
    click(&mut cx, handle, card(you));
    for (key, to) in [
        ("down", sent),
        ("down", first),
        ("down", node_b),
        ("right", run),
        ("up", wait),
    ] {
        press_key(&mut cx, handle, key);
        assert_eq!(one_selection(&mut cx, &session_view).node, to, "{key}");
        cx.update(|cx| assert!(session_view.read(cx).pane_open(), "{key}"));
    }
    press_key(&mut cx, handle, "down");
    assert_eq!(
        one_selection(&mut cx, &session_view).node,
        run,
        "back onto its card"
    );
    // The pane closed: the arrows only choose, and `enter` opens.
    press_key(&mut cx, handle, "escape");
    cx.update(|cx| assert!(!session_view.read(cx).pane_open()));
    press_key(&mut cx, handle, "down");
    assert_eq!(one_selection(&mut cx, &session_view).node, second);
    cx.update(|cx| assert!(!session_view.read(cx).pane_open(), "the arrows only chose"));
    press_key(&mut cx, handle, "enter");
    cx.update(|cx| assert!(session_view.read(cx).pane_open()));
    assert_eq!(
        pane_step(&mut cx, &session_view),
        Some(StepKey::Node {
            turn: 0,
            id: second
        })
    );
    one_selection(&mut cx, &session_view);
    // A search hit, the pane open: chosen and shown.
    cx.update_window(handle.into(), |_, window, cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.search_trace_for("leave out", window, cx);
        });
    })
    .unwrap();
    render(&mut cx, handle);
    assert_eq!(
        one_selection(&mut cx, &session_view).node,
        you,
        "the first hit"
    );

    // Turns: a saved one, then two this launch ran; the walk crosses them,
    // and the timeline marks the turn walked to.
    let mut cx2 = cx;
    let (handle, session_view) = sessions_of(
        &mut cx2,
        vec![
            ("explain the turn reducer", short_turn()),
            ("run the shell card tests", calls_turn()),
        ],
    );
    let walk = cx2.update(|cx| session_view.read(cx).conversation.trace().walk());
    assert_eq!(walk.len(), 12, "{walk:#?}");
    let answer = walk[1].clone();
    cx2.update_window(handle.into(), |_, window, cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.open_step(StepKey::of_stop(&answer), window, cx);
        });
    })
    .unwrap();
    render(&mut cx2, handle);
    assert_eq!(
        value_of(&mut cx2, handle, "tab-steps"),
        "12",
        "a saved turn's two nodes count"
    );
    assert_eq!(one_selection(&mut cx2, &session_view), answer);
    assert_eq!(place(&mut cx2, handle), "2 of 12 · turn 1");
    click(&mut cx2, handle, "pane-next");
    let stop = one_selection(&mut cx2, &session_view);
    assert_eq!(stop, walk[2], "on into the next turn");
    assert_eq!(place(&mut cx2, handle), "3 of 12 · turn 2");
    render(&mut cx2, handle);
    assert_eq!(
        selected(&mut cx2, handle, ("timeline-turn", 1usize)),
        Some(true)
    );
    click(&mut cx2, handle, "pane-previous");
    assert_eq!(one_selection(&mut cx2, &session_view), answer, "and back");

    // A step opened from the conversation, then the Trace view: the stop
    // chosen and in view; back on the chat, the step is kept.
    cx2.update(|cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.set_view(CentreColumn::Chat, cx);
        });
    });
    render(&mut cx2, handle);
    cx2.update_window(handle.into(), |_, window, cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.open_step(call_key(2, "a"), window, cx);
        });
    })
    .unwrap();
    render(&mut cx2, handle);
    let read = one_selection(&mut cx2, &session_view);
    cx2.update(|cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.set_view(CentreColumn::Trace, cx);
        });
    });
    render(&mut cx2, handle);
    assert_eq!(one_selection(&mut cx2, &session_view), read);
    assert!(
        in_view(&mut cx2, handle, read.drawn_as),
        "brought into view"
    );
    cx2.update(|cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.set_view(CentreColumn::Chat, cx);
        });
    });
    render(&mut cx2, handle);
    assert_eq!(pane_step(&mut cx2, &session_view), Some(call_key(2, "a")));
}
