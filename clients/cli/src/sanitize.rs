//! Strip the characters a terminal would obey rather than draw.
//!
//! Everything the TUI shows is untrusted text: model deltas, tool results, a
//! project file echoed back through `read`. A result carrying `\x1b]0;x\x07`
//! retitles the window, `\x1b[2J` wipes the screen, a bidi override reorders
//! what the user reads, and a zero-width joiner hides a character from view.
//! Ratatui's buffer rendering happens to drop control graphemes on the way to
//! the viewport, but the scrollback path prints spans verbatim and one-shot
//! mode prints deltas straight to stdout. This module is the explicit
//! guarantee those paths share, applied where text becomes terminal or
//! clipboard output.

use std::borrow::Cow;

use ratatui::text::Line;

/// `true` when a terminal (or a reader) would treat `ch` as an instruction
/// rather than a glyph: C0 controls other than newline and tab, DEL, the C1
/// controls, the Unicode line and paragraph separators, bidi overrides and
/// isolates, and the zero-width characters that hide or reshape neighbours.
pub(crate) fn is_hostile(ch: char) -> bool {
    matches!(
        ch,
        '\u{0000}'..='\u{0008}'
            | '\u{000B}'..='\u{001F}'
            | '\u{007F}'
            | '\u{0080}'..='\u{009F}'
            | '\u{200B}'..='\u{200F}'
            | '\u{2028}'
            | '\u{2029}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2066}'..='\u{2069}'
            | '\u{FEFF}'
    )
}

/// Remove every [`is_hostile`] character. Text that needs no change is
/// returned borrowed, so the common clean case allocates nothing.
pub(crate) fn sanitize_text(text: &str) -> Cow<'_, str> {
    if text.chars().any(is_hostile) {
        Cow::Owned(text.chars().filter(|ch| !is_hostile(*ch)).collect())
    } else {
        Cow::Borrowed(text)
    }
}

/// [`sanitize_text`] over every span of every line, keeping styles intact.
pub(crate) fn sanitize_lines(mut lines: Vec<Line<'static>>) -> Vec<Line<'static>> {
    for line in &mut lines {
        for span in &mut line.spans {
            if let Cow::Owned(clean) = sanitize_text(&span.content) {
                span.content = Cow::Owned(clean);
            }
        }
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::style::{Color, Style};
    use ratatui::text::Span;

    #[test]
    fn clean_text_is_returned_borrowed() {
        assert!(matches!(
            sanitize_text("plain text, with\ttabs\nand newlines"),
            Cow::Borrowed(_)
        ));
    }

    #[test]
    fn escape_sequences_lose_their_control_bytes() {
        assert_eq!(sanitize_text("a\x1b]0;x\x07b\x1b[2Jc"), "a]0;xb[2Jc");
        assert_eq!(sanitize_text("cr\r\nlf"), "cr\nlf");
        assert_eq!(sanitize_text("del\x7f nul\0"), "del nul");
        assert_eq!(sanitize_text("c1\u{9b}31m"), "c131m");
    }

    #[test]
    fn invisible_and_bidi_characters_are_dropped() {
        assert_eq!(sanitize_text("zero\u{200b}width\u{feff}"), "zerowidth");
        assert_eq!(sanitize_text("\u{202e}txet\u{202c}"), "txet");
        assert_eq!(sanitize_text("\u{2066}iso\u{2069}"), "iso");
        assert_eq!(sanitize_text("line\u{2028}para\u{2029}"), "linepara");
        // Ordinary wide and combining characters survive untouched.
        assert_eq!(sanitize_text("你好 é ✓"), "你好 é ✓");
    }

    #[test]
    fn lines_keep_their_styles_while_losing_controls() {
        let style = Style::default().fg(Color::Red);
        let lines = sanitize_lines(vec![Line::from(vec![
            Span::raw("ok"),
            Span::styled("\x1b[2Jred", style),
        ])]);
        assert_eq!(lines[0].spans[0].content, "ok");
        assert_eq!(lines[0].spans[1].content, "[2Jred");
        assert_eq!(lines[0].spans[1].style, style);
    }
}
