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
///
/// This is what text a person reads, copies or pipes loses
/// ([`sanitize_text`]): no more than that, so that it stays the text it was.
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

/// `true` when `ch` could make a name, or a command a person is asked to agree
/// to, read as another: what [`is_hostile`] covers, and every character that
/// draws nothing (the soft hyphen, the Arabic letter mark, the word joiner,
/// invisible operators, tag characters, the fillers and the blank braille
/// pattern). Running text keeps these, where they have honest uses.
#[must_use]
fn hides_in_a_name(ch: char) -> bool {
    is_hostile(ch)
        || matches!(
            ch,
            '\u{00AD}'
                | '\u{061C}'
                | '\u{180E}'
                | '\u{2060}'..='\u{2064}'
                | BLANK_BRAILLE
                | '\u{3164}'
                | '\u{E0000}'..='\u{E007F}'
        )
}

/// The braille pattern with no dot: it draws as a space, and drawings made of
/// braille are laid out with it.
const BLANK_BRAILLE: char = '\u{2800}';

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

/// [`sanitize_text`] for words someone else wrote that a person decides by (a
/// plugin's, on its row): every character that draws nothing goes too, but
/// for the blank braille pattern, which becomes a space.
#[must_use]
pub fn strip_hidden(text: &str) -> Cow<'_, str> {
    if text.chars().any(hides_in_a_name) {
        Cow::Owned(
            text.chars()
                .filter_map(|ch| match ch {
                    BLANK_BRAILLE => Some(' '),
                    ch => (!hides_in_a_name(ch)).then_some(ch),
                })
                .collect(),
        )
    } else {
        Cow::Borrowed(text)
    }
}

/// Replace every [`is_hostile`] character, and every other one that draws
/// nothing (the soft hyphen, tag characters, the blank braille pattern and
/// more), with U+FFFD, so the text keeps its length and a reader sees that
/// something was there. For values that name a thing (a path, a branch, a
/// command): removing a character silently could show the name of another
/// real directory (`/tmp/a<RLO>b` as `/tmp/ab`).
#[must_use]
pub fn mark_hostile(text: &str) -> Cow<'_, str> {
    if text.chars().any(hides_in_a_name) {
        Cow::Owned(
            text.chars()
                .map(|ch| if hides_in_a_name(ch) { '\u{FFFD}' } else { ch })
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

    /// Each of these draws nothing, so a name holding one reads as another.
    /// Text that is read, copied or piped keeps them.
    #[test]
    fn characters_that_draw_nothing_are_marked_in_names_and_kept_in_text() {
        for hidden in [
            '\u{ad}',
            '\u{61c}',
            '\u{180e}',
            '\u{2060}',
            '\u{2064}',
            '\u{3164}',
            '\u{2800}',
            '\u{e0000}',
            '\u{e0041}',
            '\u{e007f}',
        ] {
            let text = format!("sa{hidden}fe");
            assert!(!is_hostile(hidden), "{hidden:?}");
            assert!(matches!(sanitize_text(&text), Cow::Borrowed(_)));
            assert_eq!(mark_hostile(&text), "sa\u{fffd}fe");
        }
    }

    #[test]
    fn words_a_person_decides_by_lose_what_draws_nothing() {
        assert_eq!(
            strip_hidden("sa\u{ad}\u{61c}\u{180e}\u{2060}\u{3164}\u{e0041}fe\x1b\u{202e}"),
            "safe"
        );
        // A blank braille pattern is a space there: removing it would shift a
        // braille drawing.
        assert_eq!(strip_hidden("⣿\u{2800}⣿"), "⣿ ⣿");
        assert_eq!(sanitize_text("⣿\u{2800}⣿"), "⣿\u{2800}⣿");
        assert!(matches!(strip_hidden("plain\n\ttext"), Cow::Borrowed(_)));
    }
}
