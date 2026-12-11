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
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub struct Hsv {
    pub h: f32,
    pub s: f32,
    pub v: f32,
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
            h: sector / 6.,
            s: if top == 0. { 0. } else { spread / top },
            v: top / 255.,
        }
    }

    /// The nearest `#rrggbb`.
    #[must_use]
    pub fn hex(self) -> Hex {
        let Self {
            h: hue,
            s: saturation,
            v: value,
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
            h: if to.s == 0. || to.v == 0. {
                self.h
            } else {
                to.h
            },
            s: if to.v == 0. { self.s } else { to.s },
            v: to.v,
        }
    }

    /// The point at `x` and `y` on the square, each from 0 to 1 and clamped,
    /// from the top left: saturation grows to the right and value to the top.
    /// The hue stays.
    #[must_use]
    pub fn at_square(self, x: f32, y: f32) -> Self {
        Self {
            s: x.clamp(0., 1.),
            v: 1. - y.clamp(0., 1.),
            ..self
        }
    }

    /// The point at `x` on the hue strip, from 0 to 1 and clamped, from the
    /// left. Saturation and value stay.
    #[must_use]
    pub fn at_strip(self, x: f32) -> Self {
        Self {
            h: x.clamp(0., 1.),
            ..self
        }
    }

    /// The point moved by `ds` in saturation, `dv` in value and `dh` in hue,
    /// each stopping at its end (a hue does not wrap, as the strip does not).
    #[must_use]
    pub fn nudged(self, ds: f32, dv: f32, dh: f32) -> Self {
        Self {
            h: (self.h + dh).clamp(0., 1.),
            s: (self.s + ds).clamp(0., 1.),
            v: (self.v + dv).clamp(0., 1.),
        }
    }

    /// The nearest point that `dark`'s mode serves as a background
    /// ([`serves`]), this one when it is served. Dark moves straight down in
    /// value (black always serves). Light moves up in value while the top
    /// edge is served at this saturation, and otherwise left along the top
    /// edge towards white, which always serves. The hue stays. What comes out
    /// serves as the `#rrggbb` it draws as.
    #[must_use]
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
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
        let up = |v: f32| Self { v, ..self };
        let left = |s: f32| Self { s, v: 1., ..self };
        if dark {
            nearest(&up, self.v, 0.)
        } else if fits(up(1.)) {
            nearest(&up, self.v, 1.)
        } else {
            nearest(&left, self.s, 0.)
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
        h: hue,
        s: 1.,
        v: 1.,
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
mod tests {
    #![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    use agent::config::ThemePreset;

    use super::super::presets::palette;
    use super::*;

    fn hex(rgb: u32) -> Hex {
        Hex::new(rgb)
    }

    /// Every colour of every preset, in both modes.
    fn preset_colours() -> Vec<Hex> {
        let mut found = Vec::new();
        for preset in ThemePreset::ALL {
            for dark in [true, false] {
                let p = palette(preset, dark);
                found.extend([
                    p.bg,
                    p.sunk,
                    p.surface,
                    p.line,
                    p.text,
                    p.muted,
                    p.hint,
                    p.accent,
                    p.glint,
                    p.ok,
                    p.warn,
                    p.err,
                    p.ahead,
                    p.mode_manual,
                    p.mode_auto,
                    p.mode_bypass,
                    p.tag_path,
                    p.chip_image,
                    p.chip_paste,
                ]);
            }
        }
        found
    }

    #[test]
    fn a_preset_colour_survives_the_model() {
        let colours = preset_colours();
        assert!(colours.len() > 100);
        for colour in colours {
            assert_eq!(Hsv::of(colour).hex(), colour, "{colour}");
        }
    }

    #[test]
    fn a_seeded_run_of_colours_survives_the_model() {
        let mut state = 0x9e37_79b9_7f4a_7c15_u64;
        for _ in 0..200_000 {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            let colour = hex((state >> 24) as u32);
            assert_eq!(Hsv::of(colour).hex(), colour, "{colour}");
        }
        for edge in [
            0x00_0000, 0xff_ffff, 0xff_0000, 0x00_ff00, 0x00_00ff, 0x80_8080,
        ] {
            assert_eq!(Hsv::of(hex(edge)).hex(), hex(edge), "{edge:06x}");
        }
    }

    #[test]
    fn the_primaries_sit_where_the_strip_puts_them() {
        for (rgb, h) in [
            (0xff_0000, 0.),
            (0xff_ff00, 1. / 6.),
            (0x00_ff00, 2. / 6.),
            (0x00_ffff, 3. / 6.),
            (0x00_00ff, 4. / 6.),
            (0xff_00ff, 5. / 6.),
        ] {
            let at = Hsv::of(hex(rgb));
            assert!((at.h - h).abs() < 1e-6, "{rgb:06x}: {}", at.h);
            assert_eq!((at.s, at.v), (1., 1.));
        }
    }

    #[test]
    fn a_grey_and_a_black_have_no_hue_or_saturation_to_give() {
        assert_eq!(Hsv::of(hex(0x80_8080)).s, 0.);
        assert_eq!(Hsv::of(hex(0x00_0000)).s, 0.);
        assert_eq!(Hsv::of(hex(0x00_0000)).v, 0.);
        assert_eq!(Hsv::of(hex(0xff_ffff)).v, 1.);
    }

    #[test]
    fn the_square_has_white_the_hue_and_black_in_its_corners() {
        let at = Hsv {
            h: 0.6,
            s: 0.3,
            v: 0.3,
        };
        assert_eq!(at.at_square(0., 0.).hex(), hex(0xff_ffff));
        assert_eq!(
            at.at_square(1., 0.).hex(),
            Hsv {
                h: 0.6,
                s: 1.,
                v: 1.
            }
            .hex()
        );
        assert_eq!(at.at_square(0., 1.).hex(), hex(0));
        assert_eq!(at.at_square(1., 1.).hex(), hex(0));
        assert_eq!(at.at_square(0.4, 0.7).h, 0.6, "the hue stays");
    }

    #[test]
    fn a_place_off_the_square_is_the_nearest_edge() {
        let at = Hsv {
            h: 0.1,
            s: 0.5,
            v: 0.5,
        };
        assert_eq!(at.at_square(-3., 9.), at.at_square(0., 1.));
        assert_eq!(at.at_square(9., -3.), at.at_square(1., 0.));
        assert_eq!(
            at.at_square(f32::NEG_INFINITY, f32::INFINITY),
            at.at_square(0., 1.)
        );
    }

    #[test]
    fn the_strip_moves_the_hue_and_nothing_else() {
        let at = Hsv {
            h: 0.1,
            s: 0.5,
            v: 0.25,
        };
        let to = at.at_strip(0.75);
        assert_eq!((to.h, to.s, to.v), (0.75, 0.5, 0.25));
        assert_eq!(at.at_strip(-1.).h, 0.);
        assert_eq!(at.at_strip(2.).h, 1.);
        assert_eq!(
            at.at_strip(1.).hex(),
            at.at_strip(0.).hex(),
            "both ends are red"
        );
    }

    #[test]
    fn the_strip_stops_are_the_pure_colours() {
        for (k, rgb) in [
            0xff_0000, 0xff_ff00, 0x00_ff00, 0x00_ffff, 0x00_00ff, 0xff_00ff, 0xff_0000,
        ]
        .into_iter()
        .enumerate()
        {
            let at = Hsv {
                h: k as f32 / 6.,
                s: 1.,
                v: 1.,
            };
            assert_eq!(at.hex(), hex(rgb), "stop {k}");
        }
    }

    #[test]
    fn following_the_colour_it_is_keeps_every_part() {
        let at = Hsv {
            h: 0.42,
            s: 0.0,
            v: 0.5,
        };
        assert_eq!(at.following(at.hex()), at, "a grey keeps its hue");
        let black = Hsv {
            h: 0.42,
            s: 0.7,
            v: 0.,
        };
        assert_eq!(black.following(hex(0)), black, "a black keeps both");
        let colour = Hsv {
            h: 0.42,
            s: 0.7,
            v: 0.9,
        };
        assert_eq!(colour.following(colour.hex()), colour);
    }

    #[test]
    fn following_another_colour_moves_to_it_and_keeps_what_it_cannot_say() {
        let at = Hsv {
            h: 0.42,
            s: 0.7,
            v: 0.9,
        };
        let grey = at.following(hex(0x80_8080));
        assert_eq!((grey.h, grey.s), (0.42, 0.), "a grey keeps the hue");
        assert_eq!(grey.hex(), hex(0x80_8080));
        let black = at.following(hex(0));
        assert_eq!(
            (black.h, black.s, black.v),
            (0.42, 0.7, 0.),
            "a black keeps both"
        );
        let red = at.following(hex(0xff_0000));
        assert_eq!(red.hex(), hex(0xff_0000));
        assert!(red.h.abs() < 1e-6);
    }

    #[test]
    fn nudging_moves_each_part_and_stops_at_its_ends() {
        let at = Hsv {
            h: 0.5,
            s: 0.5,
            v: 0.5,
        };
        let moved = at.nudged(0.1, -0.1, 0.25);
        assert!((moved.s - 0.6).abs() < 1e-6);
        assert!((moved.v - 0.4).abs() < 1e-6);
        assert!((moved.h - 0.75).abs() < 1e-6);
        let top = Hsv {
            h: 1.,
            s: 1.,
            v: 1.,
        }
        .nudged(0.5, 0.5, 0.5);
        assert_eq!((top.h, top.s, top.v), (1., 1., 1.));
        let bottom = Hsv {
            h: 0.,
            s: 0.,
            v: 0.,
        }
        .nudged(-0.5, -0.5, -0.5);
        assert_eq!((bottom.h, bottom.s, bottom.v), (0., 0., 0.));
    }

    /// Every point of a grid over the hue strip and the square.
    fn grid() -> impl Iterator<Item = Hsv> {
        (0..=24).flat_map(|h| {
            (0..=20).flat_map(move |s| {
                (0..=20).map(move |v| Hsv {
                    h: h as f32 / 24.,
                    s: s as f32 / 20.,
                    v: v as f32 / 20.,
                })
            })
        })
    }

    #[test]
    fn a_served_point_is_served_whatever_it_started_as() {
        for dark in [true, false] {
            let mut moved = 0;
            for at in grid() {
                let out = at.served(dark);
                assert!(serves(out.hex(), dark), "{at:?} dark {dark} gave {out:?}");
                assert_eq!(out.h, at.h, "the hue stays: {at:?}");
                if serves(at.hex(), dark) {
                    assert_eq!(out, at, "a served point stays: dark {dark}");
                } else {
                    moved += 1;
                }
            }
            assert!(moved > 1000, "dark {dark}: only {moved} moved");
        }
    }

    #[test]
    fn a_refused_point_moves_to_the_nearest_served_one_along_its_way() {
        let step = 0.01;
        for dark in [true, false] {
            for at in grid().filter(|at| !serves(at.hex(), dark)) {
                let out = at.served(dark);
                // One step back towards where it started: refused again.
                let back = if dark {
                    assert_eq!(out.s, at.s, "dark moves straight down: {at:?}");
                    assert!(out.v < at.v);
                    Hsv {
                        v: out.v + step,
                        ..out
                    }
                } else if (out.s - at.s).abs() < 1e-6 {
                    assert!(out.v > at.v, "light moves up first: {at:?}");
                    Hsv {
                        v: out.v - step,
                        ..out
                    }
                } else {
                    assert_eq!(out.v, 1., "then left along the top: {at:?}");
                    assert!(!serves(Hsv { v: 1., ..at }.hex(), false));
                    Hsv {
                        s: out.s + step,
                        ..out
                    }
                };
                assert!(
                    !serves(back.hex(), dark),
                    "{at:?} dark {dark} gave {out:?}, which is not the nearest"
                );
            }
        }
    }

    #[test]
    fn the_greys_stop_where_each_mode_stops_serving() {
        let white = Hsv {
            h: 0.3,
            s: 0.,
            v: 1.,
        };
        assert_eq!(white.served(true).hex(), hex(0x59_5959));
        assert_eq!(white.served(false), white);
        let black = Hsv {
            h: 0.3,
            s: 0.,
            v: 0.,
        };
        assert_eq!(black.served(false).hex(), hex(0x95_9595));
        assert_eq!(black.served(true), black);
    }

    #[test]
    fn a_light_blue_too_dark_to_serve_loses_its_saturation_not_its_brightness() {
        let blue = Hsv {
            h: 4. / 6.,
            s: 1.,
            v: 1.,
        };
        let out = blue.served(false);
        assert_eq!(out.v, 1.);
        assert!(out.s < 1. && out.s > 0., "{out:?}");
        assert!(serves(out.hex(), false));
    }

    #[test]
    fn the_square_is_white_to_the_hue_under_nothing_to_black() {
        let [across, down] = square_ramps(4. / 6.);
        assert_eq!(
            (across.angle, across.from, across.to),
            (90., hex(0xff_ffff).colour(), hex(0x00_00ff).colour())
        );
        assert_eq!((down.angle, down.to), (180., hex(0).colour()));
        let from = down.from;
        assert_eq!(
            (from.l, from.a),
            (0., 0.),
            "transparent black, so it darkens and never tints"
        );
        let [under, over] = square(4. / 6.);
        assert_eq!(under, across.paint());
        assert_eq!(over, down.paint());
        assert_ne!(under, over);
    }

    #[test]
    fn the_square_follows_the_hue() {
        assert_ne!(square(0.1), square(0.6));
        assert_eq!(square(0.1)[1], square(0.6)[1], "the shade is the same");
    }

    #[test]
    fn the_strip_is_six_ramps_that_meet_end_to_end() {
        let ramps = strip_ramps();
        for (k, ramp) in ramps.iter().enumerate() {
            assert_eq!(ramp.angle, 90.);
            let stop = |at: usize| {
                Hsv {
                    h: at as f32 / 6.,
                    s: 1.,
                    v: 1.,
                }
                .hex()
                .colour()
            };
            assert_eq!((ramp.from, ramp.to), (stop(k), stop(k + 1)), "sixth {k}");
        }
        for pair in ramps.windows(2) {
            assert_eq!(pair[0].to, pair[1].from, "no seam");
        }
        assert_eq!(ramps[0].from, ramps[5].to, "it comes back to red");
        assert_eq!(ramps[0].from, hex(0xff_0000).colour());
        assert_eq!(ramps[3].to, hex(0x00_00ff).colour());
        assert_eq!(strip(), ramps.map(Ramp::paint));
    }

    #[test]
    fn the_pure_colour_is_the_strip_at_its_hue() {
        assert_eq!(pure(0.), hex(0xff_0000).colour());
        assert_eq!(pure(2. / 6.), hex(0x00_ff00).colour());
        assert_eq!(pure(1.), pure(0.));
    }

    #[test]
    fn a_ring_is_whichever_of_black_and_white_shows_more() {
        let white = hex(0xff_ffff).colour();
        let black = hex(0).colour();
        assert_eq!(ring(hex(0xff_ffff)), black);
        assert_eq!(ring(hex(0)), white);
        assert_eq!(ring(hex(0x1a_1b26)), white, "a dark background");
        assert_eq!(ring(hex(0xe6_e7ed)), black, "a light one");
        for at in grid() {
            let colour = at.hex();
            let drawn = ring(colour);
            assert!(
                contrast(drawn, colour.colour()) >= 4.5,
                "{colour}: the ring cannot be told from it"
            );
        }
    }
}
