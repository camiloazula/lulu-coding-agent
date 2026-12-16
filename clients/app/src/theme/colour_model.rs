//! The colour picker's colour model: a colour as a hue, a saturation and a
//! value (`docs/design/app.md` §4, Adjustments), and what a place on the
//! picker's two surfaces means. The picker's view (`views/settings/picker.rs`)
//! names no colour; it asks for one here.
//!
//! A colour a `#rrggbb` holds is one point of this model, and a point of this
//! model is the nearest `#rrggbb`. The model keeps what a `#rrggbb` forgets: a
//! grey has a hue and black has a saturation, so a handle that is dragged
//! through them comes out where it went in.

use gpui_kit::{linear_color_stop, linear_gradient, transparent_black, Background};

use super::derive::{contrast, serves};
use super::{Colour, Hex};

/// How many times a search for the edge of what a mode serves halves its
/// span: far under the step of one byte.
const SEARCH: u32 = 24;

/// A colour as hue, saturation and value, each from 0 to 1: the hue is the
/// turn round the strip (0 and 1 are both red), saturation runs left to right
/// and value bottom to top on the square.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Hsv {
    pub hue: f32,
    pub saturation: f32,
    pub value: f32,
}

impl Hsv {
    /// Where `hex` sits in the model. A grey has no hue and black no
    /// saturation; they are given 0.
    #[must_use]
    pub fn of(hex: Hex) -> Self {
        let byte = |shift: u32| (hex.0 >> shift & 0xff) as u8;
        let (red, green, blue) = (byte(16), byte(8), byte(0));
        let top = red.max(green).max(blue);
        let spread = f32::from(top - red.min(green).min(blue));
        let gap = |from: u8, to: u8| (f32::from(from) - f32::from(to)) / spread;
        let sector = if spread == 0. {
            0.
        } else if top == red {
            gap(green, blue).rem_euclid(6.)
        } else if top == green {
            gap(blue, red) + 2.
        } else {
            gap(red, green) + 4.
        };
        let top = f32::from(top);
        Self {
            hue: sector / 6.,
            saturation: if top == 0. { 0. } else { spread / top },
            value: top / 255.,
        }
    }

    /// The nearest `#rrggbb`.
    #[must_use]
    pub fn hex(self) -> Hex {
        let Self {
            hue,
            saturation,
            value,
        } = self;
        let at = |channel: f32| {
            let place = (channel + hue.rem_euclid(1.) * 6.) % 6.;
            value - value * saturation * place.min(4. - place).clamp(0., 1.)
        };
        Hex::of_rgb(at(5.), at(3.), at(1.))
    }

    /// This point, moved to `hex` when it is not already there. Hue is kept
    /// across a grey and a black, and saturation across a black, which a
    /// `#rrggbb` cannot say; where `hex` is that very colour nothing moves,
    /// so the handle does not creep as the colour is drawn again.
    #[must_use]
    pub fn following(self, hex: Hex) -> Self {
        if self.hex() == hex {
            return self;
        }
        let to = Self::of(hex);
        Self {
            hue: if to.saturation == 0. || to.value == 0. {
                self.hue
            } else {
                to.hue
            },
            saturation: if to.value == 0. {
                self.saturation
            } else {
                to.saturation
            },
            value: to.value,
        }
    }

    /// The point at `x` and `y` on the square, each from 0 to 1 and clamped,
    /// from the top left: saturation grows to the right and value to the top.
    /// The hue stays.
    #[must_use]
    pub fn at_square(self, x: f32, y: f32) -> Self {
        Self {
            saturation: x.clamp(0., 1.),
            value: 1. - y.clamp(0., 1.),
            ..self
        }
    }

    /// The point at `x` on the hue strip, from 0 to 1 and clamped, from the
    /// left. Saturation and value stay.
    #[must_use]
    pub fn at_strip(self, x: f32) -> Self {
        Self {
            hue: x.clamp(0., 1.),
            ..self
        }
    }

    /// The point moved by `ds` in saturation, `dv` in value and `dh` in hue,
    /// each stopping at its end (a hue does not wrap, as the strip does not).
    #[must_use]
    pub fn nudged(self, ds: f32, dv: f32, dh: f32) -> Self {
        Self {
            hue: (self.hue + dh).clamp(0., 1.),
            saturation: (self.saturation + ds).clamp(0., 1.),
            value: (self.value + dv).clamp(0., 1.),
        }
    }

    /// The nearest point that `dark`'s mode serves as a background
    /// ([`serves`]), this one when it is served. Dark moves straight down in
    /// value (black always serves). Light moves up in value while the top
    /// edge is served at this saturation, and otherwise left along the top
    /// edge towards white, which always serves. The hue stays. What comes out
    /// serves as the `#rrggbb` it draws as.
    #[must_use]
    pub fn served(self, dark: bool) -> Self {
        let fits = |at: Self| serves(at.hex(), dark);
        if fits(self) {
            return self;
        }
        // From a place on `line` that does not serve to one that does, the
        // nearest to the first that serves.
        let nearest = |line: &dyn Fn(f32) -> Self, from: f32, to: f32| {
            let (mut bad, mut good) = (from, to);
            for _ in 0..SEARCH {
                let middle = f32::midpoint(bad, good);
                if fits(line(middle)) {
                    good = middle;
                } else {
                    bad = middle;
                }
            }
            line(good)
        };
        let up = |value: f32| Self { value, ..self };
        let left = |saturation: f32| Self {
            saturation,
            value: 1.,
            ..self
        };
        if dark {
            nearest(&up, self.value, 0.)
        } else if fits(up(1.)) {
            nearest(&up, self.value, 1.)
        } else {
            nearest(&left, self.saturation, 0.)
        }
    }
}

/// One two-stop gradient the picker draws: the stops, and the CSS angle of
/// its line (90 runs left to right, 180 top to bottom). GPUI's gradient has
/// exactly two stops, so each surface is a stack of these.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ramp {
    pub angle: f32,
    pub from: Colour,
    pub to: Colour,
}

impl Ramp {
    /// The paint for a div's background.
    #[must_use]
    pub fn paint(self) -> Background {
        linear_gradient(
            self.angle,
            linear_color_stop(self.from, 0.),
            linear_color_stop(self.to, 1.),
        )
    }
}

/// What the saturation and value square is made of at `hue` (0 to 1), the
/// first under the second: white to the pure hue from left to right, then
/// nothing to black from top to bottom, so every point is the exact colour
/// the model says. The upper one fades from transparent black, never from
/// transparent white, which would tint the middle grey.
#[must_use]
pub fn square_ramps(hue: f32) -> [Ramp; 2] {
    [
        Ramp {
            angle: 90.,
            from: Hex::new(0xff_ffff).colour(),
            to: pure(hue),
        },
        Ramp {
            angle: 180.,
            from: transparent_black(),
            to: Hex::new(0).colour(),
        },
    ]
}

/// [`square_ramps`] as the paints to stack, the first under the second.
#[must_use]
pub fn square(hue: f32) -> [Background; 2] {
    square_ramps(hue).map(Ramp::paint)
}

/// What the hue strip is made of, from left to right: red to yellow to green
/// to cyan to blue to magenta and back to red, one two-stop ramp for each
/// sixth of its width.
#[must_use]
pub fn strip_ramps() -> [Ramp; 6] {
    std::array::from_fn(|sixth| Ramp {
        angle: 90.,
        from: pure(sixth as f32 / 6.),
        to: pure((sixth + 1) as f32 / 6.),
    })
}

/// [`strip_ramps`] as paints, each to be drawn in a sixth of the strip.
#[must_use]
pub fn strip() -> [Background; 6] {
    strip_ramps().map(Ramp::paint)
}

/// The colour of `hue` (0 to 1) at full saturation and value: what the strip
/// shows at that hue and what its handle is filled with.
#[must_use]
pub fn pure(hue: f32) -> Colour {
    Hsv {
        hue,
        saturation: 1.,
        value: 1.,
    }
    .hex()
    .colour()
}

/// The border of a handle over `under`: white or black, whichever is the
/// more contrast, so it shows on any colour it is dragged to.
#[must_use]
pub fn ring(under: Hex) -> Colour {
    let (white, black) = (Hex::new(0xff_ffff).colour(), Hex::new(0).colour());
    if contrast(white, under.colour()) >= contrast(black, under.colour()) {
        white
    } else {
        black
    }
}

#[cfg(test)]
mod tests;
