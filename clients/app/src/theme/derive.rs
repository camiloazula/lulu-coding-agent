//! How a set is derived from a preset and the person's adjustments
//! (`docs/design/app.md` §4), and the measures of contrast the theme's floors
//! are stated in: WCAG's relative luminance and contrast ratio. Colours here
//! are opaque; an alpha is ignored.
//!
//! Nothing a person types is refused for its contrast. Text, the accent and
//! the status colours are stepped in HSL lightness (hue and saturation kept,
//! so a role keeps its hue) until they read on the grounds they sit on. The
//! one colour refused is a background no text can reach 7:1 on ([`serves`]).
//! Every colour a function here returns is one a `#rrggbb` holds, so what is
//! measured is what is drawn.

use gpui_kit::Hsla;

use super::{Adjust, Colour, Hex, Palette};

/// How much lightness a colour is stepped by while it is made to read.
const STEP: f32 = 0.005;

/// The luminance at which black and white contrast equally: a ground under it
/// is dark (a colour is lightened to read on it), over it light.
const MIDDLE: f32 = 0.179;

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
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub fn contrast(a: Colour, b: Colour) -> f32 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// Whether `background` can be the ground of a mode: in dark mode white text
/// must reach 7:1 on it, in light mode black text. Greys up to `#595959` are
/// dark and from `#959595` light; between them no text can reach 7:1.
#[must_use]
pub fn serves(background: Hex, dark: bool) -> bool {
    let ink = Hex::new(if dark { 0xff_ffff } else { 0 }).colour();
    contrast(background.colour(), ink) >= 7.0
}

/// `a` mixed towards `b` by `share` (0 is `a`, 1 is `b`), channel by channel
/// in sRGB, as the nearest `#rrggbb`.
#[must_use]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub fn mix(a: Colour, b: Colour, share: f32) -> Colour {
    let (a, b) = (a.to_rgb(), b.to_rgb());
    let at = |from: f32, to: f32| from + (to - from) * share;
    Hex::of_rgb(at(a.r, b.r), at(a.g, b.g), at(a.b, b.b)).colour()
}

/// `colour`, or the nearest to it that reaches `floor` contrast on every one
/// of `grounds`: its HSL lightness stepped by 0.005, up on a dark ground and
/// down on a light one, hue and saturation kept, until it does (white or
/// black at the end).
#[must_use]
pub fn legible_on(colour: Colour, grounds: &[Colour], floor: f32) -> Colour {
    let reads = |colour: Colour| {
        grounds
            .iter()
            .all(|ground| contrast(colour, *ground) >= floor)
    };
    if reads(colour) {
        return colour;
    }
    let mean =
        grounds.iter().map(|ground| luminance(*ground)).sum::<f32>() / grounds.len().max(1) as f32;
    let step = if mean <= MIDDLE { STEP } else { -STEP };
    let mut stepped = colour;
    loop {
        stepped.l = (stepped.l + step).clamp(0., 1.);
        let candidate = Hex::of(Hsla { a: 1., ..stepped }).colour();
        if reads(candidate) || stepped.l <= 0. || stepped.l >= 1. {
            return candidate;
        }
    }
}

/// `text` mixed towards `ground` as far as it can go while it still has
/// `target` contrast on `low` (bisection on the share, 40 rounds). `text`
/// itself when it does not reach `target` even unmixed.
#[must_use]
pub fn faded(text: Colour, ground: Colour, low: Colour, target: f32) -> Colour {
    if contrast(text, low) < target {
        return text;
    }
    let (mut kept, mut gone) = (0.0, 1.0);
    for _ in 0..40 {
        let middle = f32::midpoint(kept, gone);
        if contrast(mix(text, ground, middle), low) >= target {
            kept = middle;
        } else {
            gone = middle;
        }
    }
    mix(text, ground, kept)
}

/// `colour` made lighter by `by`, to at most 0.93 (never darker than it was):
/// the glint that crosses the live line, from an accent.
fn glint_of(colour: Colour, by: f32) -> Colour {
    let lightness = (colour.l + by).min(0.93).max(colour.l);
    Hex::of(Hsla {
        l: lightness,
        a: 1.,
        ..colour
    })
    .colour()
}

/// The palette of a preset in one mode with the person's `adjust`ments made
/// to it, every other colour following so that the set reads:
///
/// 1. A background replaces the ground, and `sunk` and `surface` are mixed
///    from it (dark: black 22% and white 2.6%; light: black 3.2% and white
///    50%). It must be one the mode [`serves`]; the caller checks.
/// 2. Text is the foreground, stepped to 7:1 on the ground.
/// 3. With a background or a foreground, `muted` and `hint` are the text
///    faded towards the ground to 4.5:1 or more and 2.6:1 or more on
///    whichever of the ground and `surface` the text reads least on (their
///    contrast falling as the text's to the powers 0.62 and 0.40), and `line`
///    is the text at 8% (dark) or 12.5% (light) of the way from the ground,
///    kept quieter than `hint`.
/// 4. The accent is stepped to 4.5:1 on the ground and on `surface`; when it
///    is not the preset's, `glint` is it lightened by 0.23 (dark) or 0.28.
/// 5. With a background, each status colour is stepped to 3:1 on both.
#[must_use]
pub fn adjusted(palette: &Palette, adjust: &Adjust, dark: bool) -> Palette {
    if *adjust == Adjust::default() {
        return *palette;
    }
    let mut out = *palette;
    if let Some(background) = adjust.background {
        let (black, white) = (Hex::new(0).colour(), Hex::new(0xff_ffff).colour());
        let ground = background.colour();
        out.bg = background;
        if dark {
            out.sunk = Hex::of(mix(ground, black, 0.22));
            out.surface = Hex::of(mix(ground, white, 0.026));
        } else {
            out.sunk = Hex::of(mix(ground, black, 0.032));
            out.surface = Hex::of(mix(ground, white, 0.5));
        }
    }
    let (ground, surface) = (out.bg.colour(), out.surface.colour());
    let text = legible_on(
        adjust.foreground.unwrap_or(palette.text).colour(),
        &[ground],
        7.0,
    );
    out.text = Hex::of(text);
    if adjust.background.is_some() || adjust.foreground.is_some() {
        let low = if contrast(text, ground) <= contrast(text, surface) {
            ground
        } else {
            surface
        };
        let reach = contrast(text, low);
        out.muted = Hex::of(faded(text, ground, low, reach.powf(0.62).max(4.52)));
        let hint = faded(text, ground, low, reach.powf(0.40).max(2.6));
        out.hint = Hex::of(hint);
        if adjust.background.is_some() {
            out.line = Hex::of(line_between(ground, text, hint, dark));
        }
    }
    let accent = legible_on(
        adjust.accent.unwrap_or(palette.accent).colour(),
        &[ground, surface],
        4.5,
    );
    out.accent = Hex::of(accent);
    if out.accent != palette.accent {
        out.glint = Hex::of(glint_of(accent, if dark { 0.23 } else { 0.28 }));
    }
    if adjust.background.is_some() {
        let step = |colour: Hex| Hex::of(legible_on(colour.colour(), &[ground, surface], 3.0));
        out.ok = step(palette.ok);
        out.warn = step(palette.warn);
        out.err = step(palette.err);
        out.ahead = step(palette.ahead);
        out.mode_manual = step(palette.mode_manual);
        out.mode_auto = step(palette.mode_auto);
        out.mode_bypass = step(palette.mode_bypass);
        out.tag_path = step(palette.tag_path);
        out.chip_image = step(palette.chip_image);
        out.chip_paste = step(palette.chip_paste);
    }
    out
}

/// The text mixed into the ground by 8% (dark) or 12.5% (light), the share
/// cut by a fifth while the line contrasts with the ground more than a
/// blend of `hint`'s contrast and 1 allows: a line is quieter than `hint`.
fn line_between(ground: Colour, text: Colour, hint: Colour, dark: bool) -> Colour {
    let ceiling = 0.6 * contrast(hint, ground) + 0.4;
    let mut share = if dark { 0.08 } else { 0.125 };
    loop {
        let line = mix(ground, text, share);
        if contrast(line, ground) <= ceiling || share < 1e-4 {
            return line;
        }
        share *= 0.8;
    }
}

#[cfg(test)]
mod tests {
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
    fn assert_reads(own: &Palette, adjust: &Adjust, dark: bool, what: &str) {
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
                cases.extend(
                    (0..2_500).map(|_| (random.colour(), random.colour(), random.colour())),
                );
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
                let rest = |palette: Palette| Palette {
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
                let grounds = |palette: Palette| Palette {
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
}
