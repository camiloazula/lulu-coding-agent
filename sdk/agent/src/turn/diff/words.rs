//! Word-level emphasis inside a changed line pair (design spec §9.7): which
//! bytes of the removed line and of the added line changed, so a frontend can
//! tint them on top of the row's tint.

use std::ops::Range;

use similar::{capture_diff_slices, Algorithm, DiffTag};

/// Longer lines (in words) are not compared: a word diff of two long,
/// unrelated lines costs more than the emphasis is worth.
const MAX_WORDS: usize = 1024;

/// The byte ranges that changed in `old` and in `new`, a removed line and
/// the added line paired with it. Both are empty when the two lines share
/// no word (a replaced line, not a changed one), or when either is too long
/// to compare.
pub(super) fn changed(old: &str, new: &str) -> (Vec<Range<usize>>, Vec<Range<usize>>) {
    let (old_words, new_words) = (words(old), words(new));
    if old_words.len() > MAX_WORDS || new_words.len() > MAX_WORDS {
        return (Vec::new(), Vec::new());
    }
    let old_text: Vec<&str> = old_words.iter().map(|range| &old[range.clone()]).collect();
    let new_text: Vec<&str> = new_words.iter().map(|range| &new[range.clone()]).collect();
    let ops = capture_diff_slices(Algorithm::Myers, &old_text, &new_text);
    let shares_a_word = ops.iter().any(|op| {
        op.tag() == DiffTag::Equal
            && old_text[op.old_range()]
                .iter()
                .any(|word| !word.trim().is_empty())
    });
    if !shares_a_word {
        return (Vec::new(), Vec::new());
    }
    let (mut removed, mut added) = (Vec::new(), Vec::new());
    for op in &ops {
        if matches!(op.tag(), DiffTag::Delete | DiffTag::Replace) {
            push_merged(&mut removed, span_of(&old_words, op.old_range()));
        }
        if matches!(op.tag(), DiffTag::Insert | DiffTag::Replace) {
            push_merged(&mut added, span_of(&new_words, op.new_range()));
        }
    }
    (removed, added)
}

/// `text` cut into words: runs of letters, digits and `_`, runs of
/// whitespace, and every other character on its own (so `from_secs(30)`
/// differs from `from_secs(cfg.timeout)` in `30` alone).
fn words(text: &str) -> Vec<Range<usize>> {
    #[derive(PartialEq)]
    enum Class {
        Word,
        Space,
        Other,
    }
    let class = |ch: char| {
        if ch.is_alphanumeric() || ch == '_' {
            Class::Word
        } else if ch.is_whitespace() {
            Class::Space
        } else {
            Class::Other
        }
    };
    let mut out: Vec<Range<usize>> = Vec::new();
    let mut previous: Option<Class> = None;
    for (at, ch) in text.char_indices() {
        let this = class(ch);
        let joins = this != Class::Other && previous.as_ref() == Some(&this);
        match out.last_mut() {
            Some(last) if joins => last.end = at + ch.len_utf8(),
            _ => out.push(at..at + ch.len_utf8()),
        }
        previous = Some(this);
    }
    out
}

/// The bytes the words `range` cover.
fn span_of(words: &[Range<usize>], range: Range<usize>) -> Option<Range<usize>> {
    let first = words.get(range.start)?;
    let last = words.get(range.end.checked_sub(1)?)?;
    Some(first.start..last.end)
}

fn push_merged(out: &mut Vec<Range<usize>>, range: Option<Range<usize>>) {
    let Some(range) = range else { return };
    match out.last_mut() {
        Some(last) if last.end >= range.start => last.end = last.end.max(range.end),
        _ => out.push(range),
    }
}

#[cfg(test)]
mod tests {
    #![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    use super::*;

    fn marked(text: &str, ranges: &[Range<usize>]) -> Vec<String> {
        ranges
            .iter()
            .map(|range| text[range.clone()].to_string())
            .collect()
    }

    #[test]
    fn only_the_changed_words_of_a_pair_are_marked() {
        let old = "    let timeout = Duration::from_secs(30);";
        let new = "    let timeout = Duration::from_secs(cfg.timeout_secs);";
        let (removed, added) = changed(old, new);
        assert_eq!(marked(old, &removed), ["30"]);
        assert_eq!(marked(new, &added), ["cfg.timeout_secs"]);
    }

    #[test]
    fn a_line_sharing_no_word_is_replaced_not_changed() {
        assert_eq!(
            changed("alpha beta", "gamma delta"),
            (Vec::new(), Vec::new())
        );
        // Shared whitespace alone does not make a pair.
        assert_eq!(changed("  a", "  b"), (Vec::new(), Vec::new()));
    }

    #[test]
    fn an_added_word_marks_the_new_line_only() {
        let (removed, added) = changed("call(a)", "call(a, b)");
        assert!(removed.is_empty());
        assert_eq!(marked("call(a, b)", &added), [", b"]);
    }

    #[test]
    fn words_split_identifiers_spaces_and_punctuation() {
        let text = "a_b  c::d(é)";
        let words: Vec<&str> = words(text).into_iter().map(|r| &text[r]).collect();
        assert_eq!(words, ["a_b", "  ", "c", ":", ":", "d", "(", "é", ")"]);
    }

    #[test]
    fn very_long_lines_are_not_compared() {
        let old = "a ".repeat(MAX_WORDS);
        let new = format!("{old}b");
        assert_eq!(changed(&old, &new), (Vec::new(), Vec::new()));
    }
}
