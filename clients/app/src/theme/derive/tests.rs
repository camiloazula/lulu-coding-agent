//! A set derived from a preset: contrast, stepping a colour, and each adjustment alone.

#![expect(
    clippy::unreadable_literal,
    reason = "each colour reads as `app.md` §4 writes it, `#rrggbb`"
)]
#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]

use agent::config::ThemePreset;

use super::super::presets;
use super::*;

fn read(text: &str) -> Hex {
    Hex::read(text).expect("a colour")
}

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

/// Greys up to `#595959` are dark grounds and from `#959595` light ones;
/// between them no text reaches 7:1, so a mode refuses them.
#[test]
fn a_mid_toned_background_serves_neither_mode() {
    for (grey, dark, light) in [
        ("#000000", true, false),
        ("#595959", true, false),
        ("#5a5a5a", false, false),
        ("#777777", false, false),
        ("#949494", false, false),
        ("#959595", false, true),
        ("#ffffff", false, true),
    ] {
        assert_eq!(serves(read(grey), true), dark, "{grey} in dark");
        assert_eq!(serves(read(grey), false), light, "{grey} in light");
    }
}

#[test]
fn a_colour_that_reads_is_left_alone_and_one_that_does_not_is_stepped() {
    let (bg, surface) = (read("#1a1b26").colour(), read("#202330").colour());
    let reads = read("#7aa2f7").colour();
    assert_eq!(legible_on(reads, &[bg, surface], 4.5), reads);
    // The reference screen's `#3D59A1` is Tokyo Night's button fill: dark
    // on its ground, so it is drawn lighter, in its own hue.
    let typed = read("#3D59A1").colour();
    assert!(contrast(typed, bg) < 4.5);
    let drawn = legible_on(typed, &[bg, surface], 4.5);
    assert_eq!(Hex::of(drawn).to_string(), "#7189c9");
    assert!(contrast(drawn, bg) >= 4.5 && contrast(drawn, surface) >= 4.5);
    assert!((drawn.h - typed.h).abs() * 360. < 2.5, "its hue is kept");
    // On a light ground the same step goes the other way.
    let light = read("#fafafa").colour();
    let pale = legible_on(read("#ffcc99").colour(), &[light], 4.5);
    assert!(pale.l < read("#ffcc99").colour().l);
    assert!(contrast(pale, light) >= 4.5);
    // Nothing reads on a mid grey at 21:1, and the step ends at white.
    let mid = read("#777777").colour();
    assert_eq!(Hex::of(legible_on(mid, &[bg], 40.0)), Hex::new(0xffffff));
}

#[test]
fn a_fade_stops_where_the_contrast_is_the_target() {
    let (text, bg) = (read("#c0caf5").colour(), read("#1a1b26").colour());
    for target in [2.6, 4.52, 6.0] {
        let faded = faded(text, bg, bg, target);
        let ratio = contrast(faded, bg);
        assert!(
            (target..target + 0.15).contains(&ratio),
            "{target}: {ratio}"
        );
    }
    assert_eq!(
        faded(bg, bg, bg, 4.5),
        bg,
        "text that cannot reach it stays"
    );
}

/// A small deterministic generator, so the property test is the same every
/// run and needs no crate.
struct Xorshift(u64);

impl Xorshift {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn colour(&mut self) -> Hex {
        Hex::new((self.next() >> 24) as u32)
    }
}

/// The hue of a colour in degrees, and how far two hues are apart.
fn degrees(colour: Hex) -> f32 {
    colour.colour().h * 360.
}

fn apart(a: f32, b: f32) -> f32 {
    let gap = (a - b).abs();
    gap.min(360. - gap)
}

/// What holds of every set derived from an accepted adjustment (`app.md`
/// §4): text reads at 7:1, text > muted > hint > line in contrast with
/// the ground, muted reads at 4.5:1 and the accent at 4.5:1 on the ground
/// and on a card, each status colour at 3:1 on both with its hue kept,
/// and the grounds rise.
fn assert_reads(own: &ModeColours, adjust: &Adjust, dark: bool, what: &str) {
    let out = adjusted(own, adjust, dark);
    let on = |hex: Hex, ground: Hex| contrast(hex.colour(), ground.colour());
    let (bg, surface) = (out.bg, out.surface);
    assert!(on(out.text, bg) >= 7.0, "{what}: text {}", on(out.text, bg));
    let order = [out.text, out.muted, out.hint, out.line].map(|hex| on(hex, bg));
    assert!(
        order.windows(2).all(|pair| pair[0] > pair[1]),
        "{what}: text, muted, hint, line fade: {order:?}"
    );
    for (name, hex, floor) in [
        ("muted", out.muted, 4.5),
        ("accent", out.accent, 4.5),
        ("ok", out.ok, 3.0),
        ("warn", out.warn, 3.0),
        ("err", out.err, 3.0),
        ("ahead", out.ahead, 3.0),
        ("mode_manual", out.mode_manual, 3.0),
        ("mode_auto", out.mode_auto, 3.0),
        ("mode_bypass", out.mode_bypass, 3.0),
        ("tag_path", out.tag_path, 3.0),
        ("chip_image", out.chip_image, 3.0),
        ("chip_paste", out.chip_paste, 3.0),
    ] {
        for (ground, on_what) in [(bg, "bg"), (surface, "surface")] {
            assert!(
                on(hex, ground) >= floor,
                "{what}: {name} on {on_what} is {:.2}",
                on(hex, ground)
            );
        }
    }
    for (name, now, then) in [
        ("ok", out.ok, own.ok),
        ("warn", out.warn, own.warn),
        ("err", out.err, own.err),
        ("ahead", out.ahead, own.ahead),
        ("mode_manual", out.mode_manual, own.mode_manual),
        ("mode_auto", out.mode_auto, own.mode_auto),
        ("tag_path", out.tag_path, own.tag_path),
        ("chip_image", out.chip_image, own.chip_image),
        ("chip_paste", out.chip_paste, own.chip_paste),
    ] {
        assert!(
            apart(degrees(now), degrees(then)) <= HUE_KEPT,
            "{what}: {name} went from {then} to {now}"
        );
    }
    let (sunk, ground, card) = (
        luminance(out.sunk.colour()),
        luminance(bg.colour()),
        luminance(surface.colour()),
    );
    assert!(
        sunk <= ground && ground <= card && sunk < card,
        "{what}: grounds"
    );
    assert_eq!(out.mode_bypass, out.err, "{what}: bypass is err's red");
}

/// How far a role's hue may move when it is stepped: lightness steps of
/// half a percent and `#rrggbb` rounding.
const HUE_KEPT: f32 = 3.0;

/// Whatever is typed, an accepted adjustment gives a set that reads, in
/// each mode of each preset; and a background that is mid-toned is the one
/// thing refused.
#[test]
fn any_adjustment_gives_a_set_that_reads() {
    let mut random = Xorshift(0x9e37_79b9_7f4a_7c15);
    let edges = [0x000000, 0xffffff, 0x595959, 0x5a5a5a, 0x949494, 0x959595];
    let mut accepted = [0usize; 2];
    for preset in ThemePreset::ALL {
        for dark in [true, false] {
            let own = presets::palette(preset, dark);
            let mut cases: Vec<(Hex, Hex, Hex)> = Vec::new();
            for background in edges {
                for foreground in edges {
                    cases.push((Hex::new(background), Hex::new(foreground), random.colour()));
                }
            }
            cases.push((own.bg, own.bg, own.accent));
            cases.push((own.bg, own.text, read("#3d59a1")));
            cases.extend((0..2_500).map(|_| (random.colour(), random.colour(), random.colour())));
            for (background, foreground, accent) in cases {
                let what = format!(
                    "{preset:?} {} bg {background} fg {foreground} accent {accent}",
                    if dark { "dark" } else { "light" }
                );
                let alone = Adjust {
                    accent: Some(accent),
                    ..Adjust::default()
                };
                assert_reads(&own, &alone, dark, &format!("{what} (accent alone)"));
                let text = Adjust {
                    foreground: Some(foreground),
                    ..alone
                };
                assert_reads(&own, &text, dark, &format!("{what} (no background)"));
                if serves(background, dark) {
                    accepted[usize::from(dark)] += 1;
                    let all = Adjust {
                        background: Some(background),
                        ..text
                    };
                    assert_reads(&own, &all, dark, &what);
                }
            }
        }
    }
    assert!(accepted.iter().all(|count| *count > 1_000), "{accepted:?}");
}

/// An accent alone moves the accent, its glint and nothing else.
#[test]
fn an_accent_alone_moves_nothing_else() {
    for preset in ThemePreset::ALL {
        for dark in [true, false] {
            let own = presets::palette(preset, dark);
            let out = adjusted(
                &own,
                &Adjust {
                    accent: Some(read("#3d59a1")),
                    ..Adjust::default()
                },
                dark,
            );
            assert_ne!(out.accent, own.accent, "{preset:?}");
            assert_ne!(out.glint, own.glint, "{preset:?}");
            let rest = |palette: ModeColours| ModeColours {
                accent: Hex::new(0),
                glint: Hex::new(0),
                ..palette
            };
            assert_eq!(rest(out), rest(own), "{preset:?} dark {dark}");
        }
    }
}

/// A foreground alone keeps the grounds, the accent and every status
/// colour, and moves the text and the colours that fade from it.
#[test]
fn a_foreground_alone_keeps_the_grounds() {
    for preset in ThemePreset::ALL {
        for dark in [true, false] {
            let own = presets::palette(preset, dark);
            let typed = if dark { "#ffeedd" } else { "#220011" };
            let out = adjusted(
                &own,
                &Adjust {
                    foreground: Some(read(typed)),
                    ..Adjust::default()
                },
                dark,
            );
            assert_eq!(out.text, read(typed), "{preset:?}");
            assert_ne!(out.muted, own.muted);
            let grounds = |palette: ModeColours| ModeColours {
                text: Hex::new(0),
                muted: Hex::new(0),
                hint: Hex::new(0),
                ..palette
            };
            assert_eq!(grounds(out), grounds(own), "{preset:?} dark {dark}");
        }
    }
}

/// Nothing adjusted is the preset's table, to the byte.
#[test]
fn no_adjustment_is_the_preset() {
    for preset in ThemePreset::ALL {
        for dark in [true, false] {
            let own = presets::palette(preset, dark);
            assert_eq!(adjusted(&own, &Adjust::default(), dark), own);
        }
    }
}
