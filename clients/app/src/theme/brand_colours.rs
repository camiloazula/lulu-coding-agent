//! The colours of lulu's mark, the round neuron with two eyes (`app.md` §4):
//! brand, so they are the same orange whatever accent preset the person picks,
//! and kept here because this folder is the one place that names a colour.
//! `views::brand` draws the mark in them.
//!
//! The mark is three layers, each a one-colour drawing: the **outline** (the
//! soma and the limbs, drawn wide), the **body** (the same, narrower, laid
//! over it so that the outline is what shows round the edge) and the two
//! **eyes**. The critter on the running line (`crate::scene`) is drawn solid,
//! in the colours of [`Cast`]: orange, with its eyes cut out in the colour of
//! the ground, and the props it holds in the theme's text and muted.

use super::derive::mix;
use super::{Colour, Hex, Tokens};
use crate::scene::LayerPaint;

/// Lulu orange, the mark's outline and eyes, and the app icon's; the Lulu
/// preset's accent in a dark set is the same value (`presets` reads it here).
pub(super) const ORANGE: u32 = 0xff_7033;

/// The app icon's tile, and the ink of the mark's eyes in a light set; the
/// Lulu preset's dark ground is the same value.
pub(super) const INK: u32 = 0x16_1719;

/// How far the orange is mixed towards the ground to make the body of the
/// outlined mark in a dark set: on [`INK`] it comes to the icon's brown.
const BODY_SHARE: f32 = 0.85;

/// The app icon's tile (`#161719`): the ground of the About mark in either
/// set.
#[must_use]
pub fn tile() -> Colour {
    Hex::new(INK).colour()
}

/// The three colours the mark is drawn in.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BrandColours {
    /// The soma and limbs, drawn wide, so that this shows round the body.
    pub outline: Colour,
    /// The soma and limbs, narrower, over the outline.
    pub body: Colour,
    /// The two pill eyes.
    pub eyes: Colour,
}

impl BrandColours {
    /// The outlined mark on `ground` in the set `t`: in a dark set an orange
    /// outline and eyes round a body of the orange mixed 85 % towards the
    /// ground (the icon's brown on its tile); in a light set orange all
    /// through with the eyes in the ink, the logo's orange variant.
    #[must_use]
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    pub fn outlined(ground: Colour, t: &Tokens) -> Self {
        Self::outlined_in(ground, t.dark)
    }

    /// The outlined mark as the app icon draws it: a dark set's colours on
    /// the icon's tile, whichever set the window is in (About).
    #[must_use]
    pub fn icon() -> Self {
        Self::outlined_in(tile(), true)
    }

    fn outlined_in(ground: Colour, dark: bool) -> Self {
        if dark {
            Self {
                outline: orange(),
                body: mix(orange(), ground, BODY_SHARE),
                eyes: orange(),
            }
        } else {
            Self {
                outline: orange(),
                body: orange(),
                eyes: Hex::new(INK).colour(),
            }
        }
    }
}

/// The four colours the critter's scenes are drawn in (`crate::scene`, drawn
/// by `views::live_mark`): the brand's orange for the critter, its hands and
/// what it throws; the ground the line is on, which the eyes and what a prop
/// has cut out of it are drawn in; the theme's `text` for the prop a scene is
/// about and its `muted` for the furniture it stands on. The orange stays the
/// brand's whatever the accent; the rest reads in every preset, light and
/// dark.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Cast {
    pub orange: Colour,
    pub ground: Colour,
    pub text: Colour,
    pub muted: Colour,
}

impl Cast {
    /// The scene's colours on the line's ground in `t`.
    #[must_use]
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    pub fn on(t: &Tokens) -> Self {
        Self {
            orange: orange(),
            ground: t.bg,
            text: t.text,
            muted: t.muted,
        }
    }

    /// What a layer painted `paint` is drawn in, `opacity` of the way from
    /// nothing.
    #[must_use]
    pub fn paint(&self, paint: LayerPaint, opacity: f32) -> Colour {
        match paint {
            LayerPaint::Orange => self.orange,
            LayerPaint::Ground => self.ground,
            LayerPaint::Text => self.text,
            LayerPaint::Muted => self.muted,
        }
        .opacity(opacity)
    }
}

fn orange() -> Colour {
    Hex::new(ORANGE).colour()
}

#[cfg(test)]
mod tests {
    #![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    use super::*;

    /// A colour as the `0xrrggbb` it is drawn as.
    fn hex(colour: Colour) -> u32 {
        Hex::of(colour).0
    }

    #[test]
    fn a_dark_set_draws_the_icon_an_orange_outline_round_a_brown_body() {
        let mark = BrandColours::outlined(tile(), &Tokens::dark());
        assert_eq!(hex(mark.outline), ORANGE);
        assert_eq!(mark.eyes, mark.outline);
        // The icon's fill is #3a2218; the mix comes within a few steps of it.
        let body = hex(mark.body);
        for shift in [16, 8, 0] {
            let (got, want) = (body >> shift & 0xff, 0x3a_2218_u32 >> shift & 0xff);
            assert!(got.abs_diff(want) <= 6, "{body:06x}");
        }
        assert_eq!(BrandColours::icon(), mark);
    }

    #[test]
    fn a_light_set_draws_orange_through_with_ink_eyes() {
        let t = Tokens::light();
        let mark = BrandColours::outlined(t.sunk, &t);
        assert_eq!(hex(mark.outline), ORANGE);
        assert_eq!(hex(mark.body), ORANGE);
        assert_eq!(hex(mark.eyes), INK);
    }

    #[test]
    fn the_scene_is_orange_with_the_themes_text_and_muted_over_its_ground() {
        for t in [Tokens::dark(), Tokens::light()] {
            let cast = Cast::on(&t);
            assert_eq!(hex(cast.orange), ORANGE);
            assert_eq!(
                cast.ground, t.bg,
                "the eyes are cut out of the line's ground"
            );
            assert_eq!(cast.text, t.text);
            assert_eq!(cast.muted, t.muted);
            // Each paint is its colour, faded by its opacity.
            assert_eq!(cast.paint(LayerPaint::Orange, 1.), cast.orange);
            assert_eq!(cast.paint(LayerPaint::Ground, 1.), t.bg);
            assert_eq!(cast.paint(LayerPaint::Text, 1.), t.text);
            assert_eq!(cast.paint(LayerPaint::Muted, 1.), t.muted);
            assert!((cast.paint(LayerPaint::Text, 0.5).a - t.text.a * 0.5).abs() < 1e-6);
        }
    }

    #[test]
    fn the_orange_is_the_brands_whatever_the_accent() {
        let mut t = Tokens::dark();
        t.accent = Hex::new(0x00_ff00).colour();
        assert_eq!(hex(BrandColours::outlined(t.sunk, &t).eyes), ORANGE);
        assert_eq!(hex(Cast::on(&t).orange), ORANGE);
    }
}
