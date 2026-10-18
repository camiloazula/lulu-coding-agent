//! The two themes (`docs/design/app.md` §4): every element has the same role
//! in dark and light, and `ui.theme: auto` follows the system.

use std::collections::HashMap;

use agent::config::ThemeChoice;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{HeadlessAppContext, WindowAppearance};
use lulu_app::theme::{self, Colour, Tokens};

/// The elements whose fill is a token, and the token (`app.md` §4's table
/// names each role): the same table is read for both themes, so an element
/// that took one token in dark and another in light fails.
fn roles(t: &Tokens) -> [(&'static str, Colour); 4] {
    [
        ("sidebar", t.sunk),
        ("transcript", t.bg),
        ("composer", t.surface),
        ("send", t.accent),
    ]
}

/// The colour most of the pixels of `region` have, as `[r, g, b]`.
fn dominant(image: &image::RgbaImage, region: (u32, u32, u32, u32)) -> [u8; 3] {
    let (left, top, right, bottom) = region;
    let mut counts: HashMap<[u8; 3], usize> = HashMap::new();
    for y in (top..bottom.min(image.height())).step_by(3) {
        for x in (left..right.min(image.width())).step_by(3) {
            let p = image.get_pixel(x, y).0;
            *counts.entry([p[0], p[1], p[2]]).or_default() += 1;
        }
    }
    counts
        .into_iter()
        .max_by_key(|(_, count)| *count)
        .map(|(colour, _)| colour)
        .expect("a region with pixels")
}

fn bytes(colour: Colour) -> [u8; 3] {
    let rgba = colour.to_rgb();
    let byte = |v: f32| (v * 255.0).round() as u8;
    [byte(rgba.r), byte(rgba.g), byte(rgba.b)]
}

fn near(a: [u8; 3], b: [u8; 3]) -> bool {
    a.iter().zip(b).all(|(a, b)| a.abs_diff(b) <= 3)
}

/// Each element of the window is drawn in its token's colour in the dark
/// theme and in its token's colour in the light one: the role is the same.
pub(crate) fn roles_agree_in_both_themes(context: impl Fn() -> HeadlessAppContext) {
    for dark in [true, false] {
        let mut cx = context();
        if !dark {
            cx.update(|cx| theme::set_dark(false, None, cx));
        }
        let tokens = if dark {
            Tokens::dark()
        } else {
            Tokens::light()
        };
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
                "{id} in {}: drawn {drawn:?}, its token is {:?}",
                if dark { "dark" } else { "light" },
                bytes(token)
            );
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
