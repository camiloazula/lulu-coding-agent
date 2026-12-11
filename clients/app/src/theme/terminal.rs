//! The terminal tab's colours and type (`docs/design/app.md` §14, The Terminal tab): the
//! sixteen ANSI colours, the foreground, the ground and the cursor, all
//! derived from the tokens in force, so they follow the preset, the mode and
//! the person's own adjustments, and the cube and the greys of the 256-colour
//! table.
//!
//! The view takes every colour from here, and a cell's own truecolor passes
//! through [`Ansi::truecolor`]; nothing outside the theme module makes a colour.
//!
//! The six hues are the status roles the tokens already hold, each stepped by
//! the theme to read on the grounds: red is `err`, green `ok`, yellow `warn`,
//! blue `mode_auto`, cyan `chip_paste` and magenta `ahead` turned towards
//! magenta and stepped to read. A bright hue is the same one with more
//! contrast against the ground (lighter on dark, darker on light). Black and
//! white are greys that follow the mode and are text a person can read, so
//! each reaches [`GREYS`] on the ground: on dark, black is the faintest grey
//! of the text that does, white is `muted` and bright white the text; on light,
//! black is the text, white a light grey of the text a step above the floor
//! and bright white the lightest that reaches it. Bright black is halfway
//! from black to white in both, what a shell draws a suggestion or a comment
//! in.

use gpui_kit::{font, App, Font, FontStyle, Hsla, SharedString};

use super::derive::{contrast, faded, legible_on, mix};
use super::{mono, Colour, Hex, Slot, TextSize, Tokens, STRONG};

/// How tall a line of the terminal is against its text: a terminal's rows
/// pack tighter than prose.
const LINE: f32 = 1.4;

/// The contrast a hue is stepped to on the ground (WCAG's floor for text).
const READS: f32 = 4.5;

/// The contrast black, white and their bright twins are stepped to on the
/// ground: WCAG's floor for large text and graphics. The hues take 4.5, but a
/// black that reads at 4.5 on a dark ground (or a white on a light one) is a
/// mid grey that no longer looks like black (or white), and the point of the
/// pair is to be the dark and the light end of the sixteen, so 3 is as far as
/// it goes. They are also swatches (a cell's ground), and at 3 a swatch still
/// shows against the ground of the grid.
const GREYS: f32 = 3.;

/// The terminal's colours for one set of tokens.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ansi {
    /// What text is drawn in, and what `39` returns to.
    pub foreground: Colour,
    /// The ground of the grid, and what `49` returns to.
    pub background: Colour,
    /// The block of the cursor.
    pub cursor: Colour,
    /// A character under the block cursor.
    pub cursor_text: Colour,
    /// The sixteen colours, black to bright white.
    base: [Colour; 16],
}

impl Ansi {
    /// The colours of the set `t` is.
    #[must_use]
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    pub fn of(t: &Tokens) -> Self {
        let ground = t.sunk;
        let reads = |colour: Colour| legible_on(colour, &[ground], READS);
        // Magenta: the `ahead` violet turned to 300°.
        let magenta = reads(Hsla {
            h: 300. / 360.,
            a: 1.,
            ..t.ahead
        });
        let hues = [t.err, t.ok, t.warn, t.mode_auto, magenta, t.chip_paste].map(reads);
        // The greys: from the faintest text that reads on dark, to the
        // lightest that does on light, and bright black halfway between the
        // black and the white of the mode.
        let grey = |floor: f32| faded(t.text, ground, ground, floor);
        let (black, white, bright_white) = if t.dark {
            (grey(GREYS), t.muted, t.text)
        } else {
            (t.text, grey(GREYS + 1.), grey(GREYS))
        };
        let mut base = [t.text; 16];
        base[0] = black;
        base[7] = white;
        base[8] = mix(black, white, 0.5);
        base[15] = bright_white;
        for (at, hue) in hues.into_iter().enumerate() {
            base[at + 1] = hue;
            base[at + 9] = Self::bright(hue, t.dark);
        }
        let cursor = t.accent;
        let cursor_text = if contrast(ground, cursor) >= contrast(t.text, cursor) {
            ground
        } else {
            t.text
        };
        Self {
            foreground: t.text,
            background: ground,
            cursor,
            cursor_text,
            base,
        }
    }

    /// `hue` with more contrast against the ground: lighter and a little
    /// livelier on dark, darker on light.
    fn bright(hue: Colour, dark: bool) -> Colour {
        let lightness = if dark {
            (hue.l + 0.1).min(0.92)
        } else {
            (hue.l - 0.1).max(0.12)
        };
        Hex::of(Hsla {
            s: (hue.s + 0.05).min(1.),
            l: lightness,
            a: 1.,
            ..hue
        })
        .colour()
    }

    /// The `n`th of the sixteen colours, from black (0) to bright white (15).
    /// A number past fifteen is bright white.
    #[must_use]
    pub fn base(&self, n: usize) -> Colour {
        self.base.get(n).copied().unwrap_or(self.base[15])
    }

    /// The `n`th colour of the 256-colour table: the sixteen, then the 6×6×6
    /// cube (levels 0, 95, 135, 175, 215, 255), then 24 greys.
    #[must_use]
    pub fn indexed(&self, n: u8) -> Colour {
        match n {
            0..=15 => self.base(usize::from(n)),
            16..=231 => {
                let cube = u32::from(n - 16);
                let level = |step: u32| if step == 0 { 0 } else { 55 + 40 * step };
                Self::truecolor(
                    level(cube / 36) as u8,
                    level(cube / 6 % 6) as u8,
                    level(cube % 6) as u8,
                )
            }
            232..=255 => {
                let grey = 8 + 10 * (n - 232);
                Self::truecolor(grey, grey, grey)
            }
        }
    }

    /// A colour a program gave in full, as `38;2;r;g;b`.
    #[must_use]
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    pub fn truecolor(r: u8, g: u8, b: u8) -> Colour {
        Hex::new(u32::from(r) << 16 | u32::from(g) << 8 | u32::from(b)).colour()
    }

    /// `colour` faint (`SGR 2`): a part of the way to the ground.
    #[must_use]
    pub fn dimmed(&self, colour: Colour) -> Colour {
        mix(colour, self.background, 0.4)
    }

    /// `colour`'s red, green and blue bytes: what a program that asks for a
    /// colour (OSC 4, 10, 11) is told.
    #[must_use]
    pub fn bytes(colour: Colour) -> [u8; 3] {
        let hex = Hex::of(colour).0;
        [(hex >> 16) as u8, (hex >> 8) as u8, hex as u8]
    }
}

/// The terminal's text at a text size: the code size of the interface's
/// slot, on a line of its own.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Metrics {
    /// The size of the text, in pixels.
    pub font: f32,
    /// The height of a row, in pixels: a whole number, so rows meet.
    pub line: f32,
}

impl Metrics {
    /// The metrics at `size`.
    #[must_use]
    pub fn at(size: TextSize) -> Self {
        let font = Slot::Ui.code_size_at(size);
        Self {
            font,
            line: (font * LINE).round(),
        }
    }
}

/// The mono face in force, in the weight and style a cell asks for: bold is
/// the one strong weight the embedded faces have.
#[must_use]
pub fn face(bold: bool, italic: bool, cx: &App) -> Font {
    let family: SharedString = mono(cx);
    let mut face = font(family);
    if bold {
        face.weight = STRONG;
    }
    if italic {
        face.style = FontStyle::Italic;
    }
    face
}

#[cfg(test)]
mod tests {
    #![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    use agent::config::ThemePreset;

    use super::*;
    use crate::theme::presets;

    fn every_set() -> impl Iterator<Item = (ThemePreset, Tokens)> {
        ThemePreset::ALL.into_iter().flat_map(|preset| {
            [true, false]
                .into_iter()
                .map(move |dark| (preset, presets::tokens(preset, dark)))
        })
    }

    fn name(preset: ThemePreset, t: &Tokens) -> String {
        format!("{preset:?} {}", if t.dark { "dark" } else { "light" })
    }

    /// How far apart two colours are, as the distance of their red, green and
    /// blue (each 0 to 1).
    fn apart(a: Colour, b: Colour) -> f32 {
        let (a, b) = (a.to_rgb(), b.to_rgb());
        ((a.r - b.r).powi(2) + (a.g - b.g).powi(2) + (a.b - b.b).powi(2)).sqrt()
    }

    #[test]
    fn every_preset_in_both_modes_has_sixteen_colours_that_differ() {
        for (preset, t) in every_set() {
            let ansi = Ansi::of(&t);
            let at = name(preset, &t);
            for first in 0..16 {
                for second in first + 1..16 {
                    let gap = apart(ansi.base(first), ansi.base(second));
                    assert!(
                        gap > 0.07,
                        "{at}: colours {first} and {second} are {gap:.3} apart"
                    );
                }
            }
        }
    }

    #[test]
    fn the_text_reads_on_the_ground_and_the_cursor_is_seen() {
        for (preset, t) in every_set() {
            let ansi = Ansi::of(&t);
            let at = name(preset, &t);
            assert_ne!(ansi.foreground, ansi.background, "{at}");
            assert!(contrast(ansi.foreground, ansi.background) >= READS, "{at}");
            assert!(contrast(ansi.cursor, ansi.background) >= 3., "{at}");
            assert!(contrast(ansi.cursor_text, ansi.cursor) >= 3., "{at}");
            // The ground itself is not one of the sixteen, so a cell drawn
            // in a colour is a cell that shows.
            for n in 0..16 {
                assert_ne!(ansi.base(n), ansi.background, "{at}: colour {n}");
            }
        }
    }

    #[test]
    fn the_six_hues_read_on_the_ground_and_a_bright_one_reads_more() {
        for (preset, t) in every_set() {
            let ansi = Ansi::of(&t);
            let at = name(preset, &t);
            for hue in 1..=6 {
                let (plain, bright) = (ansi.base(hue), ansi.base(hue + 8));
                assert!(
                    contrast(plain, ansi.background) >= READS,
                    "{at}: colour {hue}"
                );
                assert!(
                    contrast(bright, ansi.background) > contrast(plain, ansi.background),
                    "{at}: bright {hue} reads no more than {hue}"
                );
            }
        }
    }

    #[test]
    fn black_white_and_their_bright_twins_read_as_text_and_keep_their_order() {
        for (preset, t) in every_set() {
            let ansi = Ansi::of(&t);
            let at = name(preset, &t);
            // Black, bright black, white and bright white: 0, 8, 7, 15.
            for n in [0, 8, 7, 15] {
                let seen = contrast(ansi.base(n), ansi.background);
                assert!(seen >= GREYS, "{at}: colour {n} reads {seen:.2}");
            }
            // Still the dark end and the light end: black, bright black,
            // white, bright white go from dark to light.
            let lightness = [0, 8, 7, 15].map(|n| ansi.base(n).to_rgb());
            let sum = |c: gpui_kit::Rgba| c.r + c.g + c.b;
            for pair in lightness.windows(2) {
                assert!(sum(pair[0]) < sum(pair[1]), "{at}: not dark to light");
            }
            // And the two ends are far apart, so black still looks black and
            // white white.
            assert!(
                apart(ansi.base(0), ansi.base(15)) > 0.3,
                "{at}: black and bright white are too close"
            );
        }
    }

    #[test]
    fn the_palette_follows_the_look_it_is_made_from() {
        let dark = Ansi::of(&presets::tokens(ThemePreset::Lulu, true));
        let light = Ansi::of(&presets::tokens(ThemePreset::Lulu, false));
        assert_ne!(dark, light);
        assert!(dark.background.l < light.background.l);
        let other = Ansi::of(&presets::tokens(ThemePreset::Flexoki, true));
        assert_ne!(dark.base(1), other.base(1), "red is the preset's own");
    }

    #[test]
    fn the_256_table_has_the_cube_and_the_greys() {
        let ansi = Ansi::of(&Tokens::dark());
        assert_eq!(ansi.indexed(3), ansi.base(3));
        assert_eq!(Hex::of(ansi.indexed(16)), Hex::new(0x0000_0000));
        assert_eq!(Hex::of(ansi.indexed(21)), Hex::new(0x0000_00ff));
        assert_eq!(Hex::of(ansi.indexed(196)), Hex::new(0x00ff_0000));
        assert_eq!(Hex::of(ansi.indexed(67)), Hex::new(0x005f_87af));
        assert_eq!(Hex::of(ansi.indexed(231)), Hex::new(0x00ff_ffff));
        assert_eq!(Hex::of(ansi.indexed(232)), Hex::new(0x0008_0808));
        assert_eq!(Hex::of(ansi.indexed(255)), Hex::new(0x00ee_eeee));
    }

    #[test]
    fn a_truecolor_comes_through_whole_and_asks_answer_in_bytes() {
        let colour = Ansi::truecolor(0x12, 0xab, 0xef);
        assert_eq!(Ansi::bytes(colour), [0x12, 0xab, 0xef]);
        let ansi = Ansi::of(&Tokens::light());
        assert_eq!(Ansi::bytes(ansi.foreground).len(), 3);
        assert!(
            ansi.dimmed(ansi.foreground).l > ansi.foreground.l,
            "dim on light moves to the ground"
        );
    }

    #[test]
    fn a_row_is_a_whole_number_of_pixels_and_grows_with_the_size() {
        let mut last = 0.;
        for px in TextSize::MIN.px()..=TextSize::MAX.px() {
            let size = TextSize::new(px).expect("in range");
            let metrics = Metrics::at(size);
            assert_eq!(metrics.line.fract(), 0.);
            assert!(metrics.line >= metrics.font, "{px}");
            assert!(metrics.line >= last, "{px}");
            last = metrics.line;
        }
    }
}
