//! The rail's timeline: a press, a drag, its edges, hover and its caption, the ticks, a span.

use super::*;

fn centre(bounds: Bounds<Pixels>) -> gpui_kit::Point<Pixels> {
    bounds.center()
}

/// One turn has no rail, and the timeline on the plane is a ghost with no
/// window; a second brings the rail on the conversation and makes the
/// timeline whole, never the rail on the plane.
pub(crate) fn it_comes_with_a_second_turn_and_stays_put(mut cx: HeadlessAppContext) {
    let mut session_view = None;
    let handle = open(&mut cx, 1440., repo(), &mut session_view);
    let session_view = session_view.unwrap();
    cx.update(|cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.begin_turn(PROMPTS[0], cx);
        });
    });
    play(&mut cx, handle, &session_view, short_turn());
    render(&mut cx, handle);
    assert!(!has(&mut cx, handle, "turn-rail"), "one turn, on the chat");
    view(&mut cx, handle, &session_view, CentreColumn::Trace);
    assert!(!has(&mut cx, handle, "turn-rail"), "one turn, on the plane");
    assert!(has(&mut cx, handle, "timeline"), "one turn: a ghost");
    assert_eq!(value_of(&mut cx, handle, "timeline"), "ghost");
    assert!(
        !has(&mut cx, handle, "timeline-window"),
        "a ghost has no window"
    );
    view(&mut cx, handle, &session_view, CentreColumn::Chat);
    cx.update(|cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.begin_turn(PROMPTS[1], cx);
        });
    });
    play(&mut cx, handle, &session_view, short_turn());
    render(&mut cx, handle);
    assert!(has(&mut cx, handle, "turn-rail"), "two turns, on the chat");
    assert!(
        !has(&mut cx, handle, "timeline"),
        "the timeline is the plane's"
    );
    view(&mut cx, handle, &session_view, CentreColumn::Trace);
    assert!(has(&mut cx, handle, "timeline"), "two turns, on the plane");
    assert_eq!(value_of(&mut cx, handle, "timeline"), "", "whole now");
    assert!(has(&mut cx, handle, "timeline-window"));
    assert!(!has(&mut cx, handle, "turn-rail"), "no rail on the plane");
}

/// A press on a dot goes to its turn and stops following; a drag scrubs;
/// the press chooses nothing and leaves the keyboard where it was.
pub(crate) fn a_press_goes_to_its_turn_and_a_drag_scrubs(mut cx: HeadlessAppContext) {
    cx.update(lulu_app::keymap::bind);
    let (handle, session_view) = session(&mut cx, 1440.);
    cx.update_window(handle.into(), |_, window, cx| {
        window.input("half a mess", cx);
    })
    .unwrap();
    assert_eq!(
        draft(&mut cx, &session_view),
        "half a mess",
        "the composer has the keyboard"
    );

    // A press goes to the turn's row, here where all of it is in view; the
    // drag scrubs.
    click(&mut cx, handle, ("rail-tick", 1usize));
    assert_eq!(current(&mut cx, &session_view), 1);
    let (from, to) = (
        centre(bounds_of(&mut cx, handle, ("rail-tick", 1usize))),
        centre(bounds_of(&mut cx, handle, ("rail-tick", 3usize))),
    );
    cx.update_window(handle.into(), |_, window, cx| window.drag(from, to, cx))
        .unwrap();
    render(&mut cx, handle);
    assert_eq!(current(&mut cx, &session_view), 3, "scrubbed on the chat");
    assert_eq!(
        draft(&mut cx, &session_view),
        "half a mess",
        "nothing typed or taken"
    );

    // A session longer than the view: the list scrolls to the turn's row
    // and stops following the end; the turn stays current until the reader
    // scrolls.
    let (handle, session_view) = long_session(&mut cx);
    let list = cx.update(|cx| session_view.read(cx).transcript.list().clone());
    cx.update(|cx| assert!(list.read(cx).is_following_tail()));
    let shown = cx.update(|cx| session_view.read(cx).rail_state().layout().unwrap().shown);
    let turn = shown.start + 10;
    click(&mut cx, handle, ("rail-tick", turn));
    cx.update(|cx| assert!(!list.read(cx).is_following_tail(), "it stopped following"));
    assert_eq!(current(&mut cx, &session_view), turn);
    let row = bounds_of(&mut cx, handle, "transcript");
    assert!(has(&mut cx, handle, ("rail-tick", turn)));
    cx.update_window(handle.into(), |_, window, cx| {
        window.scroll(
            "transcript",
            gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(-200.))),
            cx,
        );
    })
    .unwrap();
    render(&mut cx, handle);
    let seen = cx.update(|cx| session_view.read(cx).rail_state().seen().unwrap());
    assert!(
        seen.on_screen.contains(&seen.current),
        "{seen:?} in {row:?}"
    );
    assert_ne!(seen.current, turn, "scrolled away: the middle again");
}

/// The rail keeps clear of the pane's resize edge (which still resizes) and
/// the list's scrollbar; on the plane there is none, and the timeline is
/// over the plane's controls.
pub(crate) fn it_keeps_clear_of_the_edges_and_the_controls(mut cx: HeadlessAppContext) {
    let (handle, session_view) = session(&mut cx, 1440.);
    let list = bounds_of(&mut cx, handle, "transcript");
    let rail = bounds_of(&mut cx, handle, "turn-rail");
    let bar = gpui_kit::component::scroll::Scrollbar::width();
    assert!(
        rail.right() <= list.right() - bar,
        "clear of the scrollbar: {rail:?} in {list:?}"
    );
    // The pane beside: the rail stays left of its edge, which resizes.
    cx.update_window(handle.into(), |_, window, cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.open_pane(Tab::Changes, window, cx);
        });
    })
    .unwrap();
    render(&mut cx, handle);
    let (rail, edge) = (
        bounds_of(&mut cx, handle, "turn-rail"),
        bounds_of(&mut cx, handle, "pane-edge"),
    );
    assert!(rail.right() < edge.left(), "{rail:?} before {edge:?}");
    let width = cx.update(|cx| session_view.read(cx).pane_width());
    crate::sidebar::drag_edge(&mut cx, handle, "pane-edge", edge.left().as_f32() - 60., 1);
    let after = cx.update(|cx| session_view.read(cx).pane_width());
    assert!(after > width, "the edge still resizes: {width} to {after}");
    cx.update_window(handle.into(), |_, window, cx| {
        session_view.update(cx, |session_view, cx| session_view.close_pane(window, cx));
    })
    .unwrap();
    render(&mut cx, handle);
    // Trace: no rail; the timeline over the plane, the controls under it.
    view(&mut cx, handle, &session_view, CentreColumn::Trace);
    assert!(!has(&mut cx, handle, "turn-rail"));
    let (strip, zoom) = (
        bounds_of(&mut cx, handle, "timeline"),
        bounds_of(&mut cx, handle, "trace-zoom"),
    );
    assert!(strip.bottom() <= zoom.top(), "{strip:?} over {zoom:?}");
}

/// The pointer on a dot shows its turn's caption to the rail's left,
/// inside the column; leaving the rail puts it away.
pub(crate) fn hover_shows_the_caption_and_leaving_hides_it(mut cx: HeadlessAppContext) {
    let (handle, session_view) = session(&mut cx, 1440.);
    assert!(!has(&mut cx, handle, "rail-caption"));
    cx.update_window(handle.into(), |_, window, cx| {
        window.hover(("rail-tick", 1usize), cx);
    })
    .unwrap();
    render(&mut cx, handle);
    assert!(has(&mut cx, handle, "rail-caption"));
    // The dot under the pointer is `text`, the one beside it `muted`.
    let tokens = cx.update(|cx| *lulu_app::theme::tokens(cx));
    let image = cx
        .capture_screenshot(handle.into())
        .expect("Metal rendering");
    let scale = image.width() as f32 / 1440.;
    let dot = |cx: &mut HeadlessAppContext, turn: usize| {
        let at = bounds_of(cx, handle, ("rail-tick", turn)).center();
        let [red, green, blue, _] = image
            .get_pixel(
                (at.x.as_f32() * scale) as u32,
                (at.y.as_f32() * scale) as u32,
            )
            .0;
        [red, green, blue]
    };
    assert_within(
        dot(&mut cx, 1),
        rgb(tokens.text),
        "the dot under the pointer",
    );
    assert_within(dot(&mut cx, 0), rgb(tokens.muted), "its neighbour");
    let title = cx.update(|cx| {
        session_view.read(cx).rail_state().summaries()[1]
            .title
            .clone()
    });
    assert_eq!(label_of(&mut cx, handle, "rail-caption"), title);
    assert_eq!(value_of(&mut cx, handle, "rail-caption"), PROMPTS[1]);
    let (caption, rail, list) = (
        bounds_of(&mut cx, handle, "rail-caption"),
        bounds_of(&mut cx, handle, "turn-rail"),
        bounds_of(&mut cx, handle, "transcript"),
    );
    assert!(caption.right() < rail.left(), "to its left");
    assert!(caption.left() >= list.left(), "inside the column");
    // Onto another dot: its caption.
    cx.update_window(handle.into(), |_, window, cx| {
        window.hover(("rail-tick", 3usize), cx);
    })
    .unwrap();
    render(&mut cx, handle);
    assert_eq!(value_of(&mut cx, handle, "rail-caption"), PROMPTS[3]);
    // Off the rail: no caption, no ground.
    cx.update_window(handle.into(), |_, window, cx| {
        window.hover("composer", cx);
    })
    .unwrap();
    render(&mut cx, handle);
    assert!(!has(&mut cx, handle, "rail-caption"));
    assert!(!cx.update(|cx| session_view.read(cx).rail_state().is_hovered()));
}

/// Each dot says how its turn stands, as its colour shows it: a turn that
/// runs, one that waits on you and one that failed; the others nothing.
pub(crate) fn the_ticks_say_how_each_turn_stands(mut cx: HeadlessAppContext) {
    let (handle, session_view) = session(&mut cx, 1440.);
    let words = |cx: &mut HeadlessAppContext| -> Vec<String> {
        (0..5usize)
            .map(|turn| value_of(cx, handle, ("rail-tick", turn)))
            .collect()
    };
    assert_eq!(words(&mut cx), ["", "", "failed", "", "running"]);
    // The running turn's command asks to run: it waits on you.
    cx.update(|cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.apply_events(
                vec![
                    called(1, 8_200, 120, 6_000, 500),
                    run("q", "cargo test -p lulu --all"),
                    asks_to_run(7, "q", "cargo test -p lulu --all"),
                ],
                cx,
            );
        });
    });
    render(&mut cx, handle);
    assert_eq!(
        value_of(&mut cx, handle, ("rail-tick", 4usize)),
        "waiting on you"
    );
}

/// The timeline moves the plane: a drag of its window pans the plane down
/// and stops following, a press on a turn's name brings its frame's top
/// under the controls and leaves the keyboard where it was, and a press on a
/// bar chooses its node as a press on its card does. The wheel over the
/// rail, on the chat, scrolls the list.
pub(crate) fn the_timeline_moves_the_plane(mut cx: HeadlessAppContext) {
    cx.update(lulu_app::keymap::bind);
    let (handle, session_view) = session(&mut cx, 1440.);
    cx.update_window(handle.into(), |_, window, cx| {
        window.input("half a mess", cx);
    })
    .unwrap();
    view(&mut cx, handle, &session_view, CentreColumn::Trace);
    cx.update(|cx| assert!(session_view.read(cx).trace_state().is_following()));

    // A press on the first turn's name: its frame comes into view.
    click(&mut cx, handle, ("timeline-turn", 0usize));
    cx.update(|cx| {
        let session_view = session_view.read(cx);
        let state = session_view.trace_state();
        assert!(!state.is_following(), "it stopped following");
        assert_eq!(state.chosen(), None, "no node chosen");
        assert!(!session_view.pane_open());
    });
    render(&mut cx, handle);
    let (frame, plane, zoom) = (
        bounds_of(&mut cx, handle, ("trace-frame", 0usize)),
        bounds_of(&mut cx, handle, "trace-plane"),
        bounds_of(&mut cx, handle, "trace-zoom"),
    );
    assert!(
        frame.top() >= zoom.bottom() && frame.top() < plane.top() + px(80.),
        "its top in the safe part: {frame:?} under {zoom:?}"
    );
    cx.update_window(handle.into(), |_, window, cx| window.input("ge", cx))
        .unwrap();
    assert_eq!(
        draft(&mut cx, &session_view),
        "half a messge",
        "the keyboard stayed"
    );

    // A drag of the window to the right: the plane goes down the session.
    let pan_y = |cx: &mut HeadlessAppContext| {
        cx.update(|cx| session_view.read(cx).trace_state().pan().unwrap().y)
    };
    let before = pan_y(&mut cx);
    let window = bounds_of(&mut cx, handle, "timeline-window");
    let from = gpui_kit::point(window.left() + px(2.), window.center().y);
    let to = gpui_kit::point(from.x + px(240.), from.y);
    pointer(&mut cx, handle, Pointer::Move(false), from);
    pointer(&mut cx, handle, Pointer::Down, from);
    pointer(&mut cx, handle, Pointer::Move(true), to);
    pointer(&mut cx, handle, Pointer::Up, to);
    let after = pan_y(&mut cx);
    assert!(
        after < before - 50.,
        "the plane went down: {before} to {after}"
    );
    let moved = bounds_of(&mut cx, handle, "timeline-window");
    assert!(moved.left() > window.left(), "{window:?} to {moved:?}");
    cx.update(|cx| assert!(!session_view.read(cx).trace_state().is_following()));

    // A press on the failed turn's request chooses it.
    let (id, began) = cx.update(|cx| {
        let turn = session_view.read(cx).trace_state().turns()[2].clone();
        let bar = turn
            .lanes()
            .bars
            .into_iter()
            .find(|bar| bar.track == agent::turn::trace::Track::Model)
            .expect("a model bar");
        (bar.node, bar.began_ms)
    });
    click(&mut cx, handle, format!("timeline-bar-{}-{began}", id.0));
    cx.update(|cx| {
        let session_view = session_view.read(cx);
        assert_eq!(
            session_view.trace_state().chosen(),
            Some(id),
            "the bar's node chosen"
        );
        assert!(session_view.pane_open(), "and opened beside the plane");
    });

    // And on the chat the wheel over the rail scrolls the list.
    let (handle, session_view) = long_session(&mut cx);
    let list = cx.update(|cx| session_view.read(cx).transcript.list().clone());
    let before = cx.update(|cx| list.read(cx).spot());
    cx.update_window(handle.into(), |_, window, cx| {
        window.scroll(
            "turn-rail",
            gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(300.))),
            cx,
        );
    })
    .unwrap();
    render(&mut cx, handle);
    assert_ne!(
        cx.update(|cx| list.read(cx).spot()),
        before,
        "the list scrolled"
    );
}

/// The timeline marks a span: a drag along its track away from the window
/// marks it (a band with its totals over it), lets go to bring it into view
/// (the plane stops following and moves), `esc` clears it first, and its
/// `×` does too; a click on the ground clears it and takes the plane there.
/// The pointer over the track draws a line across the lanes, and the node
/// chosen has a ring around its bars.
pub(crate) fn the_timeline_marks_a_span(mut cx: HeadlessAppContext) {
    cx.update(lulu_app::keymap::bind);
    let (handle, session_view) = session(&mut cx, 1440.);
    view(&mut cx, handle, &session_view, CentreColumn::Trace);
    let marked =
        |cx: &mut HeadlessAppContext| cx.update(|cx| session_view.read(cx).trace_state().marked());
    let pan_y = |cx: &mut HeadlessAppContext| {
        cx.update(|cx| session_view.read(cx).trace_state().pan().unwrap().y)
    };

    // A drag over the first turns, left of the window on the last.
    let (track, window) = (
        bounds_of(&mut cx, handle, "timeline-track"),
        bounds_of(&mut cx, handle, "timeline-window"),
    );
    let y = track.center().y;
    let from = gpui_kit::point(track.left() + px(4.), y);
    let to = gpui_kit::point(window.left() - px(40.), y);
    assert!(
        to.x > from.x + px(40.),
        "room to drag: {track:?} {window:?}"
    );
    let before = pan_y(&mut cx);
    pointer(&mut cx, handle, Pointer::Move(false), from);
    pointer(&mut cx, handle, Pointer::Down, from);
    pointer(&mut cx, handle, Pointer::Move(true), to);
    assert!(marked(&mut cx).is_some(), "the drag marks a span");
    assert_eq!(pan_y(&mut cx), before, "the plane waits for the release");
    pointer(&mut cx, handle, Pointer::Up, to);
    render(&mut cx, handle);
    let range = marked(&mut cx).expect("the span stays");
    assert_eq!(range.from.turn, 0, "{range:?}");
    assert!(range.to.turn < 4, "{range:?}");
    assert!(has(&mut cx, handle, "timeline-range"));
    let words = label_of(&mut cx, handle, "timeline-range-totals");
    assert!(words.contains("Model"), "the totals: {words}");
    assert!(pan_y(&mut cx) > before, "the plane went up the session");
    cx.update(|cx| assert!(!session_view.read(cx).trace_state().is_following()));
    let band = bounds_of(&mut cx, handle, "timeline-range");
    let window = bounds_of(&mut cx, handle, "timeline-window");
    assert!(
        window.left() < band.right() && window.right() > band.left(),
        "the window is on the span: {window:?} {band:?}"
    );

    // `esc` clears it, and the plane stays.
    let kept = pan_y(&mut cx);
    crate::cards::press(&mut cx, handle, "escape");
    assert!(marked(&mut cx).is_none(), "esc clears the span first");
    assert_eq!(pan_y(&mut cx), kept);
    assert!(!has(&mut cx, handle, "timeline-range"));

    // The window now lies on that span, and a drag in it pans: a span is
    // marked from outside it. One at the right end, dragged leftwards; its
    // `×` clears it.
    let drag = |cx: &mut HeadlessAppContext, start, end| {
        pointer(cx, handle, Pointer::Move(false), start);
        pointer(cx, handle, Pointer::Down, start);
        pointer(cx, handle, Pointer::Move(true), end);
        pointer(cx, handle, Pointer::Up, end);
    };
    let right = gpui_kit::point(track.right() - px(4.), y);
    let window = bounds_of(&mut cx, handle, "timeline-window");
    assert!(window.right() < right.x - px(100.), "{window:?}");
    drag(&mut cx, right, gpui_kit::point(right.x - px(100.), y));
    let range = marked(&mut cx).expect("a span from the right");
    assert_eq!(range.to.turn, 4, "{range:?}");
    click(&mut cx, handle, "timeline-range-clear");
    assert!(marked(&mut cx).is_none(), "the × clears it");

    // Marked again on the left, a click on the ground at the right end (the
    // Waiting lane, empty in this session) clears it and takes the plane
    // there.
    drag(&mut cx, from, to);
    assert!(marked(&mut cx).is_some());
    let ground = gpui_kit::point(right.x, track.bottom() - px(4.));
    let at_span = pan_y(&mut cx);
    pointer(&mut cx, handle, Pointer::Move(false), ground);
    pointer(&mut cx, handle, Pointer::Down, ground);
    pointer(&mut cx, handle, Pointer::Up, ground);
    assert!(marked(&mut cx).is_none(), "a click clears it");
    assert!(
        pan_y(&mut cx) < at_span,
        "and takes the plane down to the last turn"
    );

    // The pointer over the track: a line across the lanes; gone when it
    // leaves.
    pointer(&mut cx, handle, Pointer::Move(false), to);
    assert!(
        has(&mut cx, handle, "timeline-hover"),
        "the line under the pointer"
    );
    let line = bounds_of(&mut cx, handle, "timeline-hover");
    assert!((line.left() - to.x).abs() < px(1.5), "{line:?} at {to:?}");
    let plane = bounds_of(&mut cx, handle, "trace-plane");
    pointer(&mut cx, handle, Pointer::Move(false), plane.center());
    assert!(
        !has(&mut cx, handle, "timeline-hover"),
        "gone off the track"
    );

    // A bar chosen has a ring around it.
    let (id, began) = cx.update(|cx| {
        let turn = session_view.read(cx).trace_state().turns()[1].clone();
        let bar = turn
            .lanes()
            .bars
            .into_iter()
            .find(|bar| bar.track == agent::turn::trace::Track::Model)
            .expect("a model bar");
        (bar.node, bar.began_ms)
    });
    let bar = format!("timeline-bar-{}-{began}", id.0);
    click(&mut cx, handle, bar.clone());
    cx.update(|cx| assert_eq!(session_view.read(cx).trace_state().chosen(), Some(id)));
    assert!(
        has(&mut cx, handle, ("timeline-chosen", 0usize)),
        "the ring"
    );
    let (ring, drawn) = (
        bounds_of(&mut cx, handle, ("timeline-chosen", 0usize)),
        bounds_of(&mut cx, handle, bar),
    );
    assert!(
        ring.left() < drawn.left() && ring.right() > drawn.right(),
        "around the bar: {ring:?} {drawn:?}"
    );
}

/// A pointer resting on the rail when the pane takes the column's place
/// (expanded) and gone when it closes leaves the rail at rest: no
/// ground, no caption, the window following again.
pub(crate) fn hover_goes_when_the_rail_is_put_away(mut cx: HeadlessAppContext) {
    let (handle, session_view) = session(&mut cx, 1100.);
    cx.update_window(handle.into(), |_, window, cx| {
        window.hover(("rail-tick", 1usize), cx);
    })
    .unwrap();
    render(&mut cx, handle);
    assert!(has(&mut cx, handle, "rail-caption"));
    cx.update_window(handle.into(), |_, window, cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.open_pane(Tab::Changes, window, cx);
            session_view.set_pane_expanded(true, window, cx);
        });
    })
    .unwrap();
    render(&mut cx, handle);
    assert!(
        !has(&mut cx, handle, "turn-rail"),
        "the pane has the column"
    );
    cx.update_window(handle.into(), |_, window, cx| {
        window.hover("pane", cx);
    })
    .unwrap();
    cx.update_window(handle.into(), |_, window, cx| {
        session_view.update(cx, |session_view, cx| session_view.close_pane(window, cx));
    })
    .unwrap();
    render(&mut cx, handle);
    assert!(has(&mut cx, handle, "turn-rail"));
    assert!(!has(&mut cx, handle, "rail-caption"), "no caption");
    cx.update(|cx| {
        let rail = session_view.read(cx).rail_state();
        assert!(!rail.is_hovered() && !rail.is_scrubbing(), "at rest");
    });
}
