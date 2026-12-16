//! The Appearance page's boards: the theme menu, a preset, the largest size, the picker.

use super::{
    centre_of, click, frame, golden, open, picked, save, set_size, theme, AppearanceLook,
    HeadlessAppContext, Hex, Path, ThemePreset,
};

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
    let mut look = AppearanceLook::of(preset);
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
    use lulu_app::theme::colour_model::Hsv;

    if !dark {
        cx.update(|cx| theme::set_dark(false, None, cx));
    }
    let typed = Hex::read("#3D59A1").unwrap();
    let look = AppearanceLook::of(ThemePreset::TokyoNight)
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
    let hue = Hsv::of(typed).hue;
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
            hue,
            saturation: (x - square.origin.x.as_f32()) / square.size.width.as_f32(),
            value: 1. - (y - square.origin.y.as_f32()) / square.size.height.as_f32(),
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
        .map(|(left, right)| left.abs_diff(right))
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
