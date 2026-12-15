//! The terminal's own cursor (`docs/design/tui.md` §4): a blinking block in
//! `accent`, the one thing that blinks. Lulu sets it when the TUI starts and
//! gives the user's shape and colour back on every way out.

use std::fmt::Write as _;

use crossterm::{cursor::SetCursorStyle, Command};

use crate::theme::Theme;

/// What sets lulu's cursor: a blinking block (DECSCUSR 1), then the accent
/// as its colour (OSC 12, an rgb spec at any colour depth). Under `NO_COLOR`
/// the shape alone: no colour is sent.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(crate) fn set_sequence(theme: &Theme) -> String {
    let mut sequence = String::new();
    let _ = SetCursorStyle::BlinkingBlock.write_ansi(&mut sequence);
    if let Some([r, g, b]) = theme.accent_rgb() {
        let _ = write!(sequence, "\x1b]12;#{r:02X}{g:02X}{b:02X}\x07");
    }
    sequence
}

/// What gives the user's cursor back: their profile's shape (DECSCUSR 0)
/// and colour (OSC 112).
pub(crate) fn restore_sequence() -> String {
    let mut sequence = String::new();
    let _ = SetCursorStyle::DefaultUserShape.write_ansi(&mut sequence);
    sequence.push_str("\x1b]112\x07");
    sequence
}

#[cfg(test)]
mod tests {
    use agent::config::DiffPalette;

    use super::{restore_sequence, set_sequence};
    use crate::theme::{Background, Depth, Theme};

    const BLINKING_BLOCK: &str = "\x1b[1 q";

    fn set(mode: Background, depth: Depth) -> String {
        set_sequence(&Theme::new(mode, depth, DiffPalette::Standard))
    }

    #[test]
    fn the_cursor_is_a_blinking_block_in_the_accent() {
        for depth in [Depth::TrueColor, Depth::Ansi256] {
            assert_eq!(
                set(Background::Dark, depth),
                format!("{BLINKING_BLOCK}\x1b]12;#FF7033\x07"),
                "{depth:?}"
            );
            assert_eq!(
                set(Background::Light, depth),
                format!("{BLINKING_BLOCK}\x1b]12;#B63C0A\x07"),
                "{depth:?}"
            );
        }
        // The colour-blind-safe diffs leave the accent alone.
        let theme = Theme::new(
            Background::Dark,
            Depth::TrueColor,
            DiffPalette::ColourBlindSafe,
        );
        assert!(set_sequence(&theme).contains("\x1b]12;#FF7033\x07"));
    }

    #[test]
    fn no_color_keeps_the_blinking_shape_and_sends_no_colour() {
        for mode in [Background::Dark, Background::Light] {
            let sequence = set(mode, Depth::None);
            assert_eq!(sequence, BLINKING_BLOCK);
            assert!(!sequence.contains("\x1b]12;"));
        }
    }

    #[test]
    fn the_restore_gives_back_the_users_shape_and_colour() {
        assert_eq!(restore_sequence(), "\x1b[0 q\x1b]112\x07");
    }
}
