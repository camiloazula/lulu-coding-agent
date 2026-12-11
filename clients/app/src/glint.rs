//! The light that crosses a line of text (`app.md` §5, §7): a short window of
//! letters in the `glint` colour that moves from the first letter to past the
//! last, then rests before it comes round again. The live line's word and a
//! running session's title in the sidebar both have it, so the rule is here,
//! once, and pure: which letters are lit at which step.

use std::ops::Range;

use gpui_kit::HighlightStyle;

use crate::theme::Tokens;

/// Letters the light is wide.
pub const WIDTH: usize = 3;

/// Where the light's head is at `step` on text of `letters` letters. A round
/// is `letters + WIDTH + rest` steps: the head runs from 0 (the first letter)
/// to `letters + 1`, where the last letter is the last one lit
/// ([`on_text`]), and the light then rests for the `rest + 1` steps that are
/// left before the round starts over.
#[must_use]
pub fn head(step: u64, letters: usize, rest: usize) -> usize {
    usize::try_from(step).unwrap_or(usize::MAX) % (letters + WIDTH + rest)
}

/// Whether the light is on some letter of a text of `letters` letters with its
/// head at `head` (past the last letter it is at rest).
#[must_use]
pub const fn on_text(head: usize, letters: usize) -> bool {
    letters > 0 && head + 1 < letters + WIDTH
}

/// The byte ranges of `text` the light covers with its head at `head`: a letter
/// is lit from the step its head reaches it until the light has crossed
/// [`WIDTH`] letters of it.
#[must_use]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub fn lit(text: &str, head: usize) -> Vec<Range<usize>> {
    text.char_indices()
        .enumerate()
        .filter(|(at, _)| *at <= head && head < *at + WIDTH)
        .map(|(_, (byte, c))| byte..byte + c.len_utf8())
        .collect()
}

/// [`lit`] as the highlights `StyledText` takes, in `glint`.
#[must_use]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub fn marks(text: &str, head: usize, t: &Tokens) -> Vec<(Range<usize>, HighlightStyle)> {
    lit(text, head)
        .into_iter()
        .map(|range| {
            (
                range,
                HighlightStyle {
                    color: Some(t.glint),
                    ..HighlightStyle::default()
                },
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(text: &str, head: usize) -> Vec<String> {
        lit(text, head)
            .into_iter()
            .map(|range| text[range].to_string())
            .collect()
    }

    #[test]
    fn the_light_enters_at_the_first_letter_and_widens_to_three() {
        assert_eq!(words("Running", 0), ["R"]);
        assert_eq!(words("Running", 1), ["R", "u"]);
        assert_eq!(words("Running", 2), ["R", "u", "n"]);
        assert_eq!(words("Running", 3), ["u", "n", "n"]);
    }

    #[test]
    fn it_leaves_by_the_last_letter_and_rests() {
        // The head reaches the last letter, and goes on past it: three, two,
        // then one letter are lit; after that nothing is, until the round is
        // over.
        assert_eq!(words("Running", 6), ["i", "n", "g"]);
        assert_eq!(words("Running", 7), ["n", "g"]);
        assert_eq!(words("Running", 8), ["g"]);
        assert!(words("Running", 9).is_empty());
        assert!(on_text(8, 7));
        assert!(!on_text(9, 7));
        assert!(!on_text(0, 0), "a title of no letters is never lit");
    }

    #[test]
    fn a_round_is_the_letters_the_width_and_the_rest_and_then_it_starts_over() {
        let round = 7 + WIDTH + 40;
        assert_eq!(head(0, 7, 40), 0);
        assert_eq!(head(round as u64 - 1, 7, 40), round - 1);
        assert_eq!(head(round as u64, 7, 40), 0);
        assert!(!on_text(head(20, 7, 40), 7), "resting at step 20");
    }

    #[test]
    fn a_title_shorter_than_the_light_is_lit_whole_and_a_wide_letter_whole() {
        assert_eq!(words("Go", 0), ["G"]);
        assert_eq!(words("Go", 1), ["G", "o"]);
        assert_eq!(words("Go", 2), ["G", "o"]);
        assert_eq!(words("Go", 3), ["o"]);
        assert!(words("Go", 4).is_empty());
        assert!(on_text(3, 2) && !on_text(4, 2));
        // Ranges are in bytes: a two-byte letter is one letter.
        assert_eq!(words("éa", 0), ["é"]);
        assert_eq!(lit("éa", 1), [0..2, 2..3]);
    }
}
