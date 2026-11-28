//! WCAG's measures of a colour, which the theme's floors are stated in
//! (`docs/design/app.md` §4): relative luminance and the contrast of two
//! colours. Colours here are opaque; an alpha is ignored.

use super::Colour;

/// WCAG 2's relative luminance of `colour`, from 0 (black) to 1 (white).
#[must_use]
pub fn luminance(colour: Colour) -> f32 {
    let rgb = colour.to_rgb();
    let linear = |channel: f32| {
        if channel <= 0.04045 {
            channel / 12.92
        } else {
            ((channel + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * linear(rgb.r) + 0.7152 * linear(rgb.g) + 0.0722 * linear(rgb.b)
}

/// WCAG 2's contrast ratio of two colours, from 1 (the same) to 21 (black on
/// white), the same whichever is the ground.
#[must_use]
pub fn contrast(a: Colour, b: Colour) -> f32 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unreadable_literal,
        reason = "each colour reads as `app.md` §4 writes it, `#rrggbb`"
    )]

    use super::super::Hex;
    use super::*;

    #[test]
    fn black_on_white_is_twenty_one_and_a_colour_on_itself_is_one() {
        let (black, white) = (Hex::new(0x000000).colour(), Hex::new(0xffffff).colour());
        assert!((contrast(black, white) - 21.0).abs() < 0.01);
        assert!((contrast(white, black) - 21.0).abs() < 0.01, "symmetric");
        let grey = Hex::new(0x717379).colour();
        assert!((contrast(grey, grey) - 1.0).abs() < 1e-6);
    }

    /// A value worked by hand: `#717379` on `#fafafa` is the 4.5:1 the light
    /// set's `muted` was raised to reach.
    #[test]
    fn the_light_muted_text_reads_on_the_light_ground() {
        let muted = Hex::new(0x717379).colour();
        let ground = Hex::new(0xfafafa).colour();
        let ratio = contrast(muted, ground);
        assert!((4.5..4.6).contains(&ratio), "{ratio}");
    }
}
