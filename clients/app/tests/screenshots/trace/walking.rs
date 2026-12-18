//! One walk, one selection: every way onto a stop leaves the pane and the
//! plane on the same one.

use super::{
    bounds_of, call, call_key, calls_turn, caption_on, card, click, end_node, fan_sized, label_of,
    node_of, one_selection, pane_step, place, press_key, prompt_node, render, request_node,
    selected, sessions_of, short_turn, value_of, CentreColumn, Entity, HeadlessAppContext, NodeId,
    NodeKind, Root, SessionView, StepKey, WindowHandle,
};

/// One walk, one selection (`app.md` §14, §16): a press on a card, the
/// pane's previous and next, the plane's arrows with the pane open beside
/// and with it closed, `enter`, a search hit and a step opened from the
/// conversation all leave the pane's stop and the plane's choice the same;
/// previous then next comes back; a wait is a stop, a thought rides in its
/// request and is none; the buttons
/// are inert only at the ends; the walk crosses turns, a saved one's two
/// nodes counted, the rail following; Chat and Trace keep the stop.
pub(crate) fn one_walk_one_selection(mut cx: HeadlessAppContext) {
    cx.update(lulu_app::keymap::bind);
    let (handle, session_view) = fan_sized(&mut cx, 1440., 1080.);
    let stops = stops_of(&mut cx, &session_view);
    a_press_and_the_ends(&mut cx, handle, &session_view, &stops);
    the_arrows_and_enter(&mut cx, handle, &session_view, &stops);
    let (turns_handle, turns_view) = across_turns(&mut cx);
    a_step_from_the_conversation(&mut cx, turns_handle, &turns_view);
}

/// The fan's stops the walk goes onto.
struct Stops {
    you: NodeId,
    first: NodeId,
    second: NodeId,
    end: NodeId,
    sent: NodeId,
    node_b: NodeId,
    run: NodeId,
    wait: NodeId,
}

/// Finds the fan's stops, in the order the walk has always looked them up.
fn stops_of(cx: &mut HeadlessAppContext, session_view: &Entity<SessionView>) -> Stops {
    let (you, first, second, end) = (
        node_of(cx, session_view, |node| matches!(node.kind, NodeKind::You)),
        node_of(cx, session_view, request_node(1)),
        node_of(cx, session_view, request_node(2)),
        node_of(cx, session_view, end_node),
    );
    let sent = node_of(cx, session_view, prompt_node);
    let (node_b, run) = (
        node_of(cx, session_view, call("b")),
        node_of(cx, session_view, call("c")),
    );
    let wait = node_of(cx, session_view, |node| {
        matches!(node.kind, NodeKind::Waiting { .. })
    });
    Stops {
        you,
        first,
        second,
        end,
        sent,
        node_b,
        run,
        wait,
    }
}

/// A press on the run, then previous and next out to both ends.
fn a_press_and_the_ends(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    session_view: &Entity<SessionView>,
    stops: &Stops,
) {
    let Stops {
        you,
        first,
        end,
        sent,
        run,
        wait,
        ..
    } = *stops;
    // A press: the run, the seventh of nine (what the first request was
    // sent is a stop before it; its thought rides in it, no stop).
    click(cx, handle, card(run));
    assert_eq!(value_of(cx, handle, "tab-steps"), "9", "the stops");
    assert_eq!(one_selection(cx, session_view).node, run);
    assert_eq!(place(cx, handle), "7 of 9 · turn 1");
    // Previous: the wait on it, a stop with a page of its own.
    click(cx, handle, "pane-previous");
    let stop = one_selection(cx, session_view);
    assert_eq!(stop.node, wait);
    assert_eq!(
        pane_step(cx, session_view),
        Some(StepKey::Node { turn: 0, id: wait })
    );
    assert_eq!(place(cx, handle), "6 of 9 · turn 1");
    assert_eq!(
        label_of(cx, handle, ("pane-call", 0usize)),
        "Run: rg -n 'leave out' docs",
        "the call it held"
    );
    // Next comes back.
    click(cx, handle, "pane-next");
    assert_eq!(one_selection(cx, session_view).node, run);
    // Back to the request, past the calls: its card is chosen, with no
    // caption, and nothing stands between it and its first call.
    for _ in 0..4 {
        click(cx, handle, "pane-previous");
        one_selection(cx, session_view);
    }
    let stop = one_selection(cx, session_view);
    assert_eq!((stop.node, stop.drawn_as), (first, first));
    assert_eq!(caption_on(cx, session_view), None);
    assert_eq!(place(cx, handle), "3 of 9 · turn 1");
    // What it was sent, a page of its own before it.
    click(cx, handle, "pane-previous");
    assert_eq!(one_selection(cx, session_view).node, sent);
    assert_eq!(place(cx, handle), "2 of 9 · turn 1");
    // The first stop: previous is inert there.
    click(cx, handle, "pane-previous");
    assert_eq!(one_selection(cx, session_view).node, you);
    assert_eq!(place(cx, handle), "1 of 9 · turn 1");
    click(cx, handle, "pane-previous");
    assert_eq!(
        one_selection(cx, session_view).node,
        you,
        "nothing before the first"
    );
    // And the last: next is inert there.
    click(cx, handle, card(end));
    assert_eq!(place(cx, handle), "9 of 9 · turn 1");
    click(cx, handle, "pane-next");
    assert_eq!(
        one_selection(cx, session_view).node,
        end,
        "nothing after the last"
    );
}

/// The plane's arrows with the pane open and closed, `enter` and a search hit.
fn the_arrows_and_enter(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    session_view: &Entity<SessionView>,
    stops: &Stops,
) {
    let Stops {
        you,
        first,
        second,
        sent,
        node_b,
        run,
        wait,
        ..
    } = *stops;
    // The plane's arrows with the pane open beside: the pane follows at
    // once; `↑` from the run goes onto its wait.
    click(cx, handle, card(you));
    for (key, to) in [
        ("down", sent),
        ("down", first),
        ("down", node_b),
        ("right", run),
        ("up", wait),
    ] {
        press_key(cx, handle, key);
        assert_eq!(one_selection(cx, session_view).node, to, "{key}");
        cx.update(|cx| assert!(session_view.read(cx).pane_open(), "{key}"));
    }
    press_key(cx, handle, "down");
    assert_eq!(
        one_selection(cx, session_view).node,
        run,
        "back onto its card"
    );
    // The pane closed: the arrows only choose, and `enter` opens.
    press_key(cx, handle, "escape");
    cx.update(|cx| assert!(!session_view.read(cx).pane_open()));
    press_key(cx, handle, "down");
    assert_eq!(one_selection(cx, session_view).node, second);
    cx.update(|cx| assert!(!session_view.read(cx).pane_open(), "the arrows only chose"));
    press_key(cx, handle, "enter");
    cx.update(|cx| assert!(session_view.read(cx).pane_open()));
    assert_eq!(
        pane_step(cx, session_view),
        Some(StepKey::Node {
            turn: 0,
            id: second
        })
    );
    one_selection(cx, session_view);
    // A search hit, the pane open: chosen and shown.
    cx.update_window(handle.into(), |_, window, cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.search_trace_for("leave out", window, cx);
        });
    })
    .unwrap();
    render(cx, handle);
    assert_eq!(one_selection(cx, session_view).node, you, "the first hit");
}

/// A saved turn and two run this launch, walked across; gives their window.
fn across_turns(cx: &mut HeadlessAppContext) -> (WindowHandle<Root>, Entity<SessionView>) {
    // Turns: a saved one, then two this launch ran; the walk crosses them,
    // and the timeline marks the turn walked to.
    let (handle, session_view) = sessions_of(
        cx,
        vec![
            ("explain the turn reducer", short_turn()),
            ("run the shell card tests", calls_turn()),
        ],
    );
    let walk = cx.update(|cx| session_view.read(cx).conversation.trace().walk());
    assert_eq!(walk.len(), 12, "{walk:#?}");
    let answer = walk[1].clone();
    cx.update_window(handle.into(), |_, window, cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.open_step(StepKey::of_stop(&answer), window, cx);
        });
    })
    .unwrap();
    render(cx, handle);
    assert_eq!(
        value_of(cx, handle, "tab-steps"),
        "12",
        "a saved turn's two nodes count"
    );
    assert_eq!(one_selection(cx, &session_view), answer);
    assert_eq!(place(cx, handle), "2 of 12 · turn 1");
    click(cx, handle, "pane-next");
    let stop = one_selection(cx, &session_view);
    assert_eq!(stop, walk[2], "on into the next turn");
    assert_eq!(place(cx, handle), "3 of 12 · turn 2");
    render(cx, handle);
    assert_eq!(selected(cx, handle, ("timeline-turn", 1usize)), Some(true));
    click(cx, handle, "pane-previous");
    assert_eq!(one_selection(cx, &session_view), answer, "and back");
    (handle, session_view)
}

/// A step opened from the conversation, then the Trace view and back.
fn a_step_from_the_conversation(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    session_view: &Entity<SessionView>,
) {
    // A step opened from the conversation, then the Trace view: the stop
    // chosen and in view; back on the chat, the step is kept.
    cx.update(|cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.set_view(CentreColumn::Chat, cx);
        });
    });
    render(cx, handle);
    cx.update_window(handle.into(), |_, window, cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.open_step(call_key(2, "a"), window, cx);
        });
    })
    .unwrap();
    render(cx, handle);
    let read = one_selection(cx, session_view);
    cx.update(|cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.set_view(CentreColumn::Trace, cx);
        });
    });
    render(cx, handle);
    assert_eq!(one_selection(cx, session_view), read);
    assert!(in_view(cx, handle, read.drawn_as), "brought into view");
    cx.update(|cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.set_view(CentreColumn::Chat, cx);
        });
    });
    render(cx, handle);
    assert_eq!(pane_step(cx, session_view), Some(call_key(2, "a")));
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
