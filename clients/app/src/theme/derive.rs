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

use super::{Adjust, Colour, Hex, ModeColours};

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
pub fn adjusted(palette: &ModeColours, adjust: &Adjust, dark: bool) -> ModeColours {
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
mod tests;
