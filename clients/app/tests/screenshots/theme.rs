//! The two themes (`docs/design/app.md` §4): every element has the same role
//! in dark and light, and `ui.theme: auto` follows the system.
use std::collections::HashMap;

use agent::config::{ThemeChoice, ThemePreset};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{HeadlessAppContext, WindowAppearance};
use lulu_app::theme::{self, AppearanceLook, Colour, Font, Role, TextSize, Tokens};

/// The elements whose fill is a token, and the token (`app.md` §4's table
/// names each role): the same table is read for both themes, so an element
/// that took one token in dark and another in light fails.
fn roles(tokens: &Tokens) -> [(&'static str, Colour); 4] {
    [
        ("sidebar", tokens.sunk),
        ("transcript", tokens.bg),
        ("composer", tokens.surface),
        ("send", tokens.accent),
    ]
}

/// The colour most of the pixels of `region` have, as `[r, g, b]`.
fn dominant(image: &image::RgbaImage, region: (u32, u32, u32, u32)) -> [u8; 3] {
    let (left, top, right, bottom) = region;
    let mut counts: HashMap<[u8; 3], usize> = HashMap::new();
    for y in (top..bottom.min(image.height())).step_by(3) {
        for x in (left..right.min(image.width())).step_by(3) {
            let pixel = image.get_pixel(x, y).0;
            *counts.entry([pixel[0], pixel[1], pixel[2]]).or_default() += 1;
        }
    }
    counts
        .into_iter()
        .max_by_key(|(_, count)| *count)
        .map(|(colour, _)| colour)
        .expect("a region with pixels")
}

pub(crate) fn bytes(colour: Colour) -> [u8; 3] {
    let rgba = colour.to_rgb();
    let byte = |value: f32| (value * 255.0).round() as u8;
    [byte(rgba.r), byte(rgba.g), byte(rgba.b)]
}

fn near(left: [u8; 3], right: [u8; 3]) -> bool {
    left.iter()
        .zip(right)
        .all(|(left, right)| left.abs_diff(right) <= 3)
}

/// Each element of the window is drawn in its token's colour in the dark
/// theme and in its token's colour in the light one, under each preset: the
/// role is the same.
pub(crate) fn roles_agree_in_both_themes(context: impl Fn() -> HeadlessAppContext) {
    for preset in ThemePreset::ALL {
        for dark in [true, false] {
            let mut cx = context();
            cx.update(|cx| {
                theme::apply(AppearanceLook::of(preset), None, cx);
                if !dark {
                    theme::set_dark(false, None, cx);
                }
            });
            let tokens = theme::presets::tokens(preset, dark);
            let (handle, _ws) = super::boards::session(&mut cx, Vec::new());
            cx.update_window(handle.into(), |_, window, cx| {
                window.render_frame(cx);
                window.render_frame(cx);
            })
            .unwrap();
            let image = cx
                .capture_screenshot(handle.into())
                .expect("Metal rendering");
            let scale = cx
                .update_window(handle.into(), |_, window, _| {
                    image.width() as f32 / window.viewport_size().width.as_f32()
                })
                .unwrap();
            for (id, token) in roles(&tokens) {
                let bounds = cx
                    .update_window(handle.into(), |_, window, _| window.find(id).bounds())
                    .unwrap();
                let region = (
                    (bounds.origin.x.as_f32() * scale) as u32,
                    (bounds.origin.y.as_f32() * scale) as u32,
                    ((bounds.origin.x + bounds.size.width).as_f32() * scale) as u32,
                    ((bounds.origin.y + bounds.size.height).as_f32() * scale) as u32,
                );
                let drawn = dominant(&image, region);
                assert!(
                    near(drawn, bytes(token)),
                    "{id} in {preset:?} {}: drawn {drawn:?}, its token is {:?}",
                    if dark { "dark" } else { "light" },
                    bytes(token)
                );
            }
        }
    }
}

/// `auto` goes with the system's appearance as it changes; `dark` and
/// `light` stay what they are.
pub(crate) fn auto_follows_the_system(mut cx: HeadlessAppContext) {
    cx.update(|cx| {
        theme::choose(ThemeChoice::Auto, WindowAppearance::Light, None, cx);
        assert!(!theme::tokens(cx).dark, "auto starts with the system");
        assert!(theme::follow_system(WindowAppearance::Dark, None, cx));
        assert!(theme::tokens(cx).dark, "the system went dark, so does auto");
        assert!(theme::follow_system(
            WindowAppearance::VibrantLight,
            None,
            cx
        ));
        assert!(!theme::tokens(cx).dark);

        theme::choose(ThemeChoice::Light, WindowAppearance::Dark, None, cx);
        assert!(!theme::tokens(cx).dark, "light ignores a dark system");
        assert!(!theme::follow_system(WindowAppearance::Dark, None, cx));
        assert!(!theme::tokens(cx).dark);

        theme::choose(ThemeChoice::Dark, WindowAppearance::Light, None, cx);
        assert!(theme::tokens(cx).dark, "dark ignores a light system");
        assert!(!theme::follow_system(WindowAppearance::Light, None, cx));
        assert!(theme::tokens(cx).dark);
        assert_eq!(theme::chosen(cx), ThemeChoice::Dark);
    });
}

/// A look put in force reaches gpui-kit and the tokens in both modes without
/// the theme registry: the face, the tokens of the preset in the mode on
/// show, and the mode switch, which keeps the look.
pub(crate) fn a_look_reaches_the_window(mut cx: HeadlessAppContext) {
    cx.update(|cx| {
        assert_eq!(
            *theme::look(cx),
            AppearanceLook::default(),
            "install starts there"
        );
        assert_eq!(theme::sans(cx), "Inter");
        assert_eq!(*theme::tokens(cx), Tokens::dark());

        for preset in ThemePreset::ALL {
            theme::apply(AppearanceLook::of(preset).with_font(Font::System), None, cx);
            assert_eq!(theme::sans(cx), ".SystemUIFont", "{preset:?}");
            assert_eq!(theme::mono(cx), "Geist Mono", "code keeps its face");
            assert_eq!(*theme::tokens(cx), theme::presets::tokens(preset, true));
            // The mode on show survives a new look, and a new mode keeps it.
            theme::set_dark(false, None, cx);
            assert_eq!(*theme::tokens(cx), theme::presets::tokens(preset, false));
            assert_eq!(theme::sans(cx), ".SystemUIFont");
            theme::apply(AppearanceLook::of(preset), None, cx);
            assert_eq!(theme::sans(cx), "Inter");
            assert_eq!(*theme::tokens(cx), theme::presets::tokens(preset, false));
            theme::set_dark(true, None, cx);
            assert_eq!(*theme::tokens(cx), theme::presets::tokens(preset, true));
        }

        assert!(theme::font_installed("Inter", cx), "an embedded face");
        assert!(!theme::font_installed("No Such Face Installed", cx));
    });
}

/// A text size put in force reaches the tokens in both modes and the
/// library's rem (its inputs and selects are in rems), and a colour change
/// after it keeps it.
pub(crate) fn a_size_reaches_the_window(mut cx: HeadlessAppContext) {
    cx.update(|cx| {
        assert_eq!(theme::tokens(cx).size, TextSize::DEFAULT);
        assert_eq!(theme::rem(cx), 13., "today's rem");
        for px in TextSize::RANGE {
            let size = TextSize::new(px).expect("in range");
            theme::apply(AppearanceLook::default().with_size(size), None, cx);
            assert_eq!(theme::tokens(cx).size, size, "{px}");
            assert_eq!(theme::look(cx).size(), size, "{px}");
            assert_eq!(theme::rem(cx), size.rem(), "the rem at {px}");
            theme::set_dark(false, None, cx);
            assert_eq!(theme::tokens(cx).size, size, "{px}, light");
            assert_eq!(theme::rem(cx), size.rem(), "the rem at {px}, light");
            theme::set_dark(true, None, cx);
        }
        assert_eq!(theme::rem(cx), 16., "17 px text is a 16 px rem");
        let look = theme::look(cx).clone().with_preset(ThemePreset::Flexoki);
        theme::apply(look, None, cx);
        assert_eq!(theme::tokens(cx).size, TextSize::MAX, "a preset keeps it");
        theme::apply(AppearanceLook::default(), None, cx);
        assert_eq!(theme::rem(cx), 13., "and the default puts it back");
    });
}

/// Which part of an element's bounds a colour is read from.
#[derive(Clone, Copy)]
pub(crate) enum Part {
    /// All of it.
    Whole,
    /// The left strip of this many logical px (a row's icon column).
    Left(f32),
    /// The top strip of this many logical px (a block's title line).
    Top(f32),
    /// The top left corner, this wide and this high in logical px (a head's
    /// icon, short of the rule under it).
    Corner(f32, f32),
}

/// The colour of the ink in `region`: the most common colour that is not the
/// ground (the most common one) nor a blend of it with ink at the edge of a
/// stroke.
fn ink(image: &image::RgbaImage, region: (u32, u32, u32, u32)) -> [u8; 3] {
    let (left, top, right, bottom) = region;
    let mut counts: HashMap<[u8; 3], usize> = HashMap::new();
    for y in top..bottom.min(image.height()) {
        for x in left..right.min(image.width()) {
            let pixel = image.get_pixel(x, y).0;
            *counts.entry([pixel[0], pixel[1], pixel[2]]).or_default() += 1;
        }
    }
    let ground = counts
        .iter()
        .max_by_key(|(_, count)| **count)
        .map(|(colour, _)| *colour)
        .expect("a region with pixels");
    counts
        .into_iter()
        .filter(|(colour, _)| {
            colour
                .iter()
                .zip(ground)
                .map(|(got, want)| u32::from(got.abs_diff(want)))
                .sum::<u32>()
                > 60
        })
        .max_by_key(|(_, count)| *count)
        .map_or(ground, |(colour, _)| colour)
}

/// Each element is drawn in the colour of the role it is for, in the theme in
/// force: the same table is read in dark and in light (the boards run in
/// both), so an element that took one role in dark and another in light fails.
pub(crate) fn drawn_in_roles(
    cx: &mut HeadlessAppContext,
    handle: gpui_kit::WindowHandle<gpui_kit::component::Root>,
    checks: &[(gpui_kit::ElementId, Part, Role)],
) {
    let tokens = cx.update(|cx| *theme::tokens(cx));
    let image = cx
        .capture_screenshot(handle.into())
        .expect("Metal rendering");
    let scale = cx
        .update_window(handle.into(), |_, window, _| {
            image.width() as f32 / window.viewport_size().width.as_f32()
        })
        .unwrap();
    for (id, part, role) in checks {
        let bounds = cx
            .update_window(handle.into(), |_, window, _| {
                window.find(id.clone()).bounds()
            })
            .unwrap();
        let (x, y) = (bounds.origin.x.as_f32(), bounds.origin.y.as_f32());
        let (width, height) = (bounds.size.width.as_f32(), bounds.size.height.as_f32());
        let (width, height) = match part {
            Part::Whole => (width, height),
            Part::Left(strip) => (strip.min(width), height),
            Part::Top(strip) => (width, strip.min(height)),
            Part::Corner(wide, high) => (wide.min(width), high.min(height)),
        };
        let region = (
            (x * scale) as u32,
            (y * scale) as u32,
            ((x + width) * scale) as u32,
            ((y + height) * scale) as u32,
        );
        let drawn = ink(&image, region);
        let wanted = bytes(tokens.of(*role));
        assert!(
            drawn
                .iter()
                .zip(wanted)
                .all(|(left, right)| left.abs_diff(right) <= 6),
            "{id:?} in {}: drawn {drawn:?}, {role:?} is {wanted:?}",
            if tokens.dark { "dark" } else { "light" }
        );
    }
}

/// How many pixels of the element `id` are drawn in the colour of `role`, give
/// or take a few steps a channel: what tells a few letters in `glint` from the
/// text around them, which `ink` (the most common colour) cannot.
pub(crate) fn shows_role(
    cx: &mut HeadlessAppContext,
    handle: gpui_kit::WindowHandle<gpui_kit::component::Root>,
    id: gpui_kit::ElementId,
    role: Role,
) -> usize {
    let tokens = cx.update(|cx| *theme::tokens(cx));
    let image = cx
        .capture_screenshot(handle.into())
        .expect("Metal rendering");
    let scale = cx
        .update_window(handle.into(), |_, window, _| {
            image.width() as f32 / window.viewport_size().width.as_f32()
        })
        .unwrap();
    let bounds = cx
        .update_window(handle.into(), |_, window, _| window.find(id).bounds())
        .unwrap();
    let (x, y) = (bounds.origin.x.as_f32(), bounds.origin.y.as_f32());
    let (width, height) = (bounds.size.width.as_f32(), bounds.size.height.as_f32());
    let wanted = bytes(tokens.of(role));
    let mut found = 0;
    for py in (y * scale) as u32..((y + height) * scale) as u32 {
        for px in (x * scale) as u32..((x + width) * scale) as u32 {
            let pixel = image.get_pixel(px, py).0;
            if wanted
                .iter()
                .zip(pixel)
                .all(|(left, right)| left.abs_diff(right) <= 10)
            {
                found += 1;
            }
        }
    }
    found
}

/// Whether the element `id` draws nothing but its ground: every pixel of it is
/// the colour of its first, give or take a step a channel.
pub(crate) fn is_blank(
    cx: &mut HeadlessAppContext,
    handle: gpui_kit::WindowHandle<gpui_kit::component::Root>,
    id: gpui_kit::ElementId,
) -> bool {
    let image = cx
        .capture_screenshot(handle.into())
        .expect("Metal rendering");
    let scale = cx
        .update_window(handle.into(), |_, window, _| {
            image.width() as f32 / window.viewport_size().width.as_f32()
        })
        .unwrap();
    let bounds = cx
        .update_window(handle.into(), |_, window, _| window.find(id).bounds())
        .unwrap();
    let (x, y) = (bounds.origin.x.as_f32(), bounds.origin.y.as_f32());
    let (width, height) = (bounds.size.width.as_f32(), bounds.size.height.as_f32());
    let (left, top) = ((x * scale) as u32, (y * scale) as u32);
    let ground = image.get_pixel(left, top).0;
    (top..((y + height) * scale) as u32).all(|py| {
        (left..((x + width) * scale) as u32).all(|px| {
            let pixel = image.get_pixel(px, py).0;
            ground
                .iter()
                .zip(pixel)
                .all(|(got, want)| got.abs_diff(want) <= 2)
        })
    })
}

/// A view that draws every icon in a row, each in an element of its own.
struct Probe;

impl gpui_kit::Render for Probe {
    fn render(
        &mut self,
        _window: &mut gpui_kit::Window,
        cx: &mut gpui_kit::Context<Self>,
    ) -> impl gpui_kit::IntoElement {
        use gpui_kit::TestSupportExt as _;
        use gpui_kit::{div, px, InteractiveElement as _, ParentElement as _, Styled as _};
        let tokens = *theme::tokens(cx);
        let glyphs = lulu_app::icons::Glyph::ALL
            .iter()
            .enumerate()
            .map(|(at, glyph)| {
                div()
                    .id(("glyph", at))
                    .test_support()
                    .child(glyph.icon(&tokens))
            });
        let chromes = lulu_app::icons::Chrome::ALL
            .iter()
            .enumerate()
            .map(|(at, chrome)| {
                div()
                    .id(("chrome", at))
                    .test_support()
                    .child(chrome.painted(tokens.text))
            });
        let pages = lulu_app::icons::PageIcon::ALL
            .iter()
            .enumerate()
            .map(|(at, page)| {
                div()
                    .id(("page", at))
                    .test_support()
                    .child(page.painted(tokens.muted))
            });
        let kinds = lulu_app::icons::TraceNodeKind::ALL
            .iter()
            .enumerate()
            .map(|(at, kind)| {
                div()
                    .id(("kind", at))
                    .test_support()
                    .child(kind.icon(&tokens))
            });
        gpui_kit::component::h_flex()
            .gap(px(8.))
            .p(px(12.))
            .children(
                glyphs
                    .chain(chromes)
                    .chain(pages)
                    .chain(kinds)
                    .map(gpui_kit::IntoElement::into_any_element),
            )
    }
}

/// `app.md` §5: an icon is drawn 14 px wide and high, in the window's own
/// rem (gpui-component's `small` size is 0.875 rem, 11.4 px at the theme's
/// 13 px, which is why the size is set in pixels).
pub(crate) fn icons_are_14_px(mut cx: HeadlessAppContext) {
    use gpui_kit::{px, size, AppContext as _};
    let handle = cx
        .open_window(size(px(1400.), px(120.)), |window, cx| {
            let probe = cx.new(|_| Probe);
            cx.new(|cx| gpui_kit::component::Root::new(probe, window, cx))
        })
        .unwrap();
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        for (name, count) in [
            ("glyph", lulu_app::icons::Glyph::ALL.len()),
            ("chrome", lulu_app::icons::Chrome::ALL.len()),
            ("page", lulu_app::icons::PageIcon::ALL.len()),
            ("kind", lulu_app::icons::TraceNodeKind::ALL.len()),
        ] {
            for at in 0..count {
                let bounds = window.find((name, at)).bounds();
                let (width, height) = (bounds.size.width.as_f32(), bounds.size.height.as_f32());
                assert!(
                    (width - lulu_app::icons::SIZE).abs() < 0.5
                        && (height - lulu_app::icons::SIZE).abs() < 0.5,
                    "{name} {at} is {width} × {height}, not 14 × 14"
                );
            }
        }
    })
    .unwrap();
}
