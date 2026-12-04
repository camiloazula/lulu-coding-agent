//! The colours of lulu's mark, the round neuron with two eyes (`app.md` §4):
//! brand, so they are the same orange whatever accent preset the person picks,
//! and kept here because this folder is the one place that names a colour.
//! `views::brand` draws the mark in them.
//!
//! The mark is three layers, each a one-colour drawing: the **outline** (the
//! soma and the limbs, drawn wide), the **body** (the same, narrower, laid
//! over it so that the outline is what shows round the edge) and the two
//! **eyes**. The small **solid** variant has no outline: the body is the
//! orange and the eyes are cut out, in the colour of the ground.

use super::derive::mix;
use super::{Colour, Hex, Tokens};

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

/// The three colours the mark is drawn in. A layer that is `None` is not
/// drawn.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Mark {
    /// The soma and limbs, drawn wide, so that this shows round the body.
    pub outline: Option<Colour>,
    /// The soma and limbs, narrower, over the outline.
    pub body: Colour,
    /// The two pill eyes.
    pub eyes: Colour,
}

impl Mark {
    /// The outlined mark on `ground` in the set `t`: in a dark set an orange
    /// outline and eyes round a body of the orange mixed 85 % towards the
    /// ground (the icon's brown on its tile); in a light set orange all
    /// through with the eyes in the ink, the logo's orange variant.
    #[must_use]
    pub fn outlined(ground: Colour, t: &Tokens) -> Self {
        Self::outlined_in(ground, t.dark)
    }

    /// The outlined mark as the app icon draws it: a dark set's colours on
    /// the icon's tile, whichever set the window is in (About).
    #[must_use]
    pub fn icon() -> Self {
        Self::outlined_in(tile(), true)
    }

    /// The small solid mark on `ground`: orange, with the eyes cut out in
    /// the ground's colour.
    #[must_use]
    pub fn solid(ground: Colour) -> Self {
        Self {
            outline: None,
            body: orange(),
            eyes: ground,
        }
    }

    fn outlined_in(ground: Colour, dark: bool) -> Self {
        if dark {
            Self {
                outline: Some(orange()),
                body: mix(orange(), ground, BODY_SHARE),
                eyes: orange(),
            }
        } else {
            Self {
                outline: Some(orange()),
                body: orange(),
                eyes: Hex::new(INK).colour(),
            }
        }
    }
}

fn orange() -> Colour {
    Hex::new(ORANGE).colour()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A colour as the `0xrrggbb` it is drawn as.
    fn hex(colour: Colour) -> u32 {
        Hex::of(colour).0
    }

    #[test]
    fn a_dark_set_draws_the_icon_an_orange_outline_round_a_brown_body() {
        let mark = Mark::outlined(tile(), &Tokens::dark());
        assert_eq!(mark.outline.map(hex), Some(ORANGE));
        assert_eq!(mark.eyes, mark.outline.unwrap());
        // The icon's fill is #3a2218; the mix comes within a few steps of it.
        let body = hex(mark.body);
        for shift in [16, 8, 0] {
            let (got, want) = (body >> shift & 0xff, 0x3a_2218_u32 >> shift & 0xff);
            assert!(got.abs_diff(want) <= 6, "{body:06x}");
        }
        assert_eq!(Mark::icon(), mark);
    }

    #[test]
    fn a_light_set_draws_orange_through_with_ink_eyes() {
        let t = Tokens::light();
        let mark = Mark::outlined(t.sunk, &t);
        assert_eq!(mark.outline.map(hex), Some(ORANGE));
        assert_eq!(hex(mark.body), ORANGE);
        assert_eq!(hex(mark.eyes), INK);
    }

    #[test]
    fn the_solid_mark_has_no_outline_and_eyes_the_colour_of_the_ground() {
        for t in [Tokens::dark(), Tokens::light()] {
            let mark = Mark::solid(t.sunk);
            assert_eq!(mark.outline, None);
            assert_eq!(hex(mark.body), ORANGE);
            assert_eq!(mark.eyes, t.sunk);
        }
    }

    #[test]
    fn the_orange_is_the_brands_whatever_the_accent() {
        let mut t = Tokens::dark();
        t.accent = Hex::new(0x00_ff00).colour();
        assert_eq!(hex(Mark::outlined(t.sunk, &t).eyes), ORANGE);
        assert_eq!(hex(Mark::solid(t.sunk).body), ORANGE);
    }
}
