//! The navigators' boards: the timeline, a span, a caption, the chat's rail, a long session.

use super::*;

/// Trace: the timeline over the plane on five turns, no rail; the last
/// turn running (its name in `accent`), the third failed (its bar in `err`),
/// and the window over the last turn, where the plane opens.
pub(crate) fn timeline_board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let (handle, session_view) = session(&mut cx, 1440.);
    view(&mut cx, handle, &session_view, CentreColumn::Trace);
    assert!(
        !has(&mut cx, handle, "turn-rail"),
        "the timeline has its place"
    );
    assert!(has(&mut cx, handle, "timeline"));
    for turn in 0..5usize {
        assert!(has(&mut cx, handle, ("timeline-turn", turn)), "{turn}");
    }
    let (strip, plane) = (
        bounds_of(&mut cx, handle, "timeline"),
        bounds_of(&mut cx, handle, "trace-plane"),
    );
    assert!(strip.bottom() <= plane.top(), "{strip:?} over {plane:?}");
    let (window, track, last) = (
        bounds_of(&mut cx, handle, "timeline-window"),
        bounds_of(&mut cx, handle, "timeline-track"),
        bounds_of(&mut cx, handle, ("timeline-turn", 4usize)),
    );
    assert!(window.left() >= track.left() && window.right() <= track.right() + px(1.));
    assert!(
        window.right() > last.left(),
        "the window over the last turn: {window:?}, {last:?}"
    );
    capture(
        &mut cx,
        handle,
        out,
        &crate::golden::named("app-trace-timeline", dark),
    );
}

/// Trace: a span marked on the timeline over the first three turns, the
/// plane brought to it, its totals over it, the second turn's first request
/// chosen with its ring, and the pointer's line over the track.
pub(crate) fn span_board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let (handle, session_view) = session(&mut cx, 1440.);
    view(&mut cx, handle, &session_view, CentreColumn::Trace);
    let track = bounds_of(&mut cx, handle, "timeline-track");
    let ends = cx.update(|cx| {
        let state = session_view.read(cx).trace_state();
        (state.turns().len(), track.size.width.as_f32())
    });
    assert_eq!(ends.0, 5);
    // From the first turn's start to the third turn's end.
    let third = bounds_of(&mut cx, handle, ("timeline-turn", 2usize));
    let fourth = bounds_of(&mut cx, handle, ("timeline-turn", 3usize));
    let y = track.center().y;
    let (from, to) = (
        gpui_kit::point(track.left() + px(1.), y),
        gpui_kit::point(fourth.left() - px(2.), y),
    );
    assert!(to.x > third.left(), "{third:?} {fourth:?}");
    pointer(&mut cx, handle, Pointer::Move(false), from);
    pointer(&mut cx, handle, Pointer::Down, from);
    pointer(&mut cx, handle, Pointer::Move(true), to);
    pointer(&mut cx, handle, Pointer::Up, to);
    render(&mut cx, handle);
    let range = cx
        .update(|cx| session_view.read(cx).trace_state().marked())
        .expect("a span");
    assert_eq!((range.from.turn, range.to.turn), (0, 2), "{range:?}");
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
    click(&mut cx, handle, format!("timeline-bar-{}-{began}", id.0));
    cx.update(|cx| assert_eq!(session_view.read(cx).trace_state().chosen(), Some(id)));
    assert!(
        cx.update(|cx| session_view.read(cx).trace_state().marked())
            .is_some(),
        "a node in the span keeps it"
    );
    // The pane opened beside the plane: the track is narrower now.
    let track = bounds_of(&mut cx, handle, "timeline-track");
    let over = gpui_kit::point(track.right() - px(120.), y);
    pointer(&mut cx, handle, Pointer::Move(false), over);
    assert!(has(&mut cx, handle, "timeline-hover"));
    capture(
        &mut cx,
        handle,
        out,
        &crate::golden::named("app-trace-span", dark),
    );
}

/// The rail under the pointer: no ground behind the dots, no dot grown, the
/// dot under it in `text`, and the caption of the failed turn beside it: its
/// message over `3 of 5` and `failed`.
pub(crate) fn caption_board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let (handle, session_view) = session(&mut cx, 1440.);
    let before = bounds_of(&mut cx, handle, ("rail-tick", 0usize));
    let at_rest = bounds_of(&mut cx, handle, "turn-rail");
    cx.update_window(handle.into(), |_, window, cx| {
        window.hover(("rail-tick", 2usize), cx);
    })
    .unwrap();
    render(&mut cx, handle);
    assert!(cx.update(|cx| session_view.read(cx).rail_state().is_hovered()));
    assert!(has(&mut cx, handle, "rail-caption"));
    assert_eq!(
        label_of(&mut cx, handle, "rail-caption"),
        "Turn 3 · 1.2s · failed",
        "the SDK's title (no tokens for a turn that read none) and that it failed"
    );
    assert_eq!(value_of(&mut cx, handle, "rail-caption"), PROMPTS[2]);
    let after = bounds_of(&mut cx, handle, ("rail-tick", 0usize));
    assert_eq!(after.size, before.size, "no dot grows");
    assert_eq!(after.size.width, px(6.), "every dot is 6 px");
    assert_eq!(
        after.center(),
        before.center(),
        "and stays where it was, centred"
    );
    let ground = bounds_of(&mut cx, handle, "turn-rail");
    assert!(
        ground.size.width > at_rest.size.width,
        "the hit area is wider under the pointer: {ground:?} from {at_rest:?}"
    );
    // The card is short: two lines of message and a footer, and as wide as
    // a short card.
    let card = bounds_of(&mut cx, handle, "rail-caption");
    assert!(
        card.size.width >= px(260.) && card.size.width <= px(280.),
        "{card:?}"
    );
    assert!(card.size.height <= px(100.), "{card:?}");
    let image = cx
        .capture_screenshot(handle.into())
        .expect("Metal rendering");
    // The scale of the picture to the window, and the colour it holds at a
    // point of the window.
    let scale = image.width() as f32 / 1440.;
    let colour = |x: f32, y: f32| *image.get_pixel((x * scale) as u32, (y * scale) as u32);
    // Never a ground: between two dots and at the hit area's right edge (the
    // caption's shadow reaches its left), the picture holds what it does just
    // above the rail, over the same column of the list.
    let between = bounds_of(&mut cx, handle, ("rail-tick", 2usize)).center();
    for (x, y) in [
        (between.x.as_f32(), between.y.as_f32() + 6.),
        (ground.right().as_f32() - 5., between.y.as_f32()),
    ] {
        assert_eq!(
            colour(x, y),
            colour(x, ground.top().as_f32() - 12.),
            "nothing behind the dots, hovered: at {x}, {y}"
        );
    }
    // The dot under the pointer keeps the colour of its own: this turn
    // failed, so `err`; the others stay as they were.
    let tokens = cx.update(|cx| *lulu_app::theme::tokens(cx));
    let dot = |turn: usize, cx: &mut HeadlessAppContext| {
        let at = bounds_of(cx, handle, ("rail-tick", turn)).center();
        let [red, green, blue, _] = colour(at.x.as_f32(), at.y.as_f32()).0;
        [red, green, blue]
    };
    assert_within(
        dot(2, &mut cx),
        rgb(tokens.err),
        "the failed dot under the pointer",
    );
    assert_within(dot(1, &mut cx), rgb(tokens.muted), "another on screen");
    crate::golden::record(&image, out, &crate::golden::named("app-rail-caption", dark));
}

/// Chat: the same session on the conversation, the rail in the same place.
pub(crate) fn chat_board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let (handle, session_view) = session(&mut cx, 1440.);
    assert!(has(&mut cx, handle, "transcript"));
    assert!(has(&mut cx, handle, "turn-rail"));
    // Earlier turns keep their answers now, so the five no longer fit in
    // the view: the list ends on the last turn, and the current one is
    // whichever holds the view's middle.
    let seen = cx.update(|cx| session_view.read(cx).rail_state().seen().expect("drawn"));
    assert_eq!(
        seen.on_screen.end, 5,
        "the list ends on the last turn: {seen:?}"
    );
    // The list shows from the end of the second turn to the last step of the
    // fifth. Its middle falls just under the third turn's problem block, in
    // the gap before the fourth turn's message (see the app-rail-chat
    // reference), so the fourth turn is the current one.
    assert_eq!(
        seen.current, 3,
        "the turn after the failed one holds the middle: {seen:?}"
    );
    assert!(seen.on_screen.contains(&seen.current), "{seen:?}");
    assert_eq!(value_of(&mut cx, handle, ("rail-tick", 2usize)), "failed");
    capture(
        &mut cx,
        handle,
        out,
        &crate::golden::named("app-rail-chat", dark),
    );
}

/// Long: a session of many turns, the rail a window of 41 of them round the
/// turn gone to in the middle of the session, both ends fading.
pub(crate) fn long_board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let (handle, session_view) = long_session(&mut cx);
    cx.update(|cx| {
        session_view.update(cx, |session_view, cx| session_view.go_to_turn(LONG / 2, cx));
    });
    render(&mut cx, handle);
    let layout = cx.update(|cx| session_view.read(cx).rail_state().layout().expect("drawn"));
    assert_eq!(
        layout.shown.len(),
        lulu_app::views::rail::WINDOW,
        "a window: {:?}",
        layout.shown
    );
    assert!(layout.shown.contains(&(LONG / 2)));
    assert!(
        layout.shown.start > 0 && layout.shown.end < LONG,
        "both ends open"
    );
    assert_eq!(layout.fade(layout.shown.start), Some(0));
    assert_eq!(
        current(&mut cx, &session_view),
        LONG / 2,
        "the turn gone to"
    );
    assert!(
        !has(&mut cx, handle, ("rail-tick", 0usize)),
        "out of the window"
    );
    capture(
        &mut cx,
        handle,
        out,
        &crate::golden::named("app-rail-long", dark),
    );
}

/// The navigators' boards, in `dark` or light.
pub(crate) fn boards(context: fn() -> HeadlessAppContext, out: &Path, dark: bool) {
    timeline_board(context(), out, dark);
    span_board(context(), out, dark);
    caption_board(context(), out, dark);
    chat_board(context(), out, dark);
    long_board(context(), out, dark);
}
