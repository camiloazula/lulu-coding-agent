//! The colour picker: opened on its colour, closed, dragged, its strip, a stepped pick.

use super::*;

/// The dot of a colour opens its picker under the pill, on the colour given
/// (not the colour drawn), with the square's handle at its saturation and
/// value and the strip's at its hue; nothing is saved by opening it. The dot
/// again closes it, another colour's dot moves it there, and a press outside
/// closes it.
pub(crate) fn the_dot_opens_the_picker_on_the_colour_given(mut cx: HeadlessAppContext) {
    use lulu_app::theme::colour_model::Hsv;

    let dir = tempfile::tempdir().unwrap();
    let (handle, settings, saver) = open(&mut cx, dir.path());
    assert_eq!(picked(&mut cx, &settings), None);
    assert!(!has(&mut cx, handle, "colour-picker"));

    // `#3d59a1` is drawn stepped (#7189c9), but it is what was given.
    type_into(&mut cx, handle, &settings, "a.accent", "#3d59a1");
    said(&mut cx, &settings, "Accent saved for dark mode.");
    let given = Hex::read("#3d59a1").unwrap();
    let before = (saved(&saver), status(&mut cx, &settings), look(&mut cx));

    click(&mut cx, handle, "appearance-accent-dot");
    assert_eq!(picked(&mut cx, &settings), Some(("Accent", given)));
    assert!(has(&mut cx, handle, "colour-picker"));
    let (_, pill) = centre_of(&mut cx, handle, "appearance-accent-dot");
    let (_, panel) = centre_of(&mut cx, handle, "colour-picker");
    assert!(
        panel.origin.y > pill.origin.y,
        "the panel hangs under the dot's pill"
    );
    assert!(
        (panel.size.width.as_f32() - 240.).abs() < 0.5,
        "240 wide: {panel:?}"
    );
    assert!(
        (panel.size.height.as_f32() - PANEL_HEIGHT).abs() < 0.5,
        "{PANEL_HEIGHT} tall (the height the side is chosen with): {panel:?}"
    );

    // The two surfaces are sliders to a screen reader, with their values.
    cx.update_window(handle.into(), |_, window, _| {
        for (id, label, value) in [
            (
                "colour-picker-square",
                "Saturation and brightness",
                "Saturation ",
            ),
            ("colour-picker-hue", "Hue", "°"),
        ] {
            let slider = window.find(id);
            assert_eq!(slider.role(), Some(gpui_kit::Role::Slider), "{id}");
            assert_eq!(slider.label(), Some(label), "{id}");
            assert!(
                slider.value().is_some_and(|words| words.contains(value)),
                "{id} says its value: {:?}",
                slider.value()
            );
        }
    })
    .unwrap();

    // The handles are where the colour is on the two surfaces.
    let at = Hsv::of(given);
    let (ring, _) = centre_of(&mut cx, handle, "colour-picker-ring");
    let (_, square) = centre_of(&mut cx, handle, "colour-picker-square");
    let want = (
        square.origin.x.as_f32() + at.saturation * 216.,
        square.origin.y.as_f32() + (1. - at.value) * 144.,
    );
    assert!(
        (ring.x.as_f32() - want.0).abs() < 1. && (ring.y.as_f32() - want.1).abs() < 1.,
        "the ring is at {ring:?}, not {want:?}"
    );
    let (handle_at, _) = centre_of(&mut cx, handle, "colour-picker-hue-handle");
    let (_, strip) = centre_of(&mut cx, handle, "colour-picker-hue");
    assert!(
        (handle_at.x.as_f32() - (strip.origin.x.as_f32() + at.hue * 216.)).abs() < 1.,
        "the hue handle is at {handle_at:?}"
    );
    assert!(
        (strip.size.width.as_f32() - 216.).abs() < 0.5
            && (strip.size.height.as_f32() - 12.).abs() < 0.5,
        "{strip:?}"
    );
    assert!(
        (square.size.width.as_f32() - 216.).abs() < 0.5
            && (square.size.height.as_f32() - 144.).abs() < 0.5
    );
    assert_eq!(
        (saved(&saver), status(&mut cx, &settings), look(&mut cx)),
        before,
        "opening it changes and saves nothing"
    );

    // The dot again closes it.
    click(&mut cx, handle, "appearance-accent-dot");
    assert_eq!(picked(&mut cx, &settings), None);
    assert!(!has(&mut cx, handle, "colour-picker"));

    // Another colour's dot moves it there. The panel covers the dots under its
    // own, so it moves up the page: the foreground's picker, then the
    // background's dot, then the accent's.
    click(&mut cx, handle, "appearance-foreground-dot");
    assert_eq!(
        picked(&mut cx, &settings).map(|(name, _)| name),
        Some("Foreground")
    );
    click(&mut cx, handle, "appearance-background-dot");
    assert_eq!(
        picked(&mut cx, &settings),
        Some(("Background", presets::palette(ThemePreset::Lulu, true).bg)),
        "the background's own colour"
    );
    click(&mut cx, handle, "appearance-accent-dot");
    assert_eq!(picked(&mut cx, &settings), Some(("Accent", given)));

    // A press anywhere else closes it, and keeps the colour.
    cx.update_window(handle.into(), |_, window, cx| {
        window.click("appearance-mode-note", cx);
    })
    .unwrap();
    frame(&mut cx, handle);
    assert_eq!(picked(&mut cx, &settings), None);
    assert!(!has(&mut cx, handle, "colour-picker"));
    assert_eq!(saved(&saver), before.0);
}

/// `esc` closes the picker first, with the colour kept, and gives the keyboard
/// back to the sheet so that the next `esc` is the sheet's.
pub(crate) fn esc_closes_the_picker_before_the_sheet(mut cx: HeadlessAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (handle, settings, saver) = open(&mut cx, dir.path());
    let before = (saved(&saver), look(&mut cx));
    click(&mut cx, handle, "appearance-accent-dot");
    assert!(picked(&mut cx, &settings).is_some());

    press(&mut cx, handle, "escape");
    frame(&mut cx, handle);
    assert_eq!(picked(&mut cx, &settings), None, "the picker went");
    assert!(has(&mut cx, handle, "appearance"), "the sheet is still up");
    assert_eq!((saved(&saver), look(&mut cx)), before, "the colour is kept");

    press(&mut cx, handle, "escape");
    frame(&mut cx, handle);
    assert!(
        !has(&mut cx, handle, "appearance"),
        "the next one is the sheet's"
    );
}

/// The picker is for the mode it opened on: when the mode changes it goes.
pub(crate) fn a_mode_change_closes_the_picker(mut cx: HeadlessAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (handle, settings, _) = open(&mut cx, dir.path());
    click(&mut cx, handle, "appearance-accent-dot");
    assert!(picked(&mut cx, &settings).is_some());

    cx.update(|cx| theme::set_dark(false, None, cx));
    frame(&mut cx, handle);
    frame(&mut cx, handle);
    assert_eq!(picked(&mut cx, &settings), None);
    assert!(!has(&mut cx, handle, "colour-picker"));

    // And it opens again, on light's colour.
    click(&mut cx, handle, "appearance-accent-dot");
    assert_eq!(
        picked(&mut cx, &settings),
        Some(("Accent", presets::palette(ThemePreset::Lulu, false).accent))
    );
}

/// A drag in the picker puts each colour in force in every window while the
/// pointer is down, and saves only when it is let go: the look, the tokens,
/// the hex box and the accent select all follow, the saved file does not. The
/// drag goes on outside the square, stopping at its edge; and a move that
/// reports no button down ends the drag, saving what it had.
pub(crate) fn a_drag_previews_live_and_saves_on_release(mut cx: HeadlessAppContext) {
    use lulu_app::theme::colour_model::Hsv;

    let dir = tempfile::tempdir().unwrap();
    let (handle, settings, saver) = open(&mut cx, dir.path());
    let given = given_accent(&mut cx, handle, &settings, "#3d59a1");
    let (before, tokens_before) = (saved(&saver), tokens(&mut cx));
    let said_before = status(&mut cx, &settings);

    click(&mut cx, handle, "appearance-accent-dot");
    let (_, square) = centre_of(&mut cx, handle, "colour-picker-square");
    let at = Hsv::of(given);

    // The press jumps, and puts the colour in force, unsaved.
    pointer(&mut cx, handle, on(square, 0.25, 0.5), FREE);
    pointer(&mut cx, handle, on(square, 0.25, 0.5), Pointer::Down);
    let first = picked_near(&mut cx, &settings, at.at_square(0.25, 0.5).hex());
    assert_eq!(accent_in_force(&mut cx), Some(first), "in force");
    assert_ne!(tokens(&mut cx).accent, tokens_before.accent, "and drawn");
    assert_eq!(saved(&saver), before, "not saved");
    assert_eq!(value_of(&mut cx, &settings, "a.accent"), first.to_string());
    assert_eq!(
        cx.update(|cx| settings.read(cx).accent_shown(cx)),
        Some("Custom")
    );
    assert_eq!(status(&mut cx, &settings), said_before);

    // It follows the pointer.
    pointer(&mut cx, handle, on(square, 0.75, 0.25), HELD);
    let second = picked_near(&mut cx, &settings, at.at_square(0.75, 0.25).hex());
    assert_ne!(second, first);
    assert_eq!(accent_in_force(&mut cx), Some(second));
    assert_eq!(saved(&saver), before, "still not saved");

    // And goes on outside the square, stopping at its edge.
    pointer(&mut cx, handle, on(square, -0.5, 1.7), HELD);
    assert_eq!(
        picked(&mut cx, &settings),
        Some(("Accent", at.at_square(0., 1.).hex())),
        "the bottom left corner"
    );
    pointer(&mut cx, handle, on(square, 1.6, -0.4), HELD);
    assert_eq!(
        picked(&mut cx, &settings),
        Some(("Accent", at.at_square(1., 0.).hex())),
        "the top right corner"
    );
    assert_eq!(saved(&saver), before, "still not saved");

    // Let go: saved, in dark mode only.
    pointer(&mut cx, handle, on(square, 0.5, 0.4), Pointer::Up);
    let last = picked_near(&mut cx, &settings, at.at_square(0.5, 0.4).hex());
    said(&mut cx, &settings, "Accent saved for dark mode.");
    let appearance = saved(&saver).expect("saved");
    assert_eq!(appearance.dark.accent, Some(last.to_string()));
    assert_eq!(appearance.light.accent, None, "light keeps its own");
    assert_eq!(accent_in_force(&mut cx), Some(last));

    // A move after it is nobody's.
    pointer(&mut cx, handle, on(square, 0.1, 0.1), HELD);
    assert_eq!(picked(&mut cx, &settings), Some(("Accent", last)));

    // A release that went unseen: the next move says no button is down, the
    // drag ends there with what it had, and is saved.
    pointer(&mut cx, handle, on(square, 0.2, 0.2), Pointer::Down);
    pointer(&mut cx, handle, on(square, 0.9, 0.9), HELD);
    let lost = picked_near(&mut cx, &settings, at.at_square(0.9, 0.9).hex());
    assert_eq!(accent_in_force(&mut cx), Some(lost));
    pointer(&mut cx, handle, on(square, 0.3, 0.3), FREE);
    assert_eq!(picked(&mut cx, &settings), Some(("Accent", lost)));
    wait_until(&mut cx, "the lost drag is saved", |_| {
        saved(&saver).and_then(|saved| saved.dark.accent) == Some(lost.to_string())
    });
    pointer(&mut cx, handle, on(square, 0.6, 0.6), HELD);
    assert_eq!(
        picked(&mut cx, &settings),
        Some(("Accent", lost)),
        "the drag is over"
    );
}

/// A press on the hue strip jumps the hue there and keeps the saturation and
/// value (the ring does not move); a press a few pixels outside either surface
/// still lands on it, and one that is closer to the other lands on the other.
pub(crate) fn a_press_on_the_strip_jumps_the_hue(mut cx: HeadlessAppContext) {
    use lulu_app::theme::colour_model::Hsv;

    let dir = tempfile::tempdir().unwrap();
    let (handle, settings, saver) = open(&mut cx, dir.path());
    let given = given_accent(&mut cx, handle, &settings, "#3d59a1");
    click(&mut cx, handle, "appearance-accent-dot");
    let (ring_before, _) = centre_of(&mut cx, handle, "colour-picker-ring");
    let (_, strip) = centre_of(&mut cx, handle, "colour-picker-hue");
    let (_, square) = centre_of(&mut cx, handle, "colour-picker-square");
    let at = Hsv::of(given);

    // A click in the middle of the strip: half way round, and saved.
    cx.update_window(handle.into(), |_, window, cx| {
        window.click_at(
            "colour-picker-hue",
            gpui_kit::point(gpui_kit::px(108.), gpui_kit::px(6.)),
            cx,
        );
    })
    .unwrap();
    frame(&mut cx, handle);
    let half = at.at_strip(0.5).hex();
    assert_eq!(picked(&mut cx, &settings), Some(("Accent", half)));
    said(&mut cx, &settings, "Accent saved for dark mode.");
    assert_eq!(
        saved(&saver).and_then(|saved| saved.dark.accent),
        Some(half.to_string())
    );
    let (ring, _) = centre_of(&mut cx, handle, "colour-picker-ring");
    assert!(
        (ring.x - ring_before.x).as_f32().abs() < 0.5
            && (ring.y - ring_before.y).as_f32().abs() < 0.5,
        "saturation and value stay: {ring_before:?} then {ring:?}"
    );
    let (handle_at, _) = centre_of(&mut cx, handle, "colour-picker-hue-handle");
    assert!(
        (handle_at.x - (strip.origin.x + strip.size.width * 0.5))
            .as_f32()
            .abs()
            < 0.5,
        "the hue handle is half way: {handle_at:?}"
    );

    let above = lower(on(strip, 1.0, 0.), -3.);
    // Three pixels above the strip is only the strip's reach, and the strip's
    // far end is the end of the hue.
    pointer(&mut cx, handle, above, FREE);
    pointer(&mut cx, handle, above, Pointer::Down);
    pointer(&mut cx, handle, above, Pointer::Up);
    assert_eq!(
        picked(&mut cx, &settings),
        Some(("Accent", at.at_strip(1.).hex()))
    );

    // Three pixels under the square is only the square's: the bottom edge.
    let under = lower(on(square, 0.5, 1.), 3.);
    pointer(&mut cx, handle, under, FREE);
    pointer(&mut cx, handle, under, Pointer::Down);
    pointer(&mut cx, handle, under, Pointer::Up);
    assert_eq!(
        picked(&mut cx, &settings),
        Some(("Accent", at.at_strip(1.).at_square(0.5, 1.).hex()))
    );

    // The two are 12 px apart, so half way across (6 px under the square, 6
    // over the strip) is where a press stops being the square's and is the
    // strip's: 5 px under the square is its, 7 px under it is the strip's.
    let gap = strip.origin.y - (square.origin.y + square.size.height);
    assert!(
        (gap.as_f32() - 12.).abs() < 0.5,
        "the test's premise: {gap:?}"
    );
    // The bottom edge of the square is black whatever the hue, so which
    // surface took the press is read from the handles: the ring moves along
    // the square's width, the hue handle along the strip's.
    let handles = |cx: &mut HeadlessAppContext| {
        let (ring, _) = centre_of(cx, handle, "colour-picker-ring");
        let (hue, _) = centre_of(cx, handle, "colour-picker-hue-handle");
        (ring.x.as_f32(), hue.x.as_f32())
    };
    let (ring_was, hue_was) = handles(&mut cx);
    let press = lower(on(square, 0.25, 1.), 5.);
    pointer(&mut cx, handle, press, FREE);
    pointer(&mut cx, handle, press, Pointer::Down);
    pointer(&mut cx, handle, press, Pointer::Up);
    let (ring, hue) = handles(&mut cx);
    assert!(
        (ring - (square.origin.x.as_f32() + 0.25 * 216.)).abs() < 1. && (hue - hue_was).abs() < 0.5,
        "5 px under the square is the square's: the ring {ring_was} to {ring}, the hue {hue_was} to {hue}"
    );
    let press = lower(on(square, 0.75, 1.), 7.);
    pointer(&mut cx, handle, press, FREE);
    pointer(&mut cx, handle, press, Pointer::Down);
    pointer(&mut cx, handle, press, Pointer::Up);
    let (ring_now, hue_now) = handles(&mut cx);
    assert!(
        (hue_now - (strip.origin.x.as_f32() + 0.75 * 216.)).abs() < 1.
            && (ring_now - ring).abs() < 0.5,
        "7 px under the square (5 over the strip) is the strip's: the ring {ring} to \
         {ring_now}, the hue {hue} to {hue_now}"
    );
}

/// A pick that the mode cannot draw as it is, because the text would not read,
/// is drawn stepped while it is dragged, and the field's dot shows the colour
/// drawn: the colour given stays the picker's, and the saved colour is the given one.
pub(crate) fn a_stepped_pick_is_drawn_stepped(mut cx: HeadlessAppContext) {
    use lulu_app::theme::colour_model::Hsv;

    let dir = tempfile::tempdir().unwrap();
    let (handle, settings, saver) = open(&mut cx, dir.path());
    click(&mut cx, handle, "appearance-accent-dot");
    let (_, square) = centre_of(&mut cx, handle, "colour-picker-square");
    let given = presets::palette(ThemePreset::Lulu, true).accent;
    assert!(!look(&mut cx).drawn(true).accent.stepped, "not before");

    // Nearly black: dark's own ground cannot be read against it.
    let dark = Hsv::of(given).at_square(0.5, 0.95).hex();
    pointer(&mut cx, handle, on(square, 0.5, 0.95), FREE);
    pointer(&mut cx, handle, on(square, 0.5, 0.95), Pointer::Down);
    let drawn = look(&mut cx).drawn(true).accent;
    assert!(drawn.stepped, "the pick is drawn as {}", drawn.colour);
    assert_ne!(drawn.colour, dark, "what is drawn is not what was given");
    assert_eq!(picked(&mut cx, &settings), Some(("Accent", dark)));
    assert_eq!(accent_in_force(&mut cx), Some(dark), "the look holds it");
    assert_eq!(saved(&saver), None);

    // And a pick that reads as it is says nothing of the sort.
    let bright = Hsv::of(given).at_square(0.5, 0.1).hex();
    pointer(&mut cx, handle, on(square, 0.5, 0.1), HELD);
    assert!(!look(&mut cx).drawn(true).accent.stepped);
    assert_eq!(picked(&mut cx, &settings), Some(("Accent", bright)));
    pointer(&mut cx, handle, on(square, 0.5, 0.1), Pointer::Up);
    said(&mut cx, &settings, "Accent saved for dark mode.");
}

/// `at`, `dy` pixels lower.
pub(super) fn lower(
    at: gpui_kit::Point<gpui_kit::Pixels>,
    dy: f32,
) -> gpui_kit::Point<gpui_kit::Pixels> {
    gpui_kit::point(at.x, at.y + gpui_kit::px(dy))
}

/// A colour changed from outside the picker (typed in the box) moves its
/// handles to it: a grey keeps the hue the strip was on, and the saturation
/// and value are where the colour is.
pub(crate) fn the_handles_follow_a_colour_typed_in_the_box(mut cx: HeadlessAppContext) {
    use lulu_app::theme::colour_model::Hsv;

    let dir = tempfile::tempdir().unwrap();
    let (handle, settings, _) = open(&mut cx, dir.path());
    click(&mut cx, handle, "appearance-accent-dot");
    let (_, square) = centre_of(&mut cx, handle, "colour-picker-square");
    let (_, strip) = centre_of(&mut cx, handle, "colour-picker-hue");

    type_into(&mut cx, handle, &settings, "a.accent", "#3d59a1");
    frame(&mut cx, handle);
    let typed = Hex::read("#3d59a1").unwrap();
    assert_eq!(picked(&mut cx, &settings), Some(("Accent", typed)));
    let at = Hsv::of(typed);
    let (ring, _) = centre_of(&mut cx, handle, "colour-picker-ring");
    assert!(
        (ring.x - on(square, at.saturation, 1. - at.value).x)
            .as_f32()
            .abs()
            < 1.
            && (ring.y - on(square, at.saturation, 1. - at.value).y)
                .as_f32()
                .abs()
                < 1.,
        "the ring follows: {ring:?}"
    );
    let (hue_before, _) = centre_of(&mut cx, handle, "colour-picker-hue-handle");
    assert!((hue_before.x - on(strip, at.hue, 0.).x).as_f32().abs() < 1.);

    // A grey has no hue: the strip's handle stays where it was.
    type_into(&mut cx, handle, &settings, "a.accent", "#808080");
    frame(&mut cx, handle);
    assert_eq!(
        picked(&mut cx, &settings),
        Some(("Accent", Hex::read("#808080").unwrap()))
    );
    let (hue_after, _) = centre_of(&mut cx, handle, "colour-picker-hue-handle");
    assert!(
        (hue_after.x - hue_before.x).as_f32().abs() < 0.5,
        "{hue_before:?} then {hue_after:?}"
    );
    assert!(has(&mut cx, handle, "colour-picker"), "and it stays open");
}

/// A pick that is in force and not saved yet (the pointer is still down) is
/// saved when the picker goes by `esc`, and when the sheet closes under it.
pub(crate) fn a_pick_in_force_is_saved_when_the_picker_or_the_sheet_goes(
    mut cx: HeadlessAppContext,
) {
    let dir = tempfile::tempdir().unwrap();
    let (handle, settings, saver) = open(&mut cx, dir.path());
    let given = given_accent(&mut cx, handle, &settings, "#3d59a1");
    let before = saved(&saver);

    click(&mut cx, handle, "appearance-accent-dot");
    let (_, square) = centre_of(&mut cx, handle, "colour-picker-square");
    pointer(&mut cx, handle, on(square, 0.3, 0.6), FREE);
    pointer(&mut cx, handle, on(square, 0.3, 0.6), Pointer::Down);
    let first = picked_near(
        &mut cx,
        &settings,
        theme::colour_model::Hsv::of(given)
            .at_square(0.3, 0.6)
            .hex(),
    );
    assert_eq!(saved(&saver), before, "in force, not saved");
    press(&mut cx, handle, "escape");
    frame(&mut cx, handle);
    assert_eq!(picked(&mut cx, &settings), None);
    said(&mut cx, &settings, "Accent saved for dark mode.");
    assert_eq!(
        saved(&saver).and_then(|saved| saved.dark.accent),
        Some(first.to_string())
    );
    // The pointer let go afterwards is nobody's.
    pointer(&mut cx, handle, on(square, 0.3, 0.6), Pointer::Up);

    // Again, and the sheet is closed with the pointer still down.
    click(&mut cx, handle, "appearance-accent-dot");
    let (_, square) = centre_of(&mut cx, handle, "colour-picker-square");
    pointer(&mut cx, handle, on(square, 0.8, 0.2), FREE);
    pointer(&mut cx, handle, on(square, 0.8, 0.2), Pointer::Down);
    let second = picked_near(
        &mut cx,
        &settings,
        theme::colour_model::Hsv::of(first)
            .at_square(0.8, 0.2)
            .hex(),
    );
    assert_ne!(second, first);
    assert_eq!(
        saved(&saver).and_then(|saved| saved.dark.accent),
        Some(first.to_string()),
        "the second is not saved yet"
    );
    chord(&mut cx, handle, "cmd-w");
    assert!(!has(&mut cx, handle, "appearance"), "the sheet closed");
    assert_eq!(
        saved(&saver).and_then(|saved| saved.dark.accent),
        Some(second.to_string()),
        "and took the pick with it"
    );
}
