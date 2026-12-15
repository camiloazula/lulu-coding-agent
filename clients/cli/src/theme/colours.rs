//! The design tokens' values, dark and light, 24-bit and 256-colour, plus
//! the colour-blind-safe diff pairs. This is where they are written down;
//! `docs/design/tui.md` §4 gives each token's role.

#![expect(clippy::unreadable_literal, reason = "colours read as #RRGGBB")]

use agent::config::DiffPalette;
use ratatui::style::Color;

use super::{Background, Depth, Token};

/// One token's value: its 24-bit colour and its xterm 256-colour index.
/// `ansi256: None` means "leave the background unpainted in 256 colours".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Swatch {
    pub(super) rgb: [u8; 3],
    pub(super) ansi256: Option<u8>,
}

impl Swatch {
    const fn new(rgb: u32, ansi256: u8) -> Self {
        Self::unpainted_in_256(rgb).with_index(ansi256)
    }

    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    const fn unpainted_in_256(rgb: u32) -> Self {
        let [_, r, g, b] = rgb.to_be_bytes();
        Self {
            rgb: [r, g, b],
            ansi256: None,
        }
    }

    const fn with_index(mut self, ansi256: u8) -> Self {
        self.ansi256 = Some(ansi256);
        self
    }

    /// The colour to paint at `depth`; `Color::Reset` paints nothing.
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    pub(super) const fn resolve(self, depth: Depth) -> Color {
        let [r, g, b] = self.rgb;
        match (depth, self.ansi256) {
            (Depth::TrueColor, _) => Color::Rgb(r, g, b),
            (Depth::Ansi256, Some(index)) => Color::Indexed(index),
            (Depth::Ansi256, None) | (Depth::None, _) => Color::Reset,
        }
    }
}

/// `token`'s value for this background and diff palette.
pub(super) const fn swatch(mode: Background, diffs: DiffPalette, token: Token) -> Swatch {
    let colour_blind = match (diffs, mode) {
        (DiffPalette::Standard, _) => None,
        (DiffPalette::ColourBlindSafe, Background::Dark) => colour_blind_dark(token),
        (DiffPalette::ColourBlindSafe, Background::Light) => colour_blind_light(token),
    };
    match (colour_blind, mode) {
        (Some(swatch), _) => swatch,
        (None, Background::Dark) => dark(token),
        (None, Background::Light) => light(token),
    }
}

const fn dark(token: Token) -> Swatch {
    match token {
        Token::Bg => Swatch::new(0x0E0F12, 233),
        Token::Surface => Swatch::new(0x16181D, 234),
        Token::Raised => Swatch::new(0x20232B, 236),
        Token::Line => Swatch::new(0x2E323B, 237),
        Token::Text => Swatch::new(0xE8E6E1, 254),
        Token::Muted => Swatch::new(0xA6AAB3, 145),
        Token::Hint => Swatch::new(0x878C96, 245),
        Token::Accent => Swatch::new(0xFF7033, 202),
        Token::AccentSoft => Swatch::new(0x3A2217, 52),
        Token::Glint => Swatch::new(0xFFC6A8, 223),
        Token::AxonMid => Swatch::new(0xB75329, 130),
        Token::AxonFar => Swatch::new(0x7A3B21, 94),
        Token::Ok => Swatch::new(0x62CB8C, 78),
        Token::Warn => Swatch::new(0xE8B34E, 179),
        Token::Err => Swatch::new(0xF2706E, 203),
        Token::ModeManual => Swatch::new(0xB5D46A, 149),
        Token::ModeAuto => Swatch::new(0x5B9CFF, 75),
        Token::ModeBypass => Swatch::new(0xFF5C5C, 203),
        Token::TagPath => Swatch::new(0x86AAF5, 111),
        Token::ChipImage => Swatch::new(0xF2C4A2, 223),
        Token::ChipPaste => Swatch::new(0x7FCFC8, 116),
        Token::DiffAdd => Swatch::unpainted_in_256(0x1A2923),
        Token::DiffDel => Swatch::unpainted_in_256(0x2E1D1F),
        Token::DiffAddWord => Swatch::new(0x264434, 22),
        Token::DiffDelWord => Swatch::new(0x4E2A2C, 52),
        Token::SignAdd => Swatch::new(0x62CB8C, 78),
        Token::SignDel => Swatch::new(0xF2706E, 203),
        Token::SynKeyword => Swatch::new(0xFF8F5A, 209),
        Token::SynString => Swatch::new(0x8FD1A6, 115),
        Token::SynNumber => Swatch::new(0x86AAF5, 111),
        Token::SynType => Swatch::new(0xE8C27A, 180),
        Token::SynFunction => Swatch::new(0xF2C4A2, 223),
        Token::SynComment => Swatch::new(0x878C96, 245),
        Token::SynPunct => Swatch::new(0xA6AAB3, 145),
    }
}

const fn light(token: Token) -> Swatch {
    match token {
        Token::Bg => Swatch::new(0xFBFAF7, 231),
        Token::Surface => Swatch::new(0xF2EFE9, 255),
        Token::Raised => Swatch::new(0xE6E2D9, 254),
        Token::Line => Swatch::new(0xD5D0C5, 252),
        Token::Text => Swatch::new(0x1D1C1A, 234),
        Token::Muted => Swatch::new(0x514E48, 239),
        Token::Hint => Swatch::new(0x66625A, 59),
        Token::Accent => Swatch::new(0xB63C0A, 130),
        Token::AccentSoft => Swatch::new(0xFBE2D2, 224),
        Token::Glint => Swatch::new(0xF2905E, 209),
        Token::AxonMid => Swatch::new(0xCB7551, 173),
        Token::AxonFar => Swatch::new(0xDCA58C, 180),
        Token::Ok => Swatch::new(0x1B7142, 22),
        Token::Warn => Swatch::new(0x835400, 94),
        Token::Err => Swatch::new(0xAE261C, 124),
        Token::ModeManual => Swatch::new(0x5E7F12, 64),
        Token::ModeAuto => Swatch::new(0x2563EB, 26),
        Token::ModeBypass => Swatch::new(0xD92D20, 160),
        Token::TagPath => Swatch::new(0x1E4ED0, 26),
        Token::ChipImage => Swatch::new(0x7A3514, 94),
        Token::ChipPaste => Swatch::new(0x146E68, 23),
        Token::DiffAdd => Swatch::new(0xE0EAE1, 194),
        Token::DiffDel => Swatch::new(0xF2E1DD, 224),
        Token::DiffAddWord => Swatch::new(0xC5D9CC, 151),
        Token::DiffDelWord => Swatch::new(0xE8C7C2, 181),
        Token::SignAdd => Swatch::new(0x1B7142, 22),
        Token::SignDel => Swatch::new(0xAE261C, 124),
        Token::SynKeyword => Swatch::new(0xB63C0A, 130),
        Token::SynString => Swatch::new(0x1B7142, 22),
        Token::SynNumber => Swatch::new(0x1E4ED0, 26),
        Token::SynType => Swatch::new(0x835400, 94),
        Token::SynFunction => Swatch::new(0x7A3514, 94),
        Token::SynComment => Swatch::new(0x66625A, 59),
        Token::SynPunct => Swatch::new(0x514E48, 239),
    }
}

/// `ui.diff_palette: colour-blind-safe`: blue for added, orange for removed.
/// Only the diff tokens change; `None` keeps the standard value.
const fn colour_blind_dark(token: Token) -> Option<Swatch> {
    Some(match token {
        Token::DiffAdd => Swatch::unpainted_in_256(0x212836),
        Token::DiffDel => Swatch::unpainted_in_256(0x351F18),
        Token::DiffAddWord => Swatch::new(0x323E56, 17),
        Token::DiffDelWord => Swatch::new(0x562C1D, 94),
        Token::SignAdd => Swatch::new(0x86AAF5, 111),
        Token::SignDel => Swatch::new(0xFF7033, 202),
        _ => return None,
    })
}

const fn colour_blind_light(token: Token) -> Option<Swatch> {
    Some(match token {
        Token::DiffAdd => Swatch::new(0xE0E5F2, 189),
        Token::DiffDel => Swatch::new(0xF3E3DB, 223),
        Token::DiffAddWord => Swatch::new(0xC6D1EE, 153),
        Token::DiffDelWord => Swatch::new(0xEACCBE, 216),
        Token::SignAdd => Swatch::new(0x1E4ED0, 26),
        Token::SignDel => Swatch::new(0xB63C0A, 130),
        _ => return None,
    })
}
