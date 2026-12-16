//! The picker's colour model: round trips, the square and the strip, following, nudging.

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
            let colours = palette(preset, dark);
            found.extend([
                colours.bg,
                colours.sunk,
                colours.surface,
                colours.line,
                colours.text,
                colours.muted,
                colours.hint,
                colours.accent,
                colours.glint,
                colours.ok,
                colours.warn,
                colours.err,
                colours.ahead,
                colours.mode_manual,
                colours.mode_auto,
                colours.mode_bypass,
                colours.tag_path,
                colours.chip_image,
                colours.chip_paste,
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
    for (rgb, hue) in [
        (0xff_0000, 0.),
        (0xff_ff00, 1. / 6.),
        (0x00_ff00, 2. / 6.),
        (0x00_ffff, 3. / 6.),
        (0x00_00ff, 4. / 6.),
        (0xff_00ff, 5. / 6.),
    ] {
        let at = Hsv::of(hex(rgb));
        assert!((at.hue - hue).abs() < 1e-6, "{rgb:06x}: {}", at.hue);
        assert_eq!((at.saturation, at.value), (1., 1.));
    }
}

#[test]
fn a_grey_and_a_black_have_no_hue_or_saturation_to_give() {
    assert_eq!(Hsv::of(hex(0x80_8080)).saturation, 0.);
    assert_eq!(Hsv::of(hex(0x00_0000)).saturation, 0.);
    assert_eq!(Hsv::of(hex(0x00_0000)).value, 0.);
    assert_eq!(Hsv::of(hex(0xff_ffff)).value, 1.);
}

#[test]
fn the_square_has_white_the_hue_and_black_in_its_corners() {
    let at = Hsv {
        hue: 0.6,
        saturation: 0.3,
        value: 0.3,
    };
    assert_eq!(at.at_square(0., 0.).hex(), hex(0xff_ffff));
    assert_eq!(
        at.at_square(1., 0.).hex(),
        Hsv {
            hue: 0.6,
            saturation: 1.,
            value: 1.
        }
        .hex()
    );
    assert_eq!(at.at_square(0., 1.).hex(), hex(0));
    assert_eq!(at.at_square(1., 1.).hex(), hex(0));
    assert_eq!(at.at_square(0.4, 0.7).hue, 0.6, "the hue stays");
}

#[test]
fn a_place_off_the_square_is_the_nearest_edge() {
    let at = Hsv {
        hue: 0.1,
        saturation: 0.5,
        value: 0.5,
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
        hue: 0.1,
        saturation: 0.5,
        value: 0.25,
    };
    let to = at.at_strip(0.75);
    assert_eq!((to.hue, to.saturation, to.value), (0.75, 0.5, 0.25));
    assert_eq!(at.at_strip(-1.).hue, 0.);
    assert_eq!(at.at_strip(2.).hue, 1.);
    assert_eq!(
        at.at_strip(1.).hex(),
        at.at_strip(0.).hex(),
        "both ends are red"
    );
}

#[test]
fn the_strip_stops_are_the_pure_colours() {
    for (kind, rgb) in [
        0xff_0000, 0xff_ff00, 0x00_ff00, 0x00_ffff, 0x00_00ff, 0xff_00ff, 0xff_0000,
    ]
    .into_iter()
    .enumerate()
    {
        let at = Hsv {
            hue: kind as f32 / 6.,
            saturation: 1.,
            value: 1.,
        };
        assert_eq!(at.hex(), hex(rgb), "stop {kind}");
    }
}

#[test]
fn following_the_colour_it_is_keeps_every_part() {
    let at = Hsv {
        hue: 0.42,
        saturation: 0.0,
        value: 0.5,
    };
    assert_eq!(at.following(at.hex()), at, "a grey keeps its hue");
    let black = Hsv {
        hue: 0.42,
        saturation: 0.7,
        value: 0.,
    };
    assert_eq!(black.following(hex(0)), black, "a black keeps both");
    let colour = Hsv {
        hue: 0.42,
        saturation: 0.7,
        value: 0.9,
    };
    assert_eq!(colour.following(colour.hex()), colour);
}

#[test]
fn following_another_colour_moves_to_it_and_keeps_what_it_cannot_say() {
    let at = Hsv {
        hue: 0.42,
        saturation: 0.7,
        value: 0.9,
    };
    let grey = at.following(hex(0x80_8080));
    assert_eq!(
        (grey.hue, grey.saturation),
        (0.42, 0.),
        "a grey keeps the hue"
    );
    assert_eq!(grey.hex(), hex(0x80_8080));
    let black = at.following(hex(0));
    assert_eq!(
        (black.hue, black.saturation, black.value),
        (0.42, 0.7, 0.),
        "a black keeps both"
    );
    let red = at.following(hex(0xff_0000));
    assert_eq!(red.hex(), hex(0xff_0000));
    assert!(red.hue.abs() < 1e-6);
}

#[test]
fn nudging_moves_each_part_and_stops_at_its_ends() {
    let at = Hsv {
        hue: 0.5,
        saturation: 0.5,
        value: 0.5,
    };
    let moved = at.nudged(0.1, -0.1, 0.25);
    assert!((moved.saturation - 0.6).abs() < 1e-6);
    assert!((moved.value - 0.4).abs() < 1e-6);
    assert!((moved.hue - 0.75).abs() < 1e-6);
    let top = Hsv {
        hue: 1.,
        saturation: 1.,
        value: 1.,
    }
    .nudged(0.5, 0.5, 0.5);
    assert_eq!((top.hue, top.saturation, top.value), (1., 1., 1.));
    let bottom = Hsv {
        hue: 0.,
        saturation: 0.,
        value: 0.,
    }
    .nudged(-0.5, -0.5, -0.5);
    assert_eq!((bottom.hue, bottom.saturation, bottom.value), (0., 0., 0.));
}

/// Every point of a grid over the hue strip and the square.
fn grid() -> impl Iterator<Item = Hsv> {
    (0..=24).flat_map(|hue_step| {
        (0..=20).flat_map(move |saturation_step| {
            (0..=20).map(move |value_step| Hsv {
                hue: hue_step as f32 / 24.,
                saturation: saturation_step as f32 / 20.,
                value: value_step as f32 / 20.,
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
            assert_eq!(out.hue, at.hue, "the hue stays: {at:?}");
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
                assert_eq!(
                    out.saturation, at.saturation,
                    "dark moves straight down: {at:?}"
                );
                assert!(out.value < at.value);
                Hsv {
                    value: out.value + step,
                    ..out
                }
            } else if (out.saturation - at.saturation).abs() < 1e-6 {
                assert!(out.value > at.value, "light moves up first: {at:?}");
                Hsv {
                    value: out.value - step,
                    ..out
                }
            } else {
                assert_eq!(out.value, 1., "then left along the top: {at:?}");
                assert!(!serves(Hsv { value: 1., ..at }.hex(), false));
                Hsv {
                    saturation: out.saturation + step,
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
        hue: 0.3,
        saturation: 0.,
        value: 1.,
    };
    assert_eq!(white.served(true).hex(), hex(0x59_5959));
    assert_eq!(white.served(false), white);
    let black = Hsv {
        hue: 0.3,
        saturation: 0.,
        value: 0.,
    };
    assert_eq!(black.served(false).hex(), hex(0x95_9595));
    assert_eq!(black.served(true), black);
}

#[test]
fn a_light_blue_too_dark_to_serve_loses_its_saturation_not_its_brightness() {
    let blue = Hsv {
        hue: 4. / 6.,
        saturation: 1.,
        value: 1.,
    };
    let out = blue.served(false);
    assert_eq!(out.value, 1.);
    assert!(out.saturation < 1. && out.saturation > 0., "{out:?}");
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
    for (kind, ramp) in ramps.iter().enumerate() {
        assert_eq!(ramp.angle, 90.);
        let stop = |at: usize| {
            Hsv {
                hue: at as f32 / 6.,
                saturation: 1.,
                value: 1.,
            }
            .hex()
            .colour()
        };
        assert_eq!(
            (ramp.from, ramp.to),
            (stop(kind), stop(kind + 1)),
            "sixth {kind}"
        );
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
