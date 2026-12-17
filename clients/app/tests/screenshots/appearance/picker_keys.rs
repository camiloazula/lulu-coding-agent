//! The picker by keys and where it stops: the arrows, a background, its panel, its box.

use lulu_app::theme::colour_model::Hsv;

use super::*;

/// A key sent to the window by hand: down (held or not) or up, then a frame.
/// The support's `press` sends both at once, and a held key is down, down,
/// down, and up.
fn key_event(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    key: &str,
    held: Option<bool>,
) {
    use gpui_kit::{InputEvent as _, KeyDownEvent, KeyUpEvent, Keystroke};
    let keystroke = Keystroke::parse(key).unwrap();
    let event = match held {
        Some(is_held) => KeyDownEvent {
            keystroke,
            is_held,
            prefer_character_input: false,
        }
        .to_platform_input(),
        None => KeyUpEvent { keystroke }.to_platform_input(),
    };
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        window.dispatch_event(event, cx);
        window.render_frame(cx);
    })
    .unwrap();
}

/// Whether the element `id` has the keyboard.
fn has_keyboard(cx: &mut HeadlessAppContext, handle: WindowHandle<Root>, id: &'static str) -> bool {
    cx.update_window(handle.into(), |_, window, _| {
        window.find(id).focused() == Some(true)
    })
    .unwrap()
}

/// Wait until the accent saved for dark mode is `hex`.
fn saved_accent_is(cx: &mut HeadlessAppContext, saver: &Saver, hex: Hex) {
    wait_until(cx, &format!("{hex} is saved"), |_| {
        saved(saver).and_then(|saved| saved.dark.accent) == Some(hex.to_string())
    });
}

/// The arrows move the picker's colour: on the square a hundredth of
/// saturation or value, on the strip a degree, ten times that with `shift`;
/// each is put in force and saved when the key goes up, and a key held down
/// saves once, when it is let go. `tab` goes from the square to the strip;
/// `enter` closes the picker, saving what is in force.
pub(crate) fn the_arrows_move_the_picker_and_save_on_key_up(mut cx: HeadlessAppContext) {
    use lulu_app::theme::colour_model::Hsv;

    let dir = tempfile::tempdir().unwrap();
    let (handle, settings, saver) = open(&mut cx, dir.path());
    let given = given_accent(&mut cx, handle, &settings, "#3d59a1");
    click(&mut cx, handle, "appearance-accent-dot");
    assert!(has_keyboard(&mut cx, handle, "colour-picker-square"));
    let mut want = Hsv::of(given);

    // The square: a hundredth each way, ten with shift; a press is a key down
    // and a key up, and the colour is saved.
    for (key, ds, dv) in [
        ("right", 0.01, 0.),
        ("shift-up", 0., 0.1),
        ("down", 0., -0.01),
        ("shift-left", -0.1, 0.),
    ] {
        want = want.nudged(ds, dv, 0.);
        press(&mut cx, handle, key);
        let now = picked_near(&mut cx, &settings, want.hex());
        assert_eq!(accent_in_force(&mut cx), Some(now), "{key}: in force");
        saved_accent_is(&mut cx, &saver, now);
    }
    let (ring, _) = centre_of(&mut cx, handle, "colour-picker-ring");
    let (_, square) = centre_of(&mut cx, handle, "colour-picker-square");
    let at = on(square, want.saturation, 1. - want.value);
    assert!(
        (ring.x - at.x).as_f32().abs() < 1. && (ring.y - at.y).as_f32().abs() < 1.,
        "the ring follows the keys: {ring:?}, not {at:?}"
    );

    // A key held down: put in force each time, saved when it goes up, and
    // only then.
    let before = saved(&saver);
    key_event(&mut cx, handle, "right", Some(false));
    key_event(&mut cx, handle, "right", Some(true));
    key_event(&mut cx, handle, "right", Some(true));
    want = want.nudged(0.03, 0., 0.);
    let held = picked_near(&mut cx, &settings, want.hex());
    assert_eq!(accent_in_force(&mut cx), Some(held));
    assert_eq!(saved(&saver), before, "not saved while it is down");
    key_event(&mut cx, handle, "right", None);
    saved_accent_is(&mut cx, &saver, held);

    // `tab` takes the keyboard to the strip, and the arrows move the hue.
    press(&mut cx, handle, "tab");
    assert!(has_keyboard(&mut cx, handle, "colour-picker-hue"));
    assert!(!has_keyboard(&mut cx, handle, "colour-picker-square"));
    let (_, strip) = centre_of(&mut cx, handle, "colour-picker-hue");
    for (key, dh) in [("right", 1. / 360.), ("shift-left", -10. / 360.)] {
        want = want.nudged(0., 0., dh);
        press(&mut cx, handle, key);
        let now = picked_near(&mut cx, &settings, want.hex());
        saved_accent_is(&mut cx, &saver, now);
        let (hue, _) = centre_of(&mut cx, handle, "colour-picker-hue-handle");
        assert!(
            (hue.x - on(strip, want.hue, 0.).x).as_f32().abs() < 0.5,
            "{key}: the hue handle is at {hue:?}"
        );
    }

    // `enter` closes the picker with a key still down saved, and gives the
    // keyboard back to the sheet.
    key_event(&mut cx, handle, "left", Some(false));
    want = want.nudged(0., 0., -1. / 360.);
    let last = picked_near(&mut cx, &settings, want.hex());
    press(&mut cx, handle, "enter");
    assert_eq!(picked(&mut cx, &settings), None);
    assert!(!has(&mut cx, handle, "colour-picker"));
    saved_accent_is(&mut cx, &saver, last);
    assert!(has(&mut cx, handle, "appearance"), "the sheet is still up");
}

/// A background stops where its mode stops: the handle is drawn, and the look
/// put in force, at the nearest colour the mode serves, and the first time the
/// pointer asks for more the status line says why, in the words typing it
/// would get. The place the pointer asked for is kept while it is down, so a
/// hue that serves it again gives it back; when it is let go the colour is the
/// one shown, and saved. Light mode moves up and then left instead of down.
pub(crate) fn a_background_stops_where_its_mode_stops(mut cx: HeadlessAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (handle, settings, saver) = open(&mut cx, dir.path());
    click(&mut cx, handle, "appearance-background-dot");
    let (_, square) = centre_of(&mut cx, handle, "colour-picker-square");
    let (_, strip) = centre_of(&mut cx, handle, "colour-picker-hue");
    let picker = BackgroundPicker {
        handle,
        settings: &settings,
        saver: &saver,
        square,
        strip,
    };
    let shown = pressed_where_dark_mode_refuses(&mut cx, &picker);
    let greener = a_hue_too_light_in_reclamps_it(&mut cx, &picker, shown);
    let back = another_hue_starts_from_the_handle(&mut cx, &picker, shown, greener);
    let nudged = the_keys_start_from_the_handle(&mut cx, &picker, back);
    light_mode_refuses_black(&mut cx, &picker, nudged);
}

/// The Background picker open in a window: the window, its sheet and its
/// saver, and where the picker's square and hue strip were laid out.
struct BackgroundPicker<'a> {
    handle: WindowHandle<Root>,
    settings: &'a Entity<SettingsSheet>,
    saver: &'a Saver,
    square: gpui_kit::Bounds<gpui_kit::Pixels>,
    strip: gpui_kit::Bounds<gpui_kit::Pixels>,
}

/// What the status line says when the background asked for is one the mode
/// (`dark` or not) cannot have.
fn refused(dark: bool) -> (Tone, String) {
    (Tone::Err, Refusal::Background { dark }.to_string())
}

/// The background the look in force has for the mode (`dark` or not).
fn background_in_force(cx: &mut HeadlessAppContext, dark: bool) -> Option<Hex> {
    look(cx).adjustment(dark).background
}

/// The picker's ring is where `at` is on its `square`.
fn ring_is_at(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    square: gpui_kit::Bounds<gpui_kit::Pixels>,
    at: Hsv,
) {
    let (ring, _) = centre_of(cx, handle, "colour-picker-ring");
    let want = on(square, at.saturation, 1. - at.value);
    assert!(
        (ring.x - want.x).as_f32().abs() < 1. && (ring.y - want.y).as_f32().abs() < 1.,
        "the ring is at {ring:?}, not {want:?}"
    );
}

/// Pressed where white would be the ground: dark mode cannot have it, so
/// the nearest colour it serves is shown and put in force, and the status
/// line says why; where it is served again the handle is at the pointer;
/// let go in the refused part, the colour shown is saved and held. Gives
/// that colour.
fn pressed_where_dark_mode_refuses(
    cx: &mut HeadlessAppContext,
    picker: &BackgroundPicker<'_>,
) -> Hex {
    let own = presets::palette(ThemePreset::Lulu, true).bg;
    let start = Hsv::of(own);
    let said_before = status(cx, picker.settings);
    let before = saved(picker.saver);

    let asked = start.at_square(0.5, 0.);
    assert!(!derive::serves(asked.hex(), true), "the test's premise");
    let served = asked.served(true);
    pointer(cx, picker.handle, on(picker.square, 0.5, 0.), FREE);
    pointer(cx, picker.handle, on(picker.square, 0.5, 0.), Pointer::Down);
    let shown = picked_as_near(cx, picker.settings, "Background", served.hex());
    assert!(derive::serves(shown, true));
    assert_ne!(shown, asked.hex(), "not what was asked");
    assert_eq!(background_in_force(cx, true), Some(shown), "in force");
    assert_eq!(status(cx, picker.settings), Some(refused(true)));
    assert_ne!(status(cx, picker.settings), said_before);
    assert_eq!(saved(picker.saver), before, "not saved yet");
    ring_is_at(cx, picker.handle, picker.square, served);

    // Where it is served again, the handle is at the pointer.
    pointer(cx, picker.handle, on(picker.square, 0.5, 0.9), HELD);
    let low = start.at_square(0.5, 0.9);
    assert!(derive::serves(low.hex(), true), "the test's premise");
    picked_as_near(cx, picker.settings, "Background", low.hex());
    ring_is_at(cx, picker.handle, picker.square, low);

    // Let go in the refused part: saved as the colour shown, and the picker
    // holds that colour.
    pointer(cx, picker.handle, on(picker.square, 0.5, 0.), Pointer::Up);
    said(cx, picker.settings, "Background saved for dark mode.");
    assert_eq!(
        saved(picker.saver).and_then(|saved| saved.dark.background),
        Some(shown.to_string())
    );
    assert_eq!(picked(cx, picker.settings), Some(("Background", shown)));
    assert_eq!(
        saved(picker.saver).and_then(|saved| saved.dark.accent),
        None,
        "only the background was saved"
    );
    shown
}

/// A hue the colour is too light in re-clamps it, and the hue it was served
/// in gives it back while the pointer is down.
fn a_hue_too_light_in_reclamps_it(
    cx: &mut HeadlessAppContext,
    picker: &BackgroundPicker<'_>,
    shown: Hex,
) -> Hex {
    let held = Hsv::of(shown);
    let green = Hsv {
        hue: 1. / 3.,
        ..held
    };
    assert!(!derive::serves(green.hex(), true), "the test's premise");
    let green_at =
        (picker.strip.size.width * green.hue).as_f32() / picker.strip.size.width.as_f32();
    pointer(cx, picker.handle, on(picker.strip, green_at, 0.5), FREE);
    pointer(
        cx,
        picker.handle,
        on(picker.strip, green_at, 0.5),
        Pointer::Down,
    );
    let greener = picked_as_near(cx, picker.settings, "Background", green.served(true).hex());
    assert!(derive::serves(greener, true));
    assert!(
        Hsv::of(greener).value < held.value,
        "darker: {greener} for {shown}"
    );
    assert_eq!(status(cx, picker.settings), Some(refused(true)));
    assert_eq!(background_in_force(cx, true), Some(greener));
    pointer(cx, picker.handle, on(picker.strip, held.hue, 0.5), HELD);
    picked_as_near(cx, picker.settings, "Background", shown);
    assert_eq!(background_in_force(cx, true), Some(shown), "given back");
    pointer(cx, picker.handle, on(picker.strip, green_at, 0.5), HELD);
    pointer(
        cx,
        picker.handle,
        on(picker.strip, green_at, 0.5),
        Pointer::Up,
    );
    wait_until(cx, "the darker one is saved", |_| {
        saved(picker.saver).and_then(|saved| saved.dark.background) == Some(greener.to_string())
    });
    assert_eq!(picked(cx, picker.settings), Some(("Background", greener)));
    greener
}

/// The colour let go is where the handle is: another hue starts from there,
/// not from where the pointer had been.
fn another_hue_starts_from_the_handle(
    cx: &mut HeadlessAppContext,
    picker: &BackgroundPicker<'_>,
    shown: Hex,
    greener: Hex,
) -> Hex {
    let held = Hsv::of(shown);
    let from = Hsv::of(greener);
    pointer(cx, picker.handle, on(picker.strip, held.hue, 0.5), FREE);
    pointer(
        cx,
        picker.handle,
        on(picker.strip, held.hue, 0.5),
        Pointer::Down,
    );
    let back = picked_as_near(
        cx,
        picker.settings,
        "Background",
        Hsv {
            hue: held.hue,
            ..from
        }
        .hex(),
    );
    pointer(
        cx,
        picker.handle,
        on(picker.strip, held.hue, 0.5),
        Pointer::Up,
    );
    wait_until(cx, "the first hue is saved again", |_| {
        saved(picker.saver).and_then(|saved| saved.dark.background) == Some(back.to_string())
    });
    back
}

/// The keys start from the handle too: three presses up against the edge
/// move nothing, and one down moves it at once.
fn the_keys_start_from_the_handle(
    cx: &mut HeadlessAppContext,
    picker: &BackgroundPicker<'_>,
    back: Hex,
) -> Hex {
    pointer(cx, picker.handle, on(picker.square, 0.5, 0.), FREE);
    pointer(cx, picker.handle, on(picker.square, 0.5, 0.), Pointer::Down);
    pointer(cx, picker.handle, on(picker.square, 0.5, 0.), Pointer::Up);
    let edge = Hsv::of(back).at_square(0.5, 0.).served(true);
    let at_edge = picked_as_near(cx, picker.settings, "Background", edge.hex());
    for _ in 0..3 {
        press(cx, picker.handle, "up");
    }
    assert_eq!(picked(cx, picker.settings), Some(("Background", at_edge)));
    assert_eq!(status(cx, picker.settings), Some(refused(true)));
    press(cx, picker.handle, "down");
    let nudged = picked_as_near(
        cx,
        picker.settings,
        "Background",
        Hsv {
            value: edge.value - 0.01,
            ..edge
        }
        .hex(),
    );
    assert_ne!(nudged, at_edge);
    wait_until(cx, "the nudged one is saved", |_| {
        saved(picker.saver).and_then(|saved| saved.dark.background) == Some(nudged.to_string())
    });
    nudged
}

/// Light mode: black is refused, and the nearest ground is lighter.
fn light_mode_refuses_black(
    cx: &mut HeadlessAppContext,
    picker: &BackgroundPicker<'_>,
    nudged: Hex,
) {
    cx.update(|cx| theme::set_dark(false, None, cx));
    frame(cx, picker.handle);
    frame(cx, picker.handle);
    assert_eq!(
        picked(cx, picker.settings),
        None,
        "the mode change closed it"
    );
    click(cx, picker.handle, "appearance-background-dot");
    let (_, square) = centre_of(cx, picker.handle, "colour-picker-square");
    let own = presets::palette(ThemePreset::Lulu, false).bg;
    let asked = Hsv::of(own).at_square(0.3, 1.);
    assert!(!derive::serves(asked.hex(), false), "the test's premise");
    let served = asked.served(false);
    pointer(cx, picker.handle, on(square, 0.3, 1.), FREE);
    pointer(cx, picker.handle, on(square, 0.3, 1.), Pointer::Down);
    let shown = picked_as_near(cx, picker.settings, "Background", served.hex());
    assert!(derive::serves(shown, false));
    assert_eq!(background_in_force(cx, false), Some(shown));
    assert_eq!(status(cx, picker.settings), Some(refused(false)));
    ring_is_at(cx, picker.handle, square, served);
    pointer(cx, picker.handle, on(square, 0.3, 1.), Pointer::Up);
    wait_until(cx, "the light one is saved", |_| {
        saved(picker.saver).and_then(|saved| saved.light.background) == Some(shown.to_string())
    });
    assert_eq!(
        saved(picker.saver).and_then(|saved| saved.dark.background),
        Some(nudged.to_string()),
        "dark keeps its own"
    );
}

/// Where the window has no room for the panel under a pill it hangs over it,
/// 4 px above, and never covers the pill. At the smallest window (1100 × 640)
/// the Foreground picker goes up, and the Background's, with 206 px under its
/// pill, stays under; 40 px lower (the window is that much shorter than it may
/// be) the Background's goes up too. The Accent's is under at both. Each is
/// wholly inside the window with its right edge on the pill's, and the dot
/// again closes it, over or under.
pub(crate) fn the_panel_hangs_over_its_pill_where_the_window_has_no_room_under(
    mut cx: HeadlessAppContext,
) {
    let width = 1100.;
    let dir = tempfile::tempdir().unwrap();
    let (handle, settings, _) = open(&mut cx, dir.path());
    for (height, goes_up) in [(640., [false, false, true]), (600., [false, true, true])] {
        cx.update_window(handle.into(), |_, window, cx| {
            window.resize(gpui_kit::size(gpui_kit::px(width), gpui_kit::px(height)));
            window.bounds_changed(cx);
        })
        .unwrap();
        frame(&mut cx, handle);
        frame(&mut cx, handle);
        for (name, dot, field, goes_up) in [
            ("Accent", "appearance-accent-dot", "Accent-box", goes_up[0]),
            (
                "Background",
                "appearance-background-dot",
                "Background-box",
                goes_up[1],
            ),
            (
                "Foreground",
                "appearance-foreground-dot",
                "Foreground-box",
                goes_up[2],
            ),
        ] {
            let what = format!("{name} at {width} × {height}");
            click(&mut cx, handle, dot);
            assert_eq!(picked(&mut cx, &settings).map(|(name, _)| name), Some(name));
            let (_, dot_at) = centre_of(&mut cx, handle, dot);
            let (_, box_at) = centre_of(&mut cx, handle, field);
            let (_, panel) = centre_of(&mut cx, handle, "colour-picker");
            let room_under = height - dot_at.bottom().as_f32().max(box_at.bottom().as_f32());
            assert_eq!(
                room_under < PANEL_HEIGHT + 4.,
                goes_up,
                "the test's premise for {what}: {room_under} px under its pill"
            );
            assert!(
                panel.left().as_f32() >= 0.
                    && panel.top().as_f32() >= 0.
                    && panel.right().as_f32() <= width
                    && panel.bottom().as_f32() <= height,
                "{what}: the panel is inside the window: {panel:?}"
            );
            if goes_up {
                assert!(
                    panel.bottom() <= dot_at.top().min(box_at.top()),
                    "{what}: over the pill, not on it: {panel:?} over {dot_at:?} and {box_at:?}"
                );
            } else {
                assert!(
                    panel.top() >= dot_at.bottom().max(box_at.bottom()),
                    "{what}: under the pill, not on it: {panel:?} under {dot_at:?} and {box_at:?}"
                );
            }
            // The pill ends 13 px after its box: 12 px of padding and the border.
            let beyond = (panel.right() - box_at.right()).as_f32();
            assert!(
                (beyond - 13.).abs() < 0.5,
                "{what}: its right edge is on the pill's: {panel:?}, {box_at:?}"
            );
            click(&mut cx, handle, dot);
            assert_eq!(
                picked(&mut cx, &settings),
                None,
                "{what}: the dot closes it"
            );
            assert!(!has(&mut cx, handle, "colour-picker"));
        }
    }
}

/// A pick that is in force and not saved (a key still down) is saved when
/// another colour's dot moves the picker to that colour: the picker it moves
/// from is closed, not dropped.
pub(crate) fn moving_the_picker_saves_the_pick_in_force(mut cx: HeadlessAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (handle, settings, saver) = open(&mut cx, dir.path());
    let foreground_saved = |saver: &Saver| saved(saver).and_then(|saved| saved.dark.foreground);

    click(&mut cx, handle, "appearance-foreground-dot");
    assert!(has_keyboard(&mut cx, handle, "colour-picker-square"));
    key_event(&mut cx, handle, "down", Some(false));
    let (_, held) = picked(&mut cx, &settings).expect("open");
    assert_eq!(
        look(&mut cx).adjustment(true).foreground,
        Some(held),
        "the pick is in force"
    );
    assert_eq!(
        foreground_saved(&saver),
        None,
        "and not saved: the key is down"
    );

    // The accent's dot is above the foreground's panel.
    click(&mut cx, handle, "appearance-accent-dot");
    assert_eq!(
        picked(&mut cx, &settings).map(|(name, _)| name),
        Some("Accent"),
        "the picker moved"
    );
    said(&mut cx, &settings, "Foreground saved for dark mode.");
    assert_eq!(foreground_saved(&saver), Some(held.to_string()));
    assert_eq!(look(&mut cx).adjustment(true).foreground, Some(held));
}

/// A press in the box of the colour the picker is open on is the box's, not a
/// press outside the picker: the picker stays, the box has the keyboard, and a
/// colour typed there moves the handles to it. A press in another colour's box
/// is outside, and closes it.
pub(crate) fn a_press_in_its_own_box_keeps_the_picker_open(mut cx: HeadlessAppContext) {
    use lulu_app::theme::colour_model::Hsv;

    let dir = tempfile::tempdir().unwrap();
    let (handle, settings, _) = open(&mut cx, dir.path());
    click(&mut cx, handle, "appearance-accent-dot");
    let (_, square) = centre_of(&mut cx, handle, "colour-picker-square");

    click(&mut cx, handle, "Accent-box");
    assert!(
        picked(&mut cx, &settings).is_some(),
        "a press in its own box left it open"
    );
    assert!(has(&mut cx, handle, "colour-picker"));
    cx.update_window(handle.into(), |_, window, cx| {
        assert!(
            settings.read(cx).editing(window, cx),
            "the box has the keyboard"
        );
    })
    .unwrap();

    // Typing there: the handles follow the colour once it is taken.
    let input = cx
        .update(|cx| settings.read(cx).input_of("a.accent"))
        .expect("the box is drawn");
    cx.update_window(handle.into(), |_, window, cx| {
        input.update(cx, |state, cx| state.set_value("", window, cx));
        window.input("#3d59a1", cx);
        window.press("enter", cx);
    })
    .unwrap();
    frame(&mut cx, handle);
    let typed = Hex::read("#3d59a1").unwrap();
    assert_eq!(picked(&mut cx, &settings), Some(("Accent", typed)));
    assert!(has(&mut cx, handle, "colour-picker"), "and it stays open");
    let at = Hsv::of(typed);
    let (ring, _) = centre_of(&mut cx, handle, "colour-picker-ring");
    let want = on(square, at.saturation, 1. - at.value);
    assert!(
        (ring.x - want.x).as_f32().abs() < 1. && (ring.y - want.y).as_f32().abs() < 1.,
        "the ring follows what was typed: {ring:?}, not {want:?}"
    );

    // Another colour's box is outside it.
    click(&mut cx, handle, "appearance-accent-dot");
    assert_eq!(picked(&mut cx, &settings), None);
    click(&mut cx, handle, "appearance-foreground-dot");
    assert!(picked(&mut cx, &settings).is_some());
    click(&mut cx, handle, "Accent-box");
    assert_eq!(
        picked(&mut cx, &settings),
        None,
        "a press in another colour's box closed it"
    );
}
