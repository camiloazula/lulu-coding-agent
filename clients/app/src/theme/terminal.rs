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
use super::{mono, Colour, Hex, TextRole, TextSize, Tokens, STRONG};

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
    /// The colours of the set `tokens` is.
    #[must_use]
    pub fn of(tokens: &Tokens) -> Self {
        let ground = tokens.sunk;
        let reads = |colour: Colour| legible_on(colour, &[ground], READS);
        // Magenta: the `ahead` violet turned to 300°.
        let magenta = reads(Hsla {
            h: 300. / 360.,
            a: 1.,
            ..tokens.ahead
        });
        let hues = [
            tokens.err,
            tokens.ok,
            tokens.warn,
            tokens.mode_auto,
            magenta,
            tokens.chip_paste,
        ]
        .map(reads);
        // The greys: from the faintest text that reads on dark, to the
        // lightest that does on light, and bright black halfway between the
        // black and the white of the mode.
        let grey = |floor: f32| faded(tokens.text, ground, ground, floor);
        let (black, white, bright_white) = if tokens.dark {
            (grey(GREYS), tokens.muted, tokens.text)
        } else {
            (tokens.text, grey(GREYS + 1.), grey(GREYS))
        };
        let mut base = [tokens.text; 16];
        base[0] = black;
        base[7] = white;
        base[8] = mix(black, white, 0.5);
        base[15] = bright_white;
        for (at, hue) in hues.into_iter().enumerate() {
            base[at + 1] = hue;
            base[at + 9] = Self::bright(hue, tokens.dark);
        }
        let cursor = tokens.accent;
        let cursor_text = if contrast(ground, cursor) >= contrast(tokens.text, cursor) {
            ground
        } else {
            tokens.text
        };
        Self {
            foreground: tokens.text,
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
    pub fn truecolor(red: u8, green: u8, blue: u8) -> Colour {
        Hex::new(u32::from(red) << 16 | u32::from(green) << 8 | u32::from(blue)).colour()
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
pub struct TerminalMetrics {
    /// The size of the text, in pixels.
    pub font: f32,
    /// The height of a row, in pixels: a whole number, so rows meet.
    pub line: f32,
}

impl TerminalMetrics {
    /// The metrics at `size`.
    #[must_use]
    pub fn at(size: TextSize) -> Self {
        let font = TextRole::Ui.code_size_at(size);
        Self {
            font,
            line: (font * LINE).round(),
        }
    }
}

/// The weight and style a cell asks of the mono face; the default is
/// regular.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Emphasis {
    pub bold: bool,
    pub italic: bool,
}

/// The mono face in force, in the weight and style a cell asks for: bold is
/// the one strong weight the embedded faces have.
#[must_use]
pub fn face(emphasis: Emphasis, cx: &App) -> Font {
    let Emphasis { bold, italic } = emphasis;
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
mod tests;
