//! Long pastes in the input (tui.md §9.1, app.md §9.1), the same in every
//! frontend. A paste over the threshold is held apart and the buffer shows a
//! chip, `[Pasted text #3 · 212 lines]`, in its place; the chip is swapped
//! back for the text when the message is sent. The chip is plain buffer text,
//! like `[Image #N]`: it moves, wraps and deletes with the words around it.

use std::collections::HashMap;
use std::hash::BuildHasher;
use std::ops::Range;

/// A paste of more lines than this becomes a chip.
pub const MAX_INLINE_LINES: usize = 3;
/// A paste of more characters than this becomes a chip, whatever its lines.
pub const MAX_INLINE_CHARS: usize = 800;

/// What every chip starts with. The id follows, then ` · `, the size, `]`.
const PREFIX: &str = "[Pasted text #";
const SEPARATOR: &str = " · ";
/// No chip is longer: the prefix, an id, the separator, a size with its
/// thousands grouped and its unit. Bounds the scan for the closing `]`.
const MAX_CHIP_CHARS: usize = 64;

/// A paste held apart from the buffer, under the chip that stands for it.
#[derive(Clone, Debug)]
pub struct PastedText {
    pub chip: String,
    pub text: String,
}

/// Whether `text` is too long to sit in the input as it is: more than
/// [`MAX_INLINE_LINES`] lines, or more than [`MAX_INLINE_CHARS`] characters.
pub fn is_long(text: &str) -> bool {
    text.lines().count() > MAX_INLINE_LINES || text.chars().count() > MAX_INLINE_CHARS
}

/// The chip for paste `id` of `text`: its line count, or its character count
/// when it is all one line.
pub fn chip_label(id: usize, text: &str) -> String {
    let lines = text.lines().count();
    let size = if lines > 1 {
        format!("{lines} lines")
    } else {
        format!(
            "{} chars",
            crate::present::exact_tokens(text.chars().count())
        )
    };
    format!("{PREFIX}{id}{SEPARATOR}{size}]")
}

/// Normalise a paste's line ends as the buffer holds them: `\r\n` and a lone
/// `\r` become `\n`, so a Windows or classic-Mac clipboard leaves no stray CR.
pub fn normalise_newlines(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

/// Where chips sit in `chars`, as char ranges with the id each names: every
/// run shaped like a chip. Whether the id is a paste this composer holds is
/// the caller's to check.
pub fn chip_ranges(chars: &[char]) -> Vec<(Range<usize>, usize)> {
    let prefix: Vec<char> = PREFIX.chars().collect();
    let separator: Vec<char> = SEPARATOR.chars().collect();
    let mut found = Vec::new();
    let mut at = 0;
    while at < chars.len() {
        if chars[at] != '[' || !chars[at..].starts_with(&prefix) {
            at += 1;
            continue;
        }
        let digits_from = at + prefix.len();
        let digits = chars[digits_from..]
            .iter()
            .take_while(|ch| ch.is_ascii_digit())
            .count();
        let after_id = digits_from + digits;
        let window_end = (at + MAX_CHIP_CHARS).min(chars.len());
        let close = chars[after_id.min(window_end)..window_end]
            .iter()
            .position(|ch| *ch == ']' || *ch == '[' || *ch == '\n');
        let id = chars[digits_from..after_id]
            .iter()
            .collect::<String>()
            .parse::<usize>();
        match (id, close) {
            (Ok(id), Some(len))
                if chars[after_id..].starts_with(&separator) && chars[after_id + len] == ']' =>
            {
                let end = after_id + len + 1;
                found.push((at..end, id));
                at = end;
            }
            _ => at += 1,
        }
    }
    found
}

/// The paste whose chip reads exactly `chip`, among the `pastes` held.
fn held_in<'a, S: BuildHasher>(
    chip: &[char],
    pastes: &'a HashMap<usize, PastedText, S>,
) -> Option<&'a PastedText> {
    let id = chip_ranges(chip)
        .into_iter()
        .find(|(range, _)| range.start == 0 && range.end == chip.len())
        .map(|(_, id)| id)?;
    let held = pastes.get(&id)?;
    (held.chip.chars().eq(chip.iter().copied())).then_some(held)
}

/// Where the chips of the `pastes` held sit in `chars`: a chip that was edited
/// or that names no paste is not among them.
pub fn held_ranges<S: BuildHasher>(
    chars: &[char],
    pastes: &HashMap<usize, PastedText, S>,
) -> Vec<Range<usize>> {
    chip_ranges(chars)
        .into_iter()
        .filter(|(range, _)| held_in(&chars[range.clone()], pastes).is_some())
        .map(|(range, _)| range)
        .collect()
}

/// `text` with each chip of a paste held swapped for the text it stands for.
/// One pass, left to right: a chip written inside a pasted text is that text,
/// not another paste. A chip that was edited, or that names no paste, stays as
/// it is.
pub fn expand<S: BuildHasher>(text: &str, pastes: &HashMap<usize, PastedText, S>) -> String {
    if pastes.is_empty() {
        return text.to_string();
    }
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut from = 0;
    for range in held_ranges(&chars, pastes) {
        let Some(held) = held_in(&chars[range.clone()], pastes) else {
            continue;
        };
        out.extend(&chars[from..range.start]);
        out.push_str(&held.text);
        from = range.end;
    }
    out.extend(&chars[from..]);
    out
}

/// Whether the chip `text` names paste `id` among the `pastes` held, written
/// exactly as it was.
pub fn holds<S: BuildHasher>(
    id: usize,
    text: &str,
    pastes: &HashMap<usize, PastedText, S>,
) -> bool {
    pastes.get(&id).is_some_and(|held| held.chip == text)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chars(text: &str) -> Vec<char> {
        text.chars().collect()
    }

    fn lines(n: usize) -> String {
        (1..=n)
            .map(|i| format!("line {i}\n"))
            .collect::<Vec<_>>()
            .concat()
    }

    #[test]
    fn four_lines_or_801_chars_are_long_and_less_is_not() {
        assert!(!is_long(&lines(3)));
        assert!(is_long(&lines(4)));
        assert!(!is_long(&"x".repeat(800)));
        assert!(is_long(&"x".repeat(801)));
        assert!(!is_long(""));
    }

    #[test]
    fn a_trailing_newline_is_not_a_line() {
        assert!(!is_long("a\nb\nc\n"));
        assert!(!is_long("a\nb\nc"));
    }

    #[test]
    fn the_chip_says_lines_or_chars_for_one_long_line() {
        assert_eq!(chip_label(3, &lines(212)), "[Pasted text #3 · 212 lines]");
        assert_eq!(
            chip_label(1, &"x".repeat(4_100)),
            "[Pasted text #1 · 4,100 chars]"
        );
        assert_eq!(
            chip_label(2, &format!("{}\n", "x".repeat(900))),
            "[Pasted text #2 · 901 chars]",
            "one line is counted in chars, its newline among them"
        );
    }

    #[test]
    fn newlines_are_normalised() {
        assert_eq!(normalise_newlines("a\r\nb\rc\n"), "a\nb\nc\n");
    }

    #[test]
    fn a_chip_is_found_where_it_sits() {
        let text = chars("why [Pasted text #12 · 40 lines] and [Pasted text #3 · 5,000 chars]!");
        let found = chip_ranges(&text);
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].1, 12);
        assert_eq!(
            text[found[0].0.clone()].iter().collect::<String>(),
            "[Pasted text #12 · 40 lines]"
        );
        assert_eq!(found[1].1, 3);
        assert_eq!(
            text[found[1].0.clone()].iter().collect::<String>(),
            "[Pasted text #3 · 5,000 chars]"
        );
    }

    #[test]
    fn two_chips_in_a_row_are_two() {
        let text = chars("[Pasted text #1 · 9 lines][Pasted text #2 · 9 lines]");
        assert_eq!(chip_ranges(&text).len(), 2);
    }

    #[test]
    fn text_that_only_looks_like_a_chip_is_not_one() {
        for not_a_chip in [
            "[Pasted text #]",
            "[Pasted text # · 9 lines]",
            "[Pasted text #1]",
            "[Pasted text #1 - 9 lines]",
            "[Pasted text #1 · 9 lines",
            "[Pasted text #1 · 9\nlines]",
            "[Pasted text #99999999999999999999999999 · 9 lines]",
            "[Image #1]",
            "Pasted text #1 · 9 lines",
        ] {
            let found = chip_ranges(&chars(not_a_chip));
            assert!(found.is_empty(), "{not_a_chip:?} -> {found:?}");
        }
    }

    #[test]
    fn a_chip_inside_a_broken_one_is_still_found() {
        let text = chars("[Pasted text #1 · [Pasted text #2 · 9 lines]");
        let found = chip_ranges(&text);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].1, 2);
    }

    fn held(id: usize, text: &str) -> HashMap<usize, PastedText> {
        let chip = chip_label(id, text);
        HashMap::from([(
            id,
            PastedText {
                chip,
                text: text.to_string(),
            },
        )])
    }

    #[test]
    fn a_held_chip_is_swapped_for_its_text_and_an_edited_one_stays() {
        let body = lines(5);
        let pastes = held(1, &body);
        let chip = chip_label(1, &body);
        assert_eq!(
            expand(&format!("see {chip} now"), &pastes),
            format!("see {body} now")
        );
        let edited = chip.replace("5 lines", "6 lines");
        assert_eq!(expand(&edited, &pastes), edited, "an edited chip is text");
        let other = chip_label(2, &body);
        assert_eq!(expand(&other, &pastes), other, "no paste #2 is held");
        assert_eq!(expand("plain", &HashMap::new()), "plain");
    }

    #[test]
    fn a_chip_inside_a_pasted_text_is_that_text_not_another_paste() {
        let inner = chip_label(2, &lines(9));
        let body = format!("{inner}\n{}", lines(4));
        let mut pastes = held(1, &body);
        pastes.extend(held(2, &lines(9)));
        let outer = chip_label(1, &body);
        assert_eq!(expand(&outer, &pastes), body);
    }

    #[test]
    fn holding_reads_the_chip_exactly() {
        let body = lines(5);
        let pastes = held(3, &body);
        let chip = chip_label(3, &body);
        assert!(holds(3, &chip, &pastes));
        assert!(!holds(3, "[Pasted text #3 · 6 lines]", &pastes));
        assert!(!holds(4, &chip, &pastes));
        let chars = chars(&format!("a {chip} b"));
        assert_eq!(
            held_ranges(&chars, &pastes),
            vec![2..2 + chip.chars().count()]
        );
    }
}
