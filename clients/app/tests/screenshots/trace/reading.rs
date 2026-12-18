//! Reading a node: the pane, the call, request and end boards, the captions, one walk.

use super::*;

pub(super) fn caption_on(
    cx: &mut HeadlessAppContext,
    session_view: &Entity<SessionView>,
) -> Option<CaptionTarget> {
    cx.update(|cx| session_view.read(cx).trace_state().caption())
}

pub(super) fn end_node(node: &TraceNode) -> bool {
    matches!(node.kind, NodeKind::End(_))
}

/// Reading a node: a click on each kind opens what it opens (a call its
/// step with its facts, a request its page and its calls, the end the
/// turn's facts), the plane keeping the keyboard; `←→` from a page go to
/// the steps around it; the arrows walk the turn with the caption on the
/// node; `enter` opens it; `esc` closes the pane, clears the choice, then
/// goes back to the chat; the search finds nodes and goes from hit to hit,
/// its field taking every key; the caption shows after a rest and goes.
pub(crate) fn reading_a_node(mut cx: HeadlessAppContext) {
    cx.update(lulu_app::keymap::bind);
    // As tall as the turn, so every card it presses is in view.
    let (handle, session_view) = fan_sized(&mut cx, 1440., 1080.);
    let run = a_call(&mut cx, handle, &session_view);
    let first = a_request_that_wrote_nothing(&mut cx, handle, &session_view);
    let second = a_request_that_answered(&mut cx, handle, &session_view);
    let end = the_end(&mut cx, handle, &session_view);
    let stops = Stops {
        run,
        first,
        second,
        end,
    };
    let (you, node_a, node_b) = the_keys(&mut cx, handle, &session_view, &stops);
    esc_back_to_the_chat(&mut cx, handle, &session_view, second);
    the_search(&mut cx, handle, &session_view, [you, node_b, run]);
    the_caption(&mut cx, handle, &session_view, node_a);
}

/// The nodes the keys walk past, found as each was opened.
struct Stops {
    run: NodeId,
    first: NodeId,
    second: NodeId,
    end: NodeId,
}

fn zoom(cx: &mut HeadlessAppContext, session_view: &Entity<SessionView>) -> Zoom {
    cx.update(|cx| session_view.read(cx).trace_state().zoom())
}

/// Opens the run, and gives it.
fn a_call(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    session_view: &Entity<SessionView>,
) -> NodeId {
    // A call: its step, with its facts over it; the plane keeps the keys.
    let run = node_of(cx, session_view, call("c"));
    click(cx, handle, card(run));
    assert_eq!(pane_step(cx, session_view), Some(call_key(0, "c")));
    let facts = value_of(cx, handle, "pane-facts");
    assert!(facts.contains("Waited on you: 3.1s, allowed"), "{facts}");
    assert!(facts.contains("Request: Request 1"), "{facts}");
    assert!(
        facts.contains("Started: 12:00:"),
        "the held clock's day: {facts}"
    );
    press_key(cx, handle, "left");
    assert_eq!(
        chosen(cx, session_view),
        Some(node_of(cx, session_view, call("b"))),
        "the plane kept the keyboard"
    );
    run
}

/// Opens the first request, and gives it.
fn a_request_that_wrote_nothing(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    session_view: &Entity<SessionView>,
) -> NodeId {
    // A request that wrote nothing: its page lists its calls, a row each,
    // and a row opens its call.
    let first = node_of(cx, session_view, request_node(1));
    click(cx, handle, card(first));
    assert_eq!(
        pane_step(cx, session_view),
        Some(StepKey::Node { turn: 0, id: first })
    );
    assert!(has(cx, handle, "pane-page"));
    let facts = value_of(cx, handle, "pane-facts");
    assert!(facts.contains("Model: nemotron-3.5-lightning"), "{facts}");
    assert!(facts.contains("Cache read: 72%"), "{facts}");
    assert!(facts.contains("First token: 420ms"), "{facts}");
    assert!(!has(cx, handle, "pane-find"), "no text: no search");
    // Its thought is its Thinking tab, searched as a text is; back on Reply
    // for the requests after it.
    click(cx, handle, ("pane-view", 1usize));
    assert_eq!(value_of(cx, handle, "pane-views"), "Thinking");
    assert!(has(cx, handle, "pane-find"), "a thought: its search");
    click(cx, handle, ("pane-view", 0usize));
    assert_eq!(value_of(cx, handle, "pane-views"), "Reply");
    // `→` goes to its first call: the thought is no stop of its own.
    click(cx, handle, "pane-next");
    assert_eq!(pane_step(cx, session_view), Some(call_key(0, "a")));
    click(cx, handle, "pane-previous");
    assert_eq!(one_selection(cx, session_view).node, first);
    assert_eq!(
        label_of(cx, handle, ("pane-call", 2usize)),
        "Run: rg -n 'leave out' docs"
    );
    click(cx, handle, ("pane-call", 2usize));
    assert_eq!(pane_step(cx, session_view), Some(call_key(0, "c")));
    first
}

/// Opens the second request, and gives it.
fn a_request_that_answered(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    session_view: &Entity<SessionView>,
) -> NodeId {
    // A request that answered: its reply, searched as a step is; `←` goes
    // to the step before it, the run.
    let second = node_of(cx, session_view, request_node(2));
    click(cx, handle, card(second));
    assert!(has(cx, handle, "pane-find"), "a text: its search");
    assert!(has(cx, handle, ("pane-row", 0usize)));
    click(cx, handle, "pane-previous");
    assert_eq!(pane_step(cx, session_view), Some(call_key(0, "c")));
    second
}

/// Opens the turn's end, and gives it.
fn the_end(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    session_view: &Entity<SessionView>,
) -> NodeId {
    // The end: the turn's facts and where its time went.
    let end = node_of(cx, session_view, end_node);
    click(cx, handle, card(end));
    assert_eq!(pane_step(cx, session_view), Some(StepKey::Turn(0)));
    let facts = value_of(cx, handle, "pane-facts");
    assert!(
        facts.contains("Requests: 2") && facts.contains("Calls: 3"),
        "{facts}"
    );
    assert!(has(cx, handle, "pane-shares"));
    end
}

/// Walks the turn by its keys; gives your message and the fan's first two calls.
fn the_keys(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    session_view: &Entity<SessionView>,
    stops: &Stops,
) -> (NodeId, NodeId, NodeId) {
    let Stops {
        run,
        first,
        second,
        end,
    } = *stops;
    // The keys: from your message down the spine, into the fan's middle,
    // along it, on down; the caption is on the node the keys are on.
    let you = node_of(cx, session_view, |node| matches!(node.kind, NodeKind::You));
    click(cx, handle, card(you));
    let (node_a, node_b) = (
        node_of(cx, session_view, call("a")),
        node_of(cx, session_view, call("b")),
    );
    let sent = node_of(cx, session_view, prompt_node);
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
        press_key(cx, handle, key);
        assert_eq!(chosen(cx, session_view), Some(to), "{key}");
        assert_eq!(
            caption_on(cx, session_view),
            Some(CaptionTarget::Node(to)),
            "{key}"
        );
    }
    assert!(has(cx, handle, "trace-caption"));
    press_key(cx, handle, "enter");
    assert_eq!(
        pane_step(cx, session_view),
        Some(StepKey::Node {
            turn: 0,
            id: second
        })
    );
    assert_eq!(caption_on(cx, session_view), None, "opening puts it away");
    (you, node_a, node_b)
}

/// Steps back out with `esc`, then opens the trace again.
fn esc_back_to_the_chat(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    session_view: &Entity<SessionView>,
    second: NodeId,
) {
    // esc: the pane, then the choice, then the chat.
    press_key(cx, handle, "escape");
    cx.update(|cx| assert!(!session_view.read(cx).pane_open(), "the pane closed"));
    assert_eq!(chosen(cx, session_view), Some(second), "the choice stays");
    press_key(cx, handle, "escape");
    assert_eq!(chosen(cx, session_view), None, "the choice cleared");
    cx.update(|cx| assert_eq!(session_view.read(cx).view(), CentreColumn::Trace));
    press_key(cx, handle, "escape");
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
    render(cx, handle);
}

/// Searches the plane; `hits` are your message, the search and the run.
fn the_search(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    session_view: &Entity<SessionView>,
    hits: [NodeId; 3],
) {
    let [you, node_b, run] = hits;
    // The search: hits by title and type, one after the other.
    press_ground(cx, handle);
    press_key(cx, handle, "/");
    press_key(cx, handle, "=");
    assert_eq!(
        zoom(cx, session_view),
        Zoom::Near,
        "the field takes the key"
    );
    cx.update_window(handle.into(), |_, window, cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.search_trace_for("leave out", window, cx);
        });
    })
    .unwrap();
    render(cx, handle);
    // Your message says it, the search says it in its title, the run in
    // its command.
    for (place, hit) in [
        ("1 of 3", you),
        ("2 of 3", node_b),
        ("3 of 3", run),
        ("1 of 3", you),
    ] {
        assert_eq!(value_of(cx, handle, "trace-find-place"), place);
        assert_eq!(chosen(cx, session_view), Some(hit), "{place}");
        cx.update_window(handle.into(), |_, _, cx| {
            session_view.update(cx, SessionView::next_trace_hit);
        })
        .unwrap();
        render(cx, handle);
    }
    press_key(cx, handle, "escape");
    assert_eq!(value_of(cx, handle, "trace-find"), "", "cleared");
    press_key(cx, handle, "-");
    assert_eq!(
        zoom(cx, session_view),
        Zoom::Mid,
        "the plane has the keys back"
    );
    press_key(cx, handle, "=");
}

/// Rests on a call for its caption, then pans it away.
fn the_caption(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    session_view: &Entity<SessionView>,
    node_a: NodeId,
) {
    // The caption: after a rest on a card, and gone once the pointer
    // leaves or the plane pans.
    press_ground(cx, handle);
    rest_on(cx, handle, card(node_a));
    assert_eq!(
        caption_on(cx, session_view),
        Some(CaptionTarget::Node(node_a))
    );
    assert_eq!(
        label_of(cx, handle, "trace-caption"),
        "Read: clients/cli/src/tui/shell.rs"
    );
    let caption = bounds_of(cx, handle, "trace-caption");
    let read = bounds_of(cx, handle, card(node_a));
    assert!(
        caption.left() >= read.right()
            || caption.right() <= read.left()
            || caption.top() >= read.bottom(),
        "beside or under its card: {caption:?} {read:?}"
    );
    cx.update(|cx| session_view.update(cx, |session_view, cx| session_view.pan_trace(0., 10., cx)));
    render(cx, handle);
    assert_eq!(caption_on(cx, session_view), None, "a pan puts it away");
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
