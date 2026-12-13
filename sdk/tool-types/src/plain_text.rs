//! Strip the characters a terminal would obey rather than draw.
//!
//! One definition for every client and capability: a path, a name or a line
//! from a file is untrusted text, and a terminal, a log or a reader treats some
//! characters as instructions (`\x1b]0;x\x07` retitles the window, a bidi
//! override reorders what the user reads, a zero-width character hides one).

use std::borrow::Cow;

/// `true` when a terminal (or a reader) would treat `ch` as an instruction
/// rather than a glyph: C0 controls other than newline and tab, DEL, the C1
/// controls, the Unicode line and paragraph separators, bidi overrides and
/// isolates, and the zero-width characters that hide or reshape neighbours.
#[must_use]
pub fn is_hostile(ch: char) -> bool {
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
#[must_use]
pub fn sanitize_text(text: &str) -> Cow<'_, str> {
    if text.chars().any(is_hostile) {
        Cow::Owned(text.chars().filter(|ch| !is_hostile(*ch)).collect())
    } else {
        Cow::Borrowed(text)
    }
}

/// Replace every [`is_hostile`] character with U+FFFD, so the text keeps its
/// length and a reader sees that something was there. For values that name a
/// thing (a path, a branch): removing a character silently could show the name
/// of another real directory (`/tmp/a<RLO>b` as `/tmp/ab`).
#[must_use]
pub fn mark_hostile(text: &str) -> Cow<'_, str> {
    if text.chars().any(is_hostile) {
        Cow::Owned(
            text.chars()
                .map(|ch| if is_hostile(ch) { '\u{FFFD}' } else { ch })
                .collect(),
        )
    } else {
        Cow::Borrowed(text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn marking_keeps_the_place_of_what_it_replaces() {
        assert_eq!(mark_hostile("/tmp/a\u{202e}b"), "/tmp/a\u{fffd}b");
        assert_eq!(mark_hostile("a\x1b]0;x\x07"), "a\u{fffd}]0;x\u{fffd}");
        assert!(matches!(mark_hostile("plain\n\ttext"), Cow::Borrowed(_)));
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
}
