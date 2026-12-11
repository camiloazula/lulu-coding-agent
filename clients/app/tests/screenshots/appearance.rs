//! Settings › Appearance (`app.md` §10): the colour mode as three pictures,
//! a preset with its adjustments, a colour typed for the mode on show, the
//! theme copied and imported, the font; and the page's boards.
#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]

use crate::Settle as _;
use std::path::Path;
use std::sync::Arc;

use agent::config::{AppearanceSettings, ThemeChoice, ThemePreset};
use gpui_kit::component::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{ClipboardItem, Entity, HeadlessAppContext, WindowHandle};
use lulu_app::sections::Section;
use lulu_app::settings::Saver;
use lulu_app::theme::{
    self, derive, presets, space, Font, Hex, Look, Refusal, Slot, TextSize, Tokens,
};
use lulu_app::views::settings::kit::Tone;
use lulu_app::views::settings::{SettingsSheet, Show};

use super::boards::{read, read_end, rows_of, text, Beat};
use super::settings::{
    backend, board_config, frame, open_settings, press, save, type_into, wait_until,
};
use super::{golden, markdown};

/// The page, opened over the board's providers.
fn open(
    cx: &mut HeadlessAppContext,
    dir: &Path,
) -> (WindowHandle<Root>, Entity<SettingsSheet>, Arc<Saver>) {
    let (backend, saver) = backend(&board_config(), dir);
    let (handle, settings) = open_settings(cx, backend, Show::section(Section::Appearance));
    frame(cx, handle);
    (handle, settings, saver)
}

fn click(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    id: impl Into<gpui_kit::ElementId>,
) {
    let id = id.into();
    cx.update_window(handle.into(), |_, window, cx| window.click(id, cx))
        .unwrap();
    frame(cx, handle);
}

/// Open the select `id` and take its `n`th item after the chosen one.
fn choose(cx: &mut HeadlessAppContext, handle: WindowHandle<Root>, id: &'static str, n: usize) {
    click(cx, handle, id);
    for _ in 0..n {
        press(cx, handle, "down");
    }
    press(cx, handle, "enter");
    frame(cx, handle);
    frame(cx, handle);
}

fn status(cx: &mut HeadlessAppContext, settings: &Entity<SettingsSheet>) -> Option<(Tone, String)> {
    cx.update(|cx| settings.read(cx).status().cloned())
}

/// Wait for the sheet to say `words` (a save says it when the file is written).
fn said(cx: &mut HeadlessAppContext, settings: &Entity<SettingsSheet>, words: &str) {
    wait_until(cx, words, |cx| {
        status(cx, settings).is_some_and(|(_, said)| said == words)
    });
}

fn look(cx: &mut HeadlessAppContext) -> Look {
    cx.update(|cx| theme::look(cx).clone())
}

fn tokens(cx: &mut HeadlessAppContext) -> Tokens {
    cx.update(|cx| *theme::tokens(cx))
}

fn saved(saver: &Saver) -> Option<AppearanceSettings> {
    saver.config().app.appearance
}

fn value_of(cx: &mut HeadlessAppContext, settings: &Entity<SettingsSheet>, id: &str) -> String {
    cx.update(|cx| {
        settings
            .read(cx)
            .input_of(id)
            .expect("the box is drawn")
            .read(cx)
            .value()
            .to_string()
    })
}

fn has(cx: &mut HeadlessAppContext, handle: WindowHandle<Root>, id: &'static str) -> bool {
    cx.update_window(handle.into(), |_, window, _| window.try_find(id).is_some())
        .unwrap()
}

/// The colour mode is three pictures, in the row's control: each is named for
/// its mode (that name is its tooltip and its accessibility label), says
/// whether it is chosen, and a click saves `ui.theme` and puts the mode in
/// force at once.
pub(crate) fn the_colour_mode_is_three_pictures(mut cx: HeadlessAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (handle, _, saver) = open(&mut cx, dir.path());
    let picture = |cx: &mut HeadlessAppContext, at: usize| {
        cx.update_window(handle.into(), |_, window, _| {
            let found = window.find(("colour-mode", at));
            (
                found.label().map(ToString::to_string),
                found.value().map(ToString::to_string),
                found.bounds().size,
            )
        })
        .unwrap()
    };
    for (at, name) in ["System", "Light", "Dark"].into_iter().enumerate() {
        let (label, value, size) = picture(&mut cx, at);
        assert_eq!(label.as_deref(), Some(name));
        assert_eq!(
            value.as_deref(),
            Some(if at == 0 { "chosen" } else { "not chosen" }),
            "{name}: nothing is saved, so `auto` is chosen"
        );
        // 88 × 56 inside a 2 px gap and a 2 px ring.
        assert!(
            (size.width.as_f32() - 96.).abs() < 0.5 && (size.height.as_f32() - 64.).abs() < 0.5,
            "{name} is {size:?}"
        );
    }
    for (at, choice, dark) in [
        (1, ThemeChoice::Light, false),
        (2, ThemeChoice::Dark, true),
        (0, ThemeChoice::Auto, true),
    ] {
        click(&mut cx, handle, ("colour-mode", at));
        assert_eq!(saver.config().ui.theme, Some(choice));
        if choice != ThemeChoice::Auto {
            assert_eq!(
                tokens(&mut cx),
                presets::tokens(ThemePreset::Lulu, dark),
                "{choice:?} is in force at once"
            );
        }
        for other in 0..3 {
            let (_, value, _) = picture(&mut cx, other);
            assert_eq!(
                value.as_deref(),
                Some(if other == at { "chosen" } else { "not chosen" }),
                "{choice:?}, picture {other}"
            );
        }
    }
}

/// A preset is chosen in its select, applied to the window and saved as
/// `app.appearance.preset`; the accent select takes its accents; an accent
/// named there sets both modes; choosing another preset clears what was
/// adjusted and says so, and Reset puts the preset's colours back, and shows
/// only while something is adjusted.
pub(crate) fn a_preset_applies_and_is_saved(mut cx: HeadlessAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (handle, settings, saver) = open(&mut cx, dir.path());
    assert!(
        !has(&mut cx, handle, "appearance-reset"),
        "nothing to put back"
    );
    assert_eq!(saved(&saver), None, "the default look is not written");

    choose(&mut cx, handle, "appearance-preset", 1);
    assert_eq!(
        saved(&saver),
        Some(AppearanceSettings {
            preset: Some(ThemePreset::TokyoNight),
            ..AppearanceSettings::default()
        })
    );
    assert_eq!(look(&mut cx).preset(), ThemePreset::TokyoNight);
    assert_eq!(
        tokens(&mut cx),
        presets::tokens(ThemePreset::TokyoNight, true)
    );
    said(&mut cx, &settings, "Theme: Tokyo Night.");

    // Its accents: Blue is its own, Purple the next, in both modes.
    choose(&mut cx, handle, "appearance-accent-select", 1);
    let purple = presets::accents(ThemePreset::TokyoNight)[1];
    let appearance = saved(&saver).expect("an accent was saved");
    assert_eq!(appearance.dark.accent, Some(purple.dark.to_string()));
    assert_eq!(appearance.light.accent, Some(purple.light.to_string()));
    assert_eq!(
        tokens(&mut cx).accent.to_rgb(),
        purple.dark.colour().to_rgb()
    );
    assert!(
        has(&mut cx, handle, "appearance-reset"),
        "an accent is an adjustment"
    );

    // `Custom` is the last item, and gives the accent box the keyboard.
    let items = presets::accents(ThemePreset::TokyoNight).len();
    choose(&mut cx, handle, "appearance-accent-select", items - 1);
    cx.update_window(handle.into(), |_, window, cx| {
        assert!(
            settings.read(cx).editing(window, cx),
            "the box has the keyboard"
        );
    })
    .unwrap();
    assert_eq!(
        saved(&saver).expect("still saved").dark.accent,
        Some(purple.dark.to_string()),
        "choosing Custom changes no colour"
    );
    press(&mut cx, handle, "escape");

    // Another preset starts over, and says what it cleared.
    choose(&mut cx, handle, "appearance-preset", 1);
    assert_eq!(
        saved(&saver),
        Some(AppearanceSettings {
            preset: Some(ThemePreset::Catppuccin),
            ..AppearanceSettings::default()
        })
    );
    said(&mut cx, &settings, "Your colour adjustments were cleared.");
    assert!(!has(&mut cx, handle, "appearance-reset"));

    // Reset puts the colours back and keeps the font.
    cx.update_window(handle.into(), |_, window, cx| {
        settings.update(cx, |_, cx| {
            let adjusted = theme::look(cx)
                .clone()
                .with_font(Font::System)
                .with_accent(true, Some(Hex::read("#3d59a1").unwrap()));
            theme::apply(adjusted, Some(window), cx);
        });
    })
    .unwrap();
    frame(&mut cx, handle);
    click(&mut cx, handle, "appearance-reset");
    let reset = look(&mut cx);
    assert_eq!(
        reset,
        Look::of(ThemePreset::Catppuccin).with_font(Font::System)
    );
    assert_eq!(
        saved(&saver)
            .expect("the preset and the font")
            .font
            .as_deref(),
        Some("system")
    );
    said(&mut cx, &settings, "Catppuccin's colours are back.");
    assert!(!has(&mut cx, handle, "appearance-reset"));
}

/// A colour typed is for the mode on show: `#3D59A1` is saved as `#3d59a1`
/// for dark and light keeps its own; the accent drawn is stepped to read, and
/// its dot shows the colour drawn; text that is not a colour is refused with the box
/// showing the saved colour again; empty clears. In light mode `#abc` is
/// `#aabbcc`, and dark is untouched.
pub(crate) fn a_colour_is_typed_for_the_mode_on_show(mut cx: HeadlessAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (handle, settings, saver) = open(&mut cx, dir.path());
    assert_eq!(value_of(&mut cx, &settings, "a.accent"), "#ff7033");

    type_into(&mut cx, handle, &settings, "a.accent", "#3D59A1");
    frame(&mut cx, handle);
    let appearance = saved(&saver).expect("saved");
    assert_eq!(appearance.dark.accent.as_deref(), Some("#3d59a1"));
    assert_eq!(appearance.light.accent, None, "light keeps its own");
    assert_eq!(value_of(&mut cx, &settings, "a.accent"), "#3d59a1");
    let now = tokens(&mut cx);
    assert!(
        derive::contrast(now.accent, now.bg) >= 4.5
            && derive::contrast(now.accent, now.surface) >= 4.5,
        "drawn at 4.5:1 or more on both grounds"
    );
    assert!(
        look(&mut cx).drawn(true).accent.stepped,
        "and the accent is drawn stepped"
    );

    // Not a colour: refused in the status line, the box goes back.
    type_into(&mut cx, handle, &settings, "a.accent", "blue");
    frame(&mut cx, handle);
    assert_eq!(
        status(&mut cx, &settings),
        Some((
            Tone::Err,
            Refusal::NotAColour("blue".to_string()).to_string()
        ))
    );
    assert_eq!(value_of(&mut cx, &settings, "a.accent"), "#3d59a1");
    assert_eq!(
        saved(&saver).expect("unchanged").dark.accent.as_deref(),
        Some("#3d59a1")
    );

    // Foreground and background are boxes of the same kind.
    type_into(&mut cx, handle, &settings, "a.foreground", "#ffeedd");
    frame(&mut cx, handle);
    assert_eq!(
        saved(&saver).expect("saved").dark.foreground.as_deref(),
        Some("#ffeedd")
    );
    type_into(&mut cx, handle, &settings, "a.foreground", "");
    frame(&mut cx, handle);
    assert_eq!(
        saved(&saver).expect("saved").dark.foreground,
        None,
        "empty clears"
    );
    assert_eq!(value_of(&mut cx, &settings, "a.foreground"), "#e3e4e6");

    // Light mode: its own colours, and short forms.
    cx.update(|cx| theme::set_dark(false, None, cx));
    frame(&mut cx, handle);
    frame(&mut cx, handle);
    assert_eq!(
        value_of(&mut cx, &settings, "a.accent"),
        "#b63c0a",
        "light's own"
    );
    type_into(&mut cx, handle, &settings, "a.accent", "#abc");
    frame(&mut cx, handle);
    let appearance = saved(&saver).expect("saved");
    assert_eq!(appearance.light.accent.as_deref(), Some("#aabbcc"));
    assert_eq!(
        appearance.dark.accent.as_deref(),
        Some("#3d59a1"),
        "dark is untouched"
    );

    // Empty clears the mode on show only.
    type_into(&mut cx, handle, &settings, "a.accent", "");
    frame(&mut cx, handle);
    let appearance = saved(&saver).expect("saved");
    assert_eq!(appearance.light.accent, None);
    assert_eq!(appearance.dark.accent.as_deref(), Some("#3d59a1"));
}

/// A background the mode cannot serve (no text reaches 7:1 on it) is the one
/// colour refused: its words are the status line's, nothing is saved or
/// applied, and the box shows the saved colour again; the other side takes
/// it.
pub(crate) fn a_background_on_the_wrong_side_is_refused(mut cx: HeadlessAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (handle, settings, saver) = open(&mut cx, dir.path());
    let before = tokens(&mut cx);

    type_into(&mut cx, handle, &settings, "a.background", "#ffffff");
    frame(&mut cx, handle);
    assert_eq!(
        status(&mut cx, &settings),
        Some((Tone::Err, Refusal::Background { dark: true }.to_string()))
    );
    assert_eq!(saved(&saver), None);
    assert_eq!(tokens(&mut cx), before, "nothing was applied");
    assert_eq!(value_of(&mut cx, &settings, "a.background"), "#161719");

    // The same colour is fine in light mode.
    cx.update(|cx| theme::set_dark(false, None, cx));
    frame(&mut cx, handle);
    frame(&mut cx, handle);
    type_into(&mut cx, handle, &settings, "a.background", "#ffffff");
    frame(&mut cx, handle);
    let appearance = saved(&saver).expect("saved");
    assert_eq!(appearance.light.background.as_deref(), Some("#ffffff"));
    assert_eq!(appearance.dark.background, None);
    assert_eq!(
        tokens(&mut cx).bg.to_rgb(),
        Hex::read("#ffffff").unwrap().colour().to_rgb()
    );

    // And a dark one is refused there, in its own words.
    type_into(&mut cx, handle, &settings, "a.background", "#000000");
    frame(&mut cx, handle);
    assert_eq!(
        status(&mut cx, &settings),
        Some((Tone::Err, Refusal::Background { dark: false }.to_string()))
    );
    assert_eq!(value_of(&mut cx, &settings, "a.background"), "#ffffff");
}

/// Copy puts one line on the clipboard; Import takes the look a line holds
/// (a font not installed here leaves the font in use and says so), and a line
/// that is no theme changes nothing and says why.
pub(crate) fn a_theme_is_copied_and_imported(mut cx: HeadlessAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (handle, settings, saver) = open(&mut cx, dir.path());
    let clipboard = |cx: &mut HeadlessAppContext| {
        cx.update(|cx| cx.read_from_clipboard().and_then(|item| item.text()))
    };
    let put = |cx: &mut HeadlessAppContext, text: &str| {
        let text = text.to_string();
        cx.update(|cx| cx.write_to_clipboard(ClipboardItem::new_string(text)));
    };

    cx.update_window(handle.into(), |_, window, cx| {
        let look = Look::of(ThemePreset::TokyoNight)
            .with_accent(true, Some(Hex::read("#3d59a1").unwrap()));
        theme::apply(look, Some(window), cx);
    })
    .unwrap();
    frame(&mut cx, handle);
    let copied = look(&mut cx);
    click(&mut cx, handle, "appearance-copy");
    assert_eq!(clipboard(&mut cx), Some(copied.share()));
    assert_eq!(
        status(&mut cx, &settings),
        Some((Tone::Muted, "Theme copied.".to_string()))
    );

    // A line from another machine: Catppuccin, an accent, a font it lacks.
    let line = Look::of(ThemePreset::Catppuccin)
        .with_accent(false, Some(Hex::read("#123456").unwrap()))
        .share()
        .replace(
            "{\"preset\"",
            "{\"font\":\"No Such Face Installed\",\"preset\"",
        );
    put(&mut cx, &line);
    click(&mut cx, handle, "appearance-import");
    let (expected, missing) = Look::from_share(&line, &Look::default(), |_| false).unwrap();
    assert_eq!(missing.as_deref(), Some("No Such Face Installed"));
    assert_eq!(look(&mut cx), expected);
    assert_eq!(saved(&saver), expected.settings());
    assert_eq!(look(&mut cx).font(), &Font::Inter, "the font in use stays");
    wait_until(&mut cx, "the import to be said", |cx| {
        status(cx, &settings).is_some_and(|(_, said)| said.starts_with("Theme imported"))
    });
    let (tone, said) = status(&mut cx, &settings).expect("it says what it took");
    assert_eq!(tone, Tone::Muted);
    assert!(said.starts_with("Theme imported: Catppuccin."), "{said}");
    assert!(said.contains("No Such Face Installed"), "{said}");

    // Anything else changes nothing.
    for (text, refusal) in [
        ("red", Refusal::NotATheme),
        ("lulu-theme-v2:{}", Refusal::NewerTheme(2)),
        (&"x".repeat(2049), Refusal::TooLong),
    ] {
        put(&mut cx, text);
        click(&mut cx, handle, "appearance-import");
        assert_eq!(
            status(&mut cx, &settings),
            Some((Tone::Err, refusal.to_string())),
            "{text}"
        );
        assert_eq!(look(&mut cx), expected, "{text}");
        assert_eq!(saved(&saver), expected.settings(), "{text}");
    }
}

/// The font is a select of Inter, System and the installed families, and
/// choosing one is saved (`system`, or the family's name; Inter writes
/// nothing) and drawn with.
pub(crate) fn the_font_is_saved(mut cx: HeadlessAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (handle, settings, saver) = open(&mut cx, dir.path());
    let families = cx.update(theme::fonts);
    assert!(!families.is_empty(), "this machine has fonts");
    assert!(
        families.iter().all(|name| !name.starts_with('.')),
        "hidden faces are left out"
    );
    assert!(families
        .windows(2)
        .all(|pair| pair[0].to_lowercase() <= pair[1].to_lowercase()));

    choose(&mut cx, handle, "appearance-font-select", 1);
    assert_eq!(look(&mut cx).font(), &Font::System);
    assert_eq!(
        saved(&saver).expect("saved").font.as_deref(),
        Some("system")
    );
    assert_eq!(cx.update(|cx| theme::sans(cx).to_string()), ".SystemUIFont");
    said(&mut cx, &settings, "Font: System.");

    // Inter again writes nothing at all.
    choose(&mut cx, handle, "appearance-font-select", 0);
    click(&mut cx, handle, "appearance-font-select");
    press(&mut cx, handle, "up");
    press(&mut cx, handle, "enter");
    frame(&mut cx, handle);
    frame(&mut cx, handle);
    assert_eq!(look(&mut cx).font(), &Font::Inter);
    assert_eq!(saved(&saver), None);
    assert_eq!(cx.update(|cx| theme::sans(cx).to_string()), "Inter");
}

/// The page on Lulu, with the Theme menu open: the four presets, each with
/// its `Aa` chip.
pub(crate) fn theme_menu_board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| theme::set_dark(false, None, cx));
    }
    let dir = tempfile::tempdir().unwrap();
    let (handle, _, _) = open(&mut cx, dir.path());
    click(&mut cx, handle, "appearance-preset");
    // The menu fades in: draw it whole.
    std::thread::sleep(std::time::Duration::from_millis(400));
    save(
        &mut cx,
        handle,
        out,
        &golden::named("app-settings-appearance", dark),
    );
}

/// The page under `preset`, over the Done session; Tokyo Night's carries the
/// accent a person asked for (`#3d59a1`, which is drawn stepped), so the
/// boards show a preset as it is and one that was adjusted.
pub(crate) fn preset_board(
    mut cx: HeadlessAppContext,
    out: &Path,
    dark: bool,
    preset: ThemePreset,
    board: &str,
) {
    if !dark {
        cx.update(|cx| theme::set_dark(false, None, cx));
    }
    let mut look = Look::of(preset);
    if preset == ThemePreset::TokyoNight {
        let typed = Hex::read("#3D59A1").unwrap();
        look = look
            .with_accent(true, Some(typed))
            .with_accent(false, Some(typed));
    }
    cx.update(|cx| theme::apply(look, None, cx));
    let dir = tempfile::tempdir().unwrap();
    let (handle, _, _) = open(&mut cx, dir.path());
    save(&mut cx, handle, out, &golden::named(board, dark));
}

/// The page at the largest text size, put in force while it is open, in the
/// window's own size: the reference that shows the size's rows and controls.
pub(crate) fn large_board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| theme::set_dark(false, None, cx));
    }
    let dir = tempfile::tempdir().unwrap();
    let (handle, _, _) = open(&mut cx, dir.path());
    set_size(&mut cx, handle, 17);
    save(
        &mut cx,
        handle,
        out,
        &golden::named("app-appearance-large", dark),
    );
}

/// The Accent picker, opened from its dot over Tokyo Night with the accent
/// `#3d59a1` given (the row draws it stepped): the square and the strip at
/// that colour, the ring on it. A reference only says the picture did not
/// change, so the picture is also read where the model says what it must be:
/// near each of the square's four corners (white, its pure hue, and black
/// twice) it is the colour the model gives at the very place read, and the
/// ring's centre is the colour picked.
pub(crate) fn picker_board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    use lulu_app::theme::picker::Hsv;

    if !dark {
        cx.update(|cx| theme::set_dark(false, None, cx));
    }
    let typed = Hex::read("#3D59A1").unwrap();
    let look = Look::of(ThemePreset::TokyoNight)
        .with_accent(true, Some(typed))
        .with_accent(false, Some(typed));
    cx.update(|cx| theme::apply(look, None, cx));
    let dir = tempfile::tempdir().unwrap();
    let (handle, settings, _) = open(&mut cx, dir.path());
    click(&mut cx, handle, "appearance-accent-dot");
    assert_eq!(picked(&mut cx, &settings), Some(("Accent", typed)));
    frame(&mut cx, handle);
    frame(&mut cx, handle);
    let (_, square) = centre_of(&mut cx, handle, "colour-picker-square");
    let (ring, _) = centre_of(&mut cx, handle, "colour-picker-ring");
    let image = cx
        .capture_screenshot(handle.into())
        .expect("Metal rendering");
    // The picture is the window at its own size, in pixels per point.
    let scale = image.width() as f32 / lulu_app::WINDOW_SIZE.0;
    assert_eq!(image.height() as f32, lulu_app::WINDOW_SIZE.1 * scale);
    let hue = Hsv::of(typed).h;
    // Two points in from each corner: the square's corner is rounded by 6
    // points, and a point nearer the edge would be outside the square.
    let inset = 2.5;
    let left = square.origin.x.as_f32() + inset;
    let top = square.origin.y.as_f32() + inset;
    let right = (square.origin.x + square.size.width).as_f32() - inset;
    let bottom = (square.origin.y + square.size.height).as_f32() - inset;
    // A point two and a half points in is a little along the ramps, not the
    // corner: saturation and brightness are the model's at the middle of the
    // pixel read, so only the gradient's dither is left to the tolerance.
    let model = |x: f32, y: f32| {
        let (x, y) = (
            ((x * scale).floor() + 0.5) / scale,
            ((y * scale).floor() + 0.5) / scale,
        );
        rgb(Hsv {
            h: hue,
            s: (x - square.origin.x.as_f32()) / square.size.width.as_f32(),
            v: 1. - (y - square.origin.y.as_f32()) / square.size.height.as_f32(),
        }
        .hex())
    };
    for (corner, x, y) in [
        ("top left", left, top),
        ("top right", right, top),
        ("bottom left", left, bottom),
        ("bottom right", right, bottom),
    ] {
        let (got, want) = (pixel(&image, scale, x, y), model(x, y));
        assert_within(corner, got, want, DITHER);
    }
    let on_ring = pixel(&image, scale, ring.x.as_f32(), ring.y.as_f32());
    assert_within("the ring's centre", on_ring, rgb(typed), DITHER);
    golden::record(&image, out, &golden::named("app-appearance-picker", dark));
}

/// The colour `hex` is, as the bytes a picture holds.
fn rgb(hex: Hex) -> [u8; 3] {
    let colour = hex.colour().to_rgb();
    [colour.r, colour.g, colour.b].map(|channel| (channel * 255.).round() as u8)
}

/// The colour the picture holds at `x` and `y` in window points.
fn pixel(image: &image::RgbaImage, scale: f32, x: f32, y: f32) -> [u8; 3] {
    let at = image.get_pixel((x * scale) as u32, (y * scale) as u32);
    [at[0], at[1], at[2]]
}

/// How far a channel of the picture may be from the model at the place read:
/// what a gradient's dither and its rounding move, and no more.
const DITHER: u8 = 3;

/// Each channel of `got` is within `tolerance` steps of `want`.
fn assert_within(what: &str, got: [u8; 3], want: [u8; 3], tolerance: u8) {
    let off = got
        .iter()
        .zip(want)
        .map(|(a, b)| a.abs_diff(b))
        .max()
        .unwrap_or(0);
    assert!(
        off <= tolerance,
        "{what}: drawn {got:?}, want {want:?} (within {tolerance})"
    );
}

/// The boards of the page, each in dark and light.
pub(crate) fn boards(context: impl Fn() -> HeadlessAppContext, out: &Path, dark: bool) {
    theme_menu_board(context(), out, dark);
    for (preset, board) in [
        (ThemePreset::TokyoNight, "app-appearance-tokyo-night"),
        (ThemePreset::Catppuccin, "app-appearance-catppuccin"),
        (ThemePreset::Flexoki, "app-appearance-flexoki"),
    ] {
        preset_board(context(), out, dark, preset, board);
    }
    large_board(context(), out, dark);
    picker_board(context(), out, dark);
}

/// The Accent select shows the accent in force after the preset changes under
/// it (an import crosses presets): gpui-component keeps the selected index
/// through new items, and `Custom` is at a different index in each preset's
/// list, so the select is chosen again, not trusted to hold the right value.
pub(crate) fn the_accent_select_follows_a_preset_it_crossed(mut cx: HeadlessAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (handle, settings, _) = open(&mut cx, dir.path());
    let put = |cx: &mut HeadlessAppContext, text: String| {
        cx.update(|cx| cx.write_to_clipboard(ClipboardItem::new_string(text)));
    };
    let shown = |cx: &mut HeadlessAppContext| cx.update(|cx| settings.read(cx).accent_shown(cx));
    let hex = |text: &str| Hex::read(text).unwrap();
    assert_eq!(shown(&mut cx), Some("Orange"), "Lulu's own accent");
    let lulu_custom = Look::of(ThemePreset::Lulu).with_accent(true, Some(hex("#3d59a1")));
    let tokyo_custom = Look::of(ThemePreset::TokyoNight).with_accent(true, Some(hex("#123456")));
    let tokyo_purple = Look::of(ThemePreset::TokyoNight)
        .with_named_accent(&presets::accents(ThemePreset::TokyoNight)[1]);
    // Custom is the fifth item of Lulu's list and the seventh of Tokyo Night's.
    for (look, name) in [
        (&lulu_custom, "Custom"),
        (&tokyo_custom, "Custom"),
        (&lulu_custom, "Custom"),
        (&tokyo_purple, "Purple"),
        (&lulu_custom, "Custom"),
        (&Look::of(ThemePreset::Catppuccin), "Mauve"),
    ] {
        put(&mut cx, look.share());
        click(&mut cx, handle, "appearance-import");
        frame(&mut cx, handle);
        assert_eq!(shown(&mut cx), Some(name), "after importing {look:?}");
    }
}

/// Choosing the preset already in force (the select confirms a re-pick)
/// changes nothing: the adjustments stay; Reset is what clears them.
pub(crate) fn choosing_the_preset_in_force_keeps_the_adjustments(mut cx: HeadlessAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (handle, settings, saver) = open(&mut cx, dir.path());
    type_into(&mut cx, handle, &settings, "a.accent", "#3d59a1");
    frame(&mut cx, handle);
    let adjusted = look(&mut cx);
    assert!(adjusted.is_adjusted());
    choose(&mut cx, handle, "appearance-preset", 0);
    assert_eq!(look(&mut cx), adjusted, "the adjustment is still in force");
    assert_eq!(
        saved(&saver).expect("still saved").dark.accent.as_deref(),
        Some("#3d59a1")
    );
    assert!(has(&mut cx, handle, "appearance-reset"));
}

/// `Custom` chosen and the box left as it was (`esc`, or a press elsewhere)
/// puts the select back on the accent in force.
pub(crate) fn custom_left_without_a_colour_puts_the_select_back(mut cx: HeadlessAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (handle, settings, _) = open(&mut cx, dir.path());
    let shown = |cx: &mut HeadlessAppContext| cx.update(|cx| settings.read(cx).accent_shown(cx));
    let custom = presets::accents(ThemePreset::Lulu).len();
    choose(&mut cx, handle, "appearance-accent-select", custom);
    assert_eq!(shown(&mut cx), Some("Custom"));
    cx.update_window(handle.into(), |_, window, cx| {
        assert!(
            settings.read(cx).editing(window, cx),
            "the box has the keyboard"
        );
    })
    .unwrap();
    press(&mut cx, handle, "escape");
    frame(&mut cx, handle);
    frame(&mut cx, handle);
    assert_eq!(shown(&mut cx), Some("Orange"), "the accent in force");
    // A colour typed after Custom keeps it, since it is not a named accent.
    choose(&mut cx, handle, "appearance-accent-select", custom);
    type_into(&mut cx, handle, &settings, "a.accent", "#3d59a1");
    frame(&mut cx, handle);
    frame(&mut cx, handle);
    assert_eq!(shown(&mut cx), Some("Custom"));
}

/// `Custom` chosen and the text size stepped while its box has the keyboard
/// (`⌘=`): the size changes and is saved, and the select still shows `Custom`.
pub(crate) fn stepping_the_size_leaves_a_custom_accent_being_edited(mut cx: HeadlessAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (handle, settings, saver) = open(&mut cx, dir.path());
    let shown = |cx: &mut HeadlessAppContext| cx.update(|cx| settings.read(cx).accent_shown(cx));
    let custom = presets::accents(ThemePreset::Lulu).len();
    choose(&mut cx, handle, "appearance-accent-select", custom);
    assert_eq!(shown(&mut cx), Some("Custom"));
    chord(&mut cx, handle, "cmd-=");
    assert_eq!(look(&mut cx).size().px(), 15, "the size was stepped");
    assert_eq!(saved(&saver).expect("saved").font_size, Some(15));
    assert_eq!(
        shown(&mut cx),
        Some("Custom"),
        "the accent is still being chosen"
    );
}

/// Put the text size `px` in force over the window that is open, as a choice
/// made while the app runs would, and draw the result.
fn set_size(cx: &mut HeadlessAppContext, handle: WindowHandle<Root>, px: u32) {
    cx.update(|cx| {
        let size = TextSize::new(px).expect("a size in range");
        let look = theme::look(cx).clone().with_size(size);
        theme::apply(look, None, cx);
        cx.refresh_windows();
    });
    frame(cx, handle);
    frame(cx, handle);
}

/// The height of the element `id`, drawn.
fn height_of(cx: &mut HeadlessAppContext, handle: WindowHandle<Root>, id: &'static str) -> f32 {
    cx.update_window(handle.into(), |_, window, _| {
        window.find(id).bounds().size.height.as_f32()
    })
    .unwrap()
}

/// At the largest text size, put in force while the page is open, a settings
/// row holds its name and its words, a text box is as tall as a control and
/// the library's own box (the font select, in rems) fits inside one.
pub(crate) fn at_the_largest_size_a_row_and_an_input_box_hold_their_line(
    mut cx: HeadlessAppContext,
) {
    let dir = tempfile::tempdir().unwrap();
    let (handle, _, _) = open(&mut cx, dir.path());
    let row_at_default = height_of(&mut cx, handle, "appearance-font");
    assert_eq!(
        height_of(&mut cx, handle, "Accent-box"),
        space::control(TextSize::DEFAULT)
    );
    set_size(&mut cx, handle, 17);
    let size = TextSize::MAX;

    let row = height_of(&mut cx, handle, "appearance-font");
    let lines = Slot::Ui.line_at(size) + Slot::Meta.line_at(size);
    assert!(
        row >= lines,
        "the row is {row} tall for a name and its words of {lines}"
    );
    assert!(
        row > row_at_default,
        "{row} is no taller than {row_at_default}"
    );

    let input = height_of(&mut cx, handle, "Accent-box");
    assert_eq!(input, space::control(size), "a box is a control tall");
    let select = height_of(&mut cx, handle, "appearance-font-select");
    let rem = cx.update(|cx| theme::rem(cx));
    assert_eq!(select, 2. * rem, "the library's box is two rems");
    assert!(
        select <= input,
        "the select is {select} tall in a {input} control"
    );
    assert!(Slot::Ui.line_at(size) <= input, "a Ui line fits a control");

    // A section's name in the list is cut short, not drawn past the list's
    // edge: "Editor and notifications" is wider than the list at 17.
    let mut checked = 0;
    for section in Section::ALL {
        let ends = cx
            .update_window(handle.into(), |_, window, _| {
                let row = window.try_find(("settings-section", section as usize))?;
                let name = window.try_find(("settings-section-name", section as usize))?;
                Some((
                    row.bounds().right().as_f32(),
                    name.bounds().right().as_f32(),
                ))
            })
            .unwrap();
        if let Some((row, name)) = ends {
            checked += 1;
            assert!(
                name <= row,
                "{} runs past its row: {name} past {row}",
                section.name()
            );
        }
    }
    assert!(checked >= 10, "{checked} section names were drawn");
}

/// The rows of the transcript, top to bottom, as (kind, top, bottom).
fn transcript_rows(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    count: usize,
) -> Vec<(&'static str, f32, f32)> {
    let mut found = Vec::new();
    for kind in ["answer", "step"] {
        for at in rows_of(cx, handle, kind, count) {
            let bounds = cx
                .update_window(handle.into(), |_, window, _| {
                    window.find((kind, at)).bounds()
                })
                .unwrap();
            found.push((kind, bounds.top().as_f32(), bounds.bottom().as_f32()));
        }
    }
    found.sort_by(|a, b| a.1.total_cmp(&b.1));
    found
}

/// No row starts above the foot of the one before it.
fn assert_apart(rows: &[(&'static str, f32, f32)], when: &str) {
    for pair in rows.windows(2) {
        assert!(
            pair[1].1 >= pair[0].2 - 0.5,
            "{when}: a {} row ({:.1}..{:.1}) runs into the {} row after it ({:.1}..{:.1})",
            pair[0].0,
            pair[0].1,
            pair[0].2,
            pair[1].0,
            pair[1].1,
            pair[1].2
        );
    }
}

/// A text size changed while a conversation is on show: the transcript
/// measures its rows again, so none overlaps the next and the answers are as
/// tall as their larger text; the composer's editor lays its lines out at the
/// new line and its box follows.
pub(crate) fn a_live_size_change_is_measured_again(mut cx: HeadlessAppContext) {
    let paragraph = "The answer is a paragraph long enough to fill the line it is on, and then it wraps, which it can only do at the column's edge. It goes on a little longer so that the next size has more to wrap. ";
    let beats = vec![Beat::Events(vec![
        read("c1", "clients/cli/src/tui/mod.rs"),
        read_end("c1", 12),
        text(paragraph),
        read("c2", "clients/app/src/theme.rs"),
        read_end("c2", 40),
        text(paragraph),
    ])];
    let (handle, ws) = markdown::open(&mut cx, 1100., 900., beats);
    for _ in 0..3 {
        frame(&mut cx, handle);
    }
    let count = cx.update(|cx| ws.read(cx).transcript.row_count());
    let before = transcript_rows(&mut cx, handle, count);
    assert!(before.len() >= 3, "{before:?}");
    assert_apart(&before, "at 14");
    let words = |rows: &[(&'static str, f32, f32)]| {
        rows.iter()
            .filter(|row| row.0 == "answer")
            .map(|row| row.2 - row.1)
            .sum::<f32>()
    };

    cx.update_window(handle.into(), |_, window, cx| {
        ws.update(cx, |ws, cx| {
            ws.set_composer_text("one\ntwo\nthree", window, cx);
        });
    })
    .unwrap();
    frame(&mut cx, handle);
    frame(&mut cx, handle);
    let composer = height_of(&mut cx, handle, "composer");
    let line = cx.update(|cx| ws.read(cx).composer_row_height(cx));
    assert_eq!(line, Some(Slot::Body.line_at(TextSize::DEFAULT)));

    // The row count has not changed; the heights have.
    set_size(&mut cx, handle, 17);
    let after = transcript_rows(&mut cx, handle, count);
    assert!(after.len() >= 2, "{after:?}");
    assert_apart(&after, "after 14 to 17");
    assert!(
        words(&after) / after.iter().filter(|row| row.0 == "answer").count() as f32
            > words(&before) / before.iter().filter(|row| row.0 == "answer").count() as f32,
        "an answer is taller at 17: {before:?} then {after:?}"
    );
    // And back: the rows shrink to what they were.
    set_size(&mut cx, handle, 14);
    let back = transcript_rows(&mut cx, handle, count);
    assert_apart(&back, "after 17 to 14");
    assert_eq!(back.len(), before.len());
    assert!(
        (words(&back) - words(&before)).abs() < 1.,
        "{before:?} then {back:?}"
    );

    // The composer: the editor's line is the new `Body` line, and the box is
    // three of them taller than it was.
    set_size(&mut cx, handle, 17);
    let large = TextSize::MAX;
    let line = cx.update(|cx| ws.read(cx).composer_row_height(cx));
    assert_eq!(
        line,
        Some(Slot::Body.line_at(large)),
        "the editor lays out at 28"
    );
    let grown = height_of(&mut cx, handle, "composer") - composer;
    let wanted = 3. * (Slot::Body.line_at(large) - Slot::Body.line_at(TextSize::DEFAULT));
    assert!(
        (grown - wanted).abs() < 1.,
        "the box grew by {grown}, three lines should grow it by {wanted}"
    );
}

/// A text size changed while the reader is scrolled up in a conversation
/// taller than the window: the row at the top of the view keeps the reader's
/// place in it by proportion, so it is still cut at the same fraction of its
/// new height. The list does that only when it is told to measure its rows
/// again (it draws the rows in view afresh on every frame, but not what is
/// above and below, nor the place in the row at the top).
pub(crate) fn a_live_size_change_keeps_the_reader_in_the_row_at_the_top(
    mut cx: HeadlessAppContext,
) {
    let paragraph = "The answer is a paragraph long enough to fill the line it is on, and then it wraps, which it can only do at the column's edge. It goes on a little longer so that the next size has more to wrap. ";
    let mut events = Vec::new();
    for at in 0..6 {
        let id = format!("c{at}");
        events.push(read(&id, "clients/app/src/theme.rs"));
        events.push(read_end(&id, 12 + at));
        events.push(text(&paragraph.repeat(8)));
    }
    let (handle, ws) = markdown::open(&mut cx, 1100., 600., vec![Beat::Events(events)]);
    for _ in 0..3 {
        frame(&mut cx, handle);
    }
    let count = cx.update(|cx| ws.read(cx).transcript.row_count());

    // The rows in view, as (kind, index, top, bottom), and the view's top.
    let rows = |cx: &mut HeadlessAppContext| {
        let mut found = Vec::new();
        for kind in ["answer", "step"] {
            for at in rows_of(cx, handle, kind, count) {
                let bounds = cx
                    .update_window(handle.into(), |_, window, _| {
                        window.find((kind, at)).bounds()
                    })
                    .unwrap();
                found.push((kind, at, bounds.top().as_f32(), bounds.bottom().as_f32()));
            }
        }
        found.sort_by(|a, b| a.2.total_cmp(&b.2));
        let top = cx
            .update_window(handle.into(), |_, window, _| {
                window.find("transcript").bounds().top().as_f32()
            })
            .unwrap();
        (found, top)
    };
    let (shown, _) = rows(&mut cx);
    let first = shown.iter().map(|row| row.1).min().expect("rows in view");
    assert!(
        first >= 4,
        "the conversation is taller than the window: row {first} of {count} is the first in view"
    );

    // Scroll up from the end until an answer is cut by the top of the view.
    let mut cut = None;
    for _ in 0..40 {
        cx.update_window(handle.into(), |_, window, cx| {
            window.scroll(
                "transcript",
                gpui_kit::ScrollDelta::Pixels(gpui_kit::point(gpui_kit::px(0.), gpui_kit::px(40.))),
                cx,
            );
        })
        .unwrap();
        frame(&mut cx, handle);
        let (shown, top) = rows(&mut cx);
        cut = shown
            .iter()
            .find(|row| row.0 == "answer" && row.2 < top - 60. && row.3 > top + 100.)
            .copied();
        if cut.is_some() {
            break;
        }
    }
    let (_, at, was_top, was_bottom) = cut.expect("an answer cut by the top of the view");
    let (_, view) = rows(&mut cx);
    let cut_by = view - was_top;
    assert!(cut_by > 60., "{cut_by} of the row is above the view");

    set_size(&mut cx, handle, 17);
    let (shown, view) = rows(&mut cx);
    let (_, _, now_top, now_bottom) = *shown
        .iter()
        .find(|row| row.0 == "answer" && row.1 == at)
        .expect("the same answer is still in view");
    assert!(
        now_bottom - now_top > (was_bottom - was_top) + 20.,
        "the answer is taller at 17: {was_top}..{was_bottom} then {now_top}..{now_bottom}"
    );
    let now_cut_by = view - now_top;
    let grew = (now_bottom - now_top) / (was_bottom - was_top);
    assert!(
        now_cut_by > cut_by * (1. + (grew - 1.) / 2.),
        "the reader stays at the same fraction of the row: {cut_by} of {} above the view \
         before, {now_cut_by} of {} after",
        was_bottom - was_top,
        now_bottom - now_top
    );
}

/// The Font size select showing `words` now (`Default · 14 px`, `16 px`).
fn size_shown(cx: &mut HeadlessAppContext, settings: &Entity<SettingsSheet>) -> Option<String> {
    cx.update(|cx| settings.read(cx).size_shown(cx))
}

/// Open the select `id` whose chosen item is `from`, move to the item `to` and
/// take it.
fn pick(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    id: &'static str,
    from: usize,
    to: usize,
) {
    click(cx, handle, id);
    for _ in from..to {
        press(cx, handle, "down");
    }
    for _ in to..from {
        press(cx, handle, "up");
    }
    press(cx, handle, "enter");
    frame(cx, handle);
    frame(cx, handle);
}

/// The Font size row is a select: `Default · 14 px`, then 13 to 17 px. Taking
/// a size puts it in force and saves it (the window's rem, the look and the
/// saved `font_size` follow) without a word in the status line; `Default · 14
/// px` and `14 px` both give the default, which writes nothing, and the
/// select shows `Default · 14 px` again.
pub(crate) fn the_font_size_is_a_select(mut cx: HeadlessAppContext) {
    const SELECT: &str = "appearance-size-select";
    let dir = tempfile::tempdir().unwrap();
    let (handle, settings, saver) = open(&mut cx, dir.path());
    let rem = |cx: &mut HeadlessAppContext| cx.update(|cx| theme::rem(cx));
    let shown = |cx: &mut HeadlessAppContext| size_shown(cx, &settings);
    assert_eq!(shown(&mut cx).as_deref(), Some("Default · 14 px"));
    assert_eq!(rem(&mut cx), TextSize::DEFAULT.rem());
    for gone in [
        "appearance-size-smaller",
        "appearance-size-larger",
        "appearance-size-value",
        "appearance-size-reset",
    ] {
        assert!(!has(&mut cx, handle, gone), "{gone} is no more");
    }
    let said_before = status(&mut cx, &settings);

    // 16 px, taken from the list (Default, 13, 14, 15, 16, 17): saved and
    // drawn, and the window's text follows.
    pick(&mut cx, handle, SELECT, 0, 4);
    let size = TextSize::new(16).unwrap();
    assert_eq!(look(&mut cx).size(), size);
    assert_eq!(tokens(&mut cx).size, size);
    assert_eq!(rem(&mut cx), size.rem());
    assert_eq!(shown(&mut cx).as_deref(), Some("16 px"));
    assert_eq!(saved(&saver).expect("saved").font_size, Some(16));

    // 17 px, then 13 px.
    pick(&mut cx, handle, SELECT, 4, 5);
    assert_eq!(look(&mut cx).size(), TextSize::MAX);
    assert_eq!(shown(&mut cx).as_deref(), Some("17 px"));
    pick(&mut cx, handle, SELECT, 5, 1);
    assert_eq!(look(&mut cx).size(), TextSize::MIN);
    assert_eq!(rem(&mut cx), TextSize::MIN.rem());
    assert_eq!(shown(&mut cx).as_deref(), Some("13 px"));
    assert_eq!(saved(&saver).expect("saved").font_size, Some(13));

    // The size already in force, taken again, changes nothing, and hands
    // nothing to the writer: a save of the same look would leave the settings
    // as they were, so only the writer's count can tell.
    let writes = || saver.with_docs(|_, _, writer| writer.saves());
    let (held, written) = ((look(&mut cx), saved(&saver)), writes());
    pick(&mut cx, handle, SELECT, 1, 1);
    assert_eq!((look(&mut cx), saved(&saver)), held);
    assert_eq!(writes(), written, "no save was handed to the writer");
    assert_eq!(shown(&mut cx).as_deref(), Some("13 px"));

    // The size is the look's own: a preset chosen after it keeps it.
    choose(&mut cx, handle, "appearance-preset", 1);
    assert_eq!(look(&mut cx).size(), TextSize::MIN);
    assert_eq!(saved(&saver).expect("saved").font_size, Some(13));

    // `14 px` is the default: nothing is written, and the select says so.
    pick(&mut cx, handle, SELECT, 1, 2);
    assert_eq!(look(&mut cx).size(), TextSize::DEFAULT);
    assert_eq!(rem(&mut cx), TextSize::DEFAULT.rem());
    assert_eq!(
        saved(&saver).expect("the preset is saved").font_size,
        None,
        "the default is not written"
    );
    assert_eq!(shown(&mut cx).as_deref(), Some("Default · 14 px"));

    // `14 px` taken at the default changes nothing and the select goes back
    // to `Default · 14 px`.
    let (held, written) = ((look(&mut cx), saved(&saver)), writes());
    pick(&mut cx, handle, SELECT, 0, 2);
    assert_eq!((look(&mut cx), saved(&saver)), held);
    assert_eq!(writes(), written, "no save was handed to the writer");
    assert_eq!(shown(&mut cx).as_deref(), Some("Default · 14 px"));

    // `Default · 14 px` from 15 puts 14 back and writes nothing.
    pick(&mut cx, handle, SELECT, 0, 3);
    assert_eq!(shown(&mut cx).as_deref(), Some("15 px"));
    pick(&mut cx, handle, SELECT, 3, 0);
    assert_eq!(look(&mut cx).size(), TextSize::DEFAULT);
    assert_eq!(saved(&saver).expect("saved").font_size, None);
    assert_eq!(shown(&mut cx).as_deref(), Some("Default · 14 px"));

    // None of it said anything of the size, nor of anything else.
    assert_eq!(
        status(&mut cx, &settings),
        said_before,
        "the status line stays out of it"
    );
}

/// Press `keys` in the window and let what they asked for settle.
fn chord(cx: &mut HeadlessAppContext, handle: WindowHandle<Root>, keys: &str) {
    press(cx, handle, keys);
    cx.settle();
    frame(cx, handle);
    frame(cx, handle);
}

/// `⌘=`, `⌘−` and `⌘0` with the Settings sheet up put the text size in force
/// and save it, and the Font size select follows them (`Default · 14 px` at
/// the default), with nothing said in the status line; at an end they do
/// nothing.
pub(crate) fn the_text_size_keys_work_over_the_settings_sheet(mut cx: HeadlessAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (handle, settings, saver) = open(&mut cx, dir.path());
    let shown = |cx: &mut HeadlessAppContext| size_shown(cx, &settings);
    assert_eq!(shown(&mut cx).as_deref(), Some("Default · 14 px"));
    let said_before = status(&mut cx, &settings);
    chord(&mut cx, handle, "cmd-=");
    assert_eq!(look(&mut cx).size().px(), 15);
    assert_eq!(saved(&saver).expect("saved").font_size, Some(15));
    assert_eq!(
        shown(&mut cx).as_deref(),
        Some("15 px"),
        "the page shows it"
    );

    chord(&mut cx, handle, "cmd-=");
    chord(&mut cx, handle, "cmd-=");
    assert_eq!(look(&mut cx).size(), TextSize::MAX);
    assert_eq!(shown(&mut cx).as_deref(), Some("17 px"));
    let held = (look(&mut cx), saved(&saver));
    chord(&mut cx, handle, "cmd-=");
    assert_eq!((look(&mut cx), saved(&saver)), held, "17 is the largest");
    assert_eq!(shown(&mut cx).as_deref(), Some("17 px"));

    chord(&mut cx, handle, "cmd-0");
    assert_eq!(look(&mut cx).size(), TextSize::DEFAULT);
    assert_eq!(saved(&saver), None, "the default is not written");
    assert_eq!(shown(&mut cx).as_deref(), Some("Default · 14 px"));
    let held = (look(&mut cx), saved(&saver));
    chord(&mut cx, handle, "cmd-0");
    assert_eq!(
        (look(&mut cx), saved(&saver)),
        held,
        "Reset at the default does nothing"
    );

    chord(&mut cx, handle, "cmd--");
    assert_eq!(look(&mut cx).size(), TextSize::MIN);
    assert_eq!(saved(&saver).expect("saved").font_size, Some(13));
    assert_eq!(shown(&mut cx).as_deref(), Some("13 px"));
    let held = (look(&mut cx), saved(&saver));
    chord(&mut cx, handle, "cmd--");
    assert_eq!((look(&mut cx), saved(&saver)), held, "13 is the smallest");
    assert_eq!(shown(&mut cx).as_deref(), Some("13 px"));

    // Down from the select's own choice: a key after a pick moves from it.
    pick(&mut cx, handle, "appearance-size-select", 1, 4);
    assert_eq!(look(&mut cx).size().px(), 16);
    chord(&mut cx, handle, "cmd--");
    assert_eq!(shown(&mut cx).as_deref(), Some("15 px"));
    assert_eq!(
        status(&mut cx, &settings),
        said_before,
        "the status line stays out of it"
    );
}

/// The same keys with no sheet up: the window's own look is put in force and
/// written to the user's config, by the saver the window holds.
pub(crate) fn the_text_size_keys_work_without_a_sheet(mut cx: HeadlessAppContext) {
    use lulu_app::views::Env;

    cx.update(lulu_app::keymap::bind);
    let home = tempfile::tempdir().unwrap();
    let folder = super::sessions::folder("text-size-keys");
    let memory = Arc::new(capability_memory::MemoryCapability::with_file_backend(
        home.path().join("sessions"),
    ));
    let saver = Arc::new(Saver::new(
        agent::Config::default(),
        agent::Config::default(),
        agent::config_writer::ConfigWriter::new(home.path().join("config.yaml")),
    ));
    let fleet = lulu_app::fleet::Fleet::new(
        Arc::clone(&memory),
        capability_mcp::register(),
        Arc::clone(&saver),
        agent::StorageDirs::at(home.path()),
        &folder,
    );
    let env = Env {
        fleet,
        bridge: lulu_app::bridge::Bridge::new().unwrap(),
        memory: memory.handle(),
        saver: Arc::clone(&saver),
        state_path: None,
    };
    let (handle, _, _) = super::kept::launch(
        &mut cx,
        Some(env),
        lulu_app::window_state::WindowState::default(),
        &folder,
    );
    frame(&mut cx, handle);
    let file = home.path().join("config.yaml");
    let written = |cx: &mut HeadlessAppContext, words: &str| {
        wait_until(cx, words, |_| {
            std::fs::read_to_string(&file).is_ok_and(|text| text.contains(words))
        });
    };

    chord(&mut cx, handle, "cmd-=");
    assert_eq!(look(&mut cx).size().px(), 15);
    assert_eq!(tokens(&mut cx).size.px(), 15);
    assert_eq!(saved(&saver).expect("saved").font_size, Some(15));
    written(&mut cx, "font_size: 15");

    for _ in 0..3 {
        chord(&mut cx, handle, "cmd-=");
    }
    assert_eq!(look(&mut cx).size(), TextSize::MAX, "17 is the largest");
    assert_eq!(saved(&saver).expect("saved").font_size, Some(17));

    chord(&mut cx, handle, "cmd-0");
    assert_eq!(look(&mut cx).size(), TextSize::DEFAULT);
    assert_eq!(saved(&saver), None);
    wait_until(&mut cx, "the default to be written", |_| {
        std::fs::read_to_string(&file).is_ok_and(|text| !text.contains("font_size"))
    });

    for _ in 0..2 {
        chord(&mut cx, handle, "cmd--");
    }
    assert_eq!(look(&mut cx).size(), TextSize::MIN, "13 is the smallest");
    assert_eq!(saved(&saver).expect("saved").font_size, Some(13));
    written(&mut cx, "font_size: 13");
}

/// What the picker is open on: the colour's name and the colour its handles
/// show.
fn picked(
    cx: &mut HeadlessAppContext,
    settings: &Entity<SettingsSheet>,
) -> Option<(&'static str, Hex)> {
    cx.update(|cx| settings.read(cx).picker_shown())
}

/// The centre of the element `id`, and its bounds' origin and size.
fn centre_of(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    id: &'static str,
) -> (
    gpui_kit::Point<gpui_kit::Pixels>,
    gpui_kit::Bounds<gpui_kit::Pixels>,
) {
    cx.update_window(handle.into(), |_, window, _| {
        let found = window.find(id);
        (found.bounds().center(), found.bounds())
    })
    .unwrap()
}

/// The picker panel's height: 12 px of padding twice, the square, the gap, the
/// strip and the border twice.
const PANEL_HEIGHT: f32 = 24. + 144. + 12. + 12. + 2.;

/// The dot of a colour opens its picker under the pill, on the colour given
/// (not the colour drawn), with the square's handle at its saturation and
/// value and the strip's at its hue; nothing is saved by opening it. The dot
/// again closes it, another colour's dot moves it there, and a press outside
/// closes it.
pub(crate) fn the_dot_opens_the_picker_on_the_colour_given(mut cx: HeadlessAppContext) {
    use lulu_app::theme::picker::Hsv;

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
        square.origin.x.as_f32() + at.s * 216.,
        square.origin.y.as_f32() + (1. - at.v) * 144.,
    );
    assert!(
        (ring.x.as_f32() - want.0).abs() < 1. && (ring.y.as_f32() - want.1).abs() < 1.,
        "the ring is at {ring:?}, not {want:?}"
    );
    let (handle_at, _) = centre_of(&mut cx, handle, "colour-picker-hue-handle");
    let (_, strip) = centre_of(&mut cx, handle, "colour-picker-hue");
    assert!(
        (handle_at.x.as_f32() - (strip.origin.x.as_f32() + at.h * 216.)).abs() < 1.,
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

/// What the pointer does in a test, one event at a time.
#[derive(Clone, Copy)]
enum Pointer {
    /// Moves, with the button held or not.
    Move(Option<gpui_kit::MouseButton>),
    Down,
    Up,
}

const HELD: Pointer = Pointer::Move(Some(gpui_kit::MouseButton::Left));
const FREE: Pointer = Pointer::Move(None);

/// Send the window one pointer event `at` a place, and draw: the support's
/// `drag` sends a whole gesture, and a test of a drag looks between its events.
fn pointer(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    at: gpui_kit::Point<gpui_kit::Pixels>,
    what: Pointer,
) {
    use gpui_kit::{
        InputEvent as _, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    };
    let event = match what {
        Pointer::Move(pressed_button) => MouseMoveEvent {
            position: at,
            pressed_button,
            modifiers: Modifiers::none(),
        }
        .to_platform_input(),
        Pointer::Down => MouseDownEvent {
            button: MouseButton::Left,
            position: at,
            modifiers: Modifiers::none(),
            click_count: 1,
            first_mouse: false,
        }
        .to_platform_input(),
        Pointer::Up => MouseUpEvent {
            button: MouseButton::Left,
            position: at,
            modifiers: Modifiers::none(),
            click_count: 1,
        }
        .to_platform_input(),
    };
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        window.dispatch_event(event, cx);
        window.render_frame(cx);
    })
    .unwrap();
}

/// The place `across` and `down` (each 0 to 1, or beyond for outside) a
/// surface's bounds.
fn on(
    surface: gpui_kit::Bounds<gpui_kit::Pixels>,
    across: f32,
    down: f32,
) -> gpui_kit::Point<gpui_kit::Pixels> {
    gpui_kit::point(
        surface.origin.x + surface.size.width * across,
        surface.origin.y + surface.size.height * down,
    )
}

/// Type `text` into the accent box and wait for it to be saved: the colour the
/// picker will be opened on. The foreground is cleared after it (it was not
/// set) so that the status line says something else than the picker's own
/// words, and a test of those can tell them from these.
fn given_accent(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    settings: &Entity<SettingsSheet>,
    text: &str,
) -> Hex {
    type_into(cx, handle, settings, "a.accent", text);
    said(cx, settings, "Accent saved for dark mode.");
    type_into(cx, handle, settings, "a.foreground", "");
    said(cx, settings, "Foreground is Lulu's again in dark mode.");
    Hex::read(text).unwrap()
}

/// The colour the picker is on, which is within a step of one channel of
/// `want` (a place on a surface is a fraction, and a channel rounds): `want`
/// itself is only as exact as the arithmetic that put the pointer there.
fn picked_near(cx: &mut HeadlessAppContext, settings: &Entity<SettingsSheet>, want: Hex) -> Hex {
    picked_as_near(cx, settings, "Accent", want)
}

/// [`picked_near`] for the colour called `name`.
fn picked_as_near(
    cx: &mut HeadlessAppContext,
    settings: &Entity<SettingsSheet>,
    name: &str,
    want: Hex,
) -> Hex {
    let (is, got) = picked(cx, settings).expect("the picker is open");
    assert_eq!(is, name);
    let channels = |hex: Hex| {
        let text = hex.to_string();
        let part = |at: usize| i32::from_str_radix(&text[at..at + 2], 16).unwrap();
        [part(1), part(3), part(5)]
    };
    let (got_at, want_at) = (channels(got), channels(want));
    assert!(
        (0..3).all(|channel| (got_at[channel] - want_at[channel]).abs() <= 1),
        "the picker is on {got}, not {want}"
    );
    got
}

/// What the accent is in dark mode, as the look in force holds it.
fn accent_in_force(cx: &mut HeadlessAppContext) -> Option<Hex> {
    look(cx).adjustment(true).accent
}

/// A drag in the picker puts each colour in force in every window while the
/// pointer is down, and saves only when it is let go: the look, the tokens,
/// the hex box and the accent select all follow, the saved file does not. The
/// drag goes on outside the square, stopping at its edge; and a move that
/// reports no button down ends the drag, saving what it had.
pub(crate) fn a_drag_previews_live_and_saves_on_release(mut cx: HeadlessAppContext) {
    use lulu_app::theme::picker::Hsv;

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
    use lulu_app::theme::picker::Hsv;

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
    use lulu_app::theme::picker::Hsv;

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
fn lower(at: gpui_kit::Point<gpui_kit::Pixels>, dy: f32) -> gpui_kit::Point<gpui_kit::Pixels> {
    gpui_kit::point(at.x, at.y + gpui_kit::px(dy))
}

/// A colour changed from outside the picker (typed in the box) moves its
/// handles to it: a grey keeps the hue the strip was on, and the saturation
/// and value are where the colour is.
pub(crate) fn the_handles_follow_a_colour_typed_in_the_box(mut cx: HeadlessAppContext) {
    use lulu_app::theme::picker::Hsv;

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
        (ring.x - on(square, at.s, 1. - at.v).x).as_f32().abs() < 1.
            && (ring.y - on(square, at.s, 1. - at.v).y).as_f32().abs() < 1.,
        "the ring follows: {ring:?}"
    );
    let (hue_before, _) = centre_of(&mut cx, handle, "colour-picker-hue-handle");
    assert!((hue_before.x - on(strip, at.h, 0.).x).as_f32().abs() < 1.);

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
        theme::picker::Hsv::of(given).at_square(0.3, 0.6).hex(),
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
        theme::picker::Hsv::of(first).at_square(0.8, 0.2).hex(),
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
    use lulu_app::theme::picker::Hsv;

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
    let at = on(square, want.s, 1. - want.v);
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
            (hue.x - on(strip, want.h, 0.).x).as_f32().abs() < 0.5,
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
#[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
pub(crate) fn a_background_stops_where_its_mode_stops(mut cx: HeadlessAppContext) {
    use lulu_app::theme::picker::Hsv;

    let dir = tempfile::tempdir().unwrap();
    let (handle, settings, saver) = open(&mut cx, dir.path());
    let refused = |dark: bool| (Tone::Err, Refusal::Background { dark }.to_string());
    let background_in_force =
        |cx: &mut HeadlessAppContext, dark: bool| look(cx).adjustment(dark).background;
    let ring_is_at = |cx: &mut HeadlessAppContext, square, at: Hsv| {
        let (ring, _) = centre_of(cx, handle, "colour-picker-ring");
        let want = on(square, at.s, 1. - at.v);
        assert!(
            (ring.x - want.x).as_f32().abs() < 1. && (ring.y - want.y).as_f32().abs() < 1.,
            "the ring is at {ring:?}, not {want:?}"
        );
    };

    click(&mut cx, handle, "appearance-background-dot");
    let (_, square) = centre_of(&mut cx, handle, "colour-picker-square");
    let (_, strip) = centre_of(&mut cx, handle, "colour-picker-hue");
    let own = presets::palette(ThemePreset::Lulu, true).bg;
    let start = Hsv::of(own);
    let said_before = status(&mut cx, &settings);
    let before = saved(&saver);

    // Pressed where white would be the ground: dark mode cannot have it.
    let asked = start.at_square(0.5, 0.);
    assert!(!derive::serves(asked.hex(), true), "the test's premise");
    let served = asked.served(true);
    pointer(&mut cx, handle, on(square, 0.5, 0.), FREE);
    pointer(&mut cx, handle, on(square, 0.5, 0.), Pointer::Down);
    let shown = picked_as_near(&mut cx, &settings, "Background", served.hex());
    assert!(derive::serves(shown, true));
    assert_ne!(shown, asked.hex(), "not what was asked");
    assert_eq!(background_in_force(&mut cx, true), Some(shown), "in force");
    assert_eq!(status(&mut cx, &settings), Some(refused(true)));
    assert_ne!(status(&mut cx, &settings), said_before);
    assert_eq!(saved(&saver), before, "not saved yet");
    ring_is_at(&mut cx, square, served);

    // Where it is served again, the handle is at the pointer.
    pointer(&mut cx, handle, on(square, 0.5, 0.9), HELD);
    let low = start.at_square(0.5, 0.9);
    assert!(derive::serves(low.hex(), true), "the test's premise");
    picked_as_near(&mut cx, &settings, "Background", low.hex());
    ring_is_at(&mut cx, square, low);

    // Let go in the refused part: saved as the colour shown, and the picker
    // holds that colour.
    pointer(&mut cx, handle, on(square, 0.5, 0.), Pointer::Up);
    said(&mut cx, &settings, "Background saved for dark mode.");
    assert_eq!(
        saved(&saver).and_then(|saved| saved.dark.background),
        Some(shown.to_string())
    );
    assert_eq!(picked(&mut cx, &settings), Some(("Background", shown)));
    assert_eq!(
        saved(&saver).and_then(|saved| saved.dark.accent),
        None,
        "only the background was saved"
    );

    // A hue the colour is too light in re-clamps it, and the hue it was served
    // in gives it back while the pointer is down.
    let held = Hsv::of(shown);
    let green = Hsv { h: 1. / 3., ..held };
    assert!(!derive::serves(green.hex(), true), "the test's premise");
    let green_at = (strip.size.width * green.h).as_f32() / strip.size.width.as_f32();
    pointer(&mut cx, handle, on(strip, green_at, 0.5), FREE);
    pointer(&mut cx, handle, on(strip, green_at, 0.5), Pointer::Down);
    let greener = picked_as_near(&mut cx, &settings, "Background", green.served(true).hex());
    assert!(derive::serves(greener, true));
    assert!(Hsv::of(greener).v < held.v, "darker: {greener} for {shown}");
    assert_eq!(status(&mut cx, &settings), Some(refused(true)));
    assert_eq!(background_in_force(&mut cx, true), Some(greener));
    pointer(&mut cx, handle, on(strip, held.h, 0.5), HELD);
    picked_as_near(&mut cx, &settings, "Background", shown);
    assert_eq!(
        background_in_force(&mut cx, true),
        Some(shown),
        "given back"
    );
    pointer(&mut cx, handle, on(strip, green_at, 0.5), HELD);
    pointer(&mut cx, handle, on(strip, green_at, 0.5), Pointer::Up);
    wait_until(&mut cx, "the darker one is saved", |_| {
        saved(&saver).and_then(|saved| saved.dark.background) == Some(greener.to_string())
    });
    assert_eq!(picked(&mut cx, &settings), Some(("Background", greener)));

    // The colour let go is where the handle is: another hue starts from there,
    // not from where the pointer had been.
    let from = Hsv::of(greener);
    pointer(&mut cx, handle, on(strip, held.h, 0.5), FREE);
    pointer(&mut cx, handle, on(strip, held.h, 0.5), Pointer::Down);
    let back = picked_as_near(
        &mut cx,
        &settings,
        "Background",
        Hsv { h: held.h, ..from }.hex(),
    );
    pointer(&mut cx, handle, on(strip, held.h, 0.5), Pointer::Up);
    wait_until(&mut cx, "the first hue is saved again", |_| {
        saved(&saver).and_then(|saved| saved.dark.background) == Some(back.to_string())
    });

    // The keys start from the handle too: three presses up against the edge
    // move nothing, and one down moves it at once.
    pointer(&mut cx, handle, on(square, 0.5, 0.), FREE);
    pointer(&mut cx, handle, on(square, 0.5, 0.), Pointer::Down);
    pointer(&mut cx, handle, on(square, 0.5, 0.), Pointer::Up);
    let edge = Hsv::of(back).at_square(0.5, 0.).served(true);
    let at_edge = picked_as_near(&mut cx, &settings, "Background", edge.hex());
    for _ in 0..3 {
        press(&mut cx, handle, "up");
    }
    assert_eq!(picked(&mut cx, &settings), Some(("Background", at_edge)));
    assert_eq!(status(&mut cx, &settings), Some(refused(true)));
    press(&mut cx, handle, "down");
    let nudged = picked_as_near(
        &mut cx,
        &settings,
        "Background",
        Hsv {
            v: edge.v - 0.01,
            ..edge
        }
        .hex(),
    );
    assert_ne!(nudged, at_edge);
    wait_until(&mut cx, "the nudged one is saved", |_| {
        saved(&saver).and_then(|saved| saved.dark.background) == Some(nudged.to_string())
    });

    // Light mode: black is refused, and the nearest ground is lighter.
    cx.update(|cx| theme::set_dark(false, None, cx));
    frame(&mut cx, handle);
    frame(&mut cx, handle);
    assert_eq!(
        picked(&mut cx, &settings),
        None,
        "the mode change closed it"
    );
    click(&mut cx, handle, "appearance-background-dot");
    let (_, square) = centre_of(&mut cx, handle, "colour-picker-square");
    let own = presets::palette(ThemePreset::Lulu, false).bg;
    let asked = Hsv::of(own).at_square(0.3, 1.);
    assert!(!derive::serves(asked.hex(), false), "the test's premise");
    let served = asked.served(false);
    pointer(&mut cx, handle, on(square, 0.3, 1.), FREE);
    pointer(&mut cx, handle, on(square, 0.3, 1.), Pointer::Down);
    let shown = picked_as_near(&mut cx, &settings, "Background", served.hex());
    assert!(derive::serves(shown, false));
    assert_eq!(background_in_force(&mut cx, false), Some(shown));
    assert_eq!(status(&mut cx, &settings), Some(refused(false)));
    ring_is_at(&mut cx, square, served);
    pointer(&mut cx, handle, on(square, 0.3, 1.), Pointer::Up);
    wait_until(&mut cx, "the light one is saved", |_| {
        saved(&saver).and_then(|saved| saved.light.background) == Some(shown.to_string())
    });
    assert_eq!(
        saved(&saver).and_then(|saved| saved.dark.background),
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
    use lulu_app::theme::picker::Hsv;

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
    let want = on(square, at.s, 1. - at.v);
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

/// Every check of the page but its boards.
pub(crate) fn run(context: impl Fn() -> HeadlessAppContext) {
    the_colour_mode_is_three_pictures(context());
    a_preset_applies_and_is_saved(context());
    a_colour_is_typed_for_the_mode_on_show(context());
    a_background_on_the_wrong_side_is_refused(context());
    a_theme_is_copied_and_imported(context());
    the_font_is_saved(context());
    the_accent_select_follows_a_preset_it_crossed(context());
    choosing_the_preset_in_force_keeps_the_adjustments(context());
    custom_left_without_a_colour_puts_the_select_back(context());
    stepping_the_size_leaves_a_custom_accent_being_edited(context());
    at_the_largest_size_a_row_and_an_input_box_hold_their_line(context());
    a_live_size_change_is_measured_again(context());
    a_live_size_change_keeps_the_reader_in_the_row_at_the_top(context());
    the_font_size_is_a_select(context());
    the_text_size_keys_work_over_the_settings_sheet(context());
    the_text_size_keys_work_without_a_sheet(context());
    the_dot_opens_the_picker_on_the_colour_given(context());
    esc_closes_the_picker_before_the_sheet(context());
    a_mode_change_closes_the_picker(context());
    a_drag_previews_live_and_saves_on_release(context());
    a_press_on_the_strip_jumps_the_hue(context());
    a_stepped_pick_is_drawn_stepped(context());
    the_handles_follow_a_colour_typed_in_the_box(context());
    a_pick_in_force_is_saved_when_the_picker_or_the_sheet_goes(context());
    the_arrows_move_the_picker_and_save_on_key_up(context());
    a_background_stops_where_its_mode_stops(context());
    the_panel_hangs_over_its_pill_where_the_window_has_no_room_under(context());
    moving_the_picker_saves_the_pick_in_force(context());
    a_press_in_its_own_box_keeps_the_picker_open(context());
}
