//! A line diff cut into hunks: the changed rows with a few
//! unchanged ones around them, and the removed/added pairs whose words the
//! renderer emphasizes.

use std::ops::Range;

use similar::{ChangeTag, TextDiff};

/// One row of the line diff.
pub(super) struct HunkRow {
    pub(super) tag: ChangeTag,
    /// 1-based line numbers in the old and the new text.
    pub(super) old: Option<usize>,
    pub(super) new: Option<usize>,
    pub(super) text: String,
}

impl HunkRow {
    /// The number the row shows: the new text's, or the old one's for a
    /// removed row.
    pub(super) fn number(&self) -> Option<usize> {
        self.new.or(self.old)
    }
}

/// Every row of the line diff from `before` to `after`.
pub(super) fn rows(before: &str, after: &str) -> Vec<HunkRow> {
    TextDiff::from_lines(before, after)
        .iter_all_changes()
        .map(|change| HunkRow {
            tag: change.tag(),
            old: change.old_index().map(|at| at + 1),
            new: change.new_index().map(|at| at + 1),
            text: change.value().trim_end_matches(['\n', '\r']).to_string(),
        })
        .collect()
}

/// `(added, removed)` rows.
pub(super) fn counts(rows: &[HunkRow]) -> (usize, usize) {
    let count = |tag| rows.iter().filter(|row| row.tag == tag).count();
    (count(ChangeTag::Insert), count(ChangeTag::Delete))
}

/// The hunks: runs of rows that are changed or within `context` rows of
/// a change, as index ranges into `rows`.
pub(super) fn hunks(rows: &[HunkRow], context: usize) -> Vec<Range<usize>> {
    let changed: Vec<usize> = rows
        .iter()
        .enumerate()
        .filter(|(_, row)| row.tag != ChangeTag::Equal)
        .map(|(at, _)| at)
        .collect();
    let mut out: Vec<Range<usize>> = Vec::new();
    for at in changed {
        let range = at.saturating_sub(context)..(at + context + 1).min(rows.len());
        match out.last_mut() {
            Some(last) if last.end >= range.start => last.end = last.end.max(range.end),
            _ => out.push(range),
        }
    }
    out
}

/// The changed line pairs in `range`: in a run of removed rows followed by
/// added ones, the first removed with the first added, and so on.
pub(super) fn pairs(rows: &[HunkRow], range: Range<usize>) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut at = range.start;
    while at < range.end {
        let removed_start = at;
        while at < range.end && rows[at].tag == ChangeTag::Delete {
            at += 1;
        }
        let added_start = at;
        while at < range.end && rows[at].tag == ChangeTag::Insert {
            at += 1;
        }
        out.extend((removed_start..added_start).zip(added_start..at));
        if at == removed_start {
            at += 1;
        }
    }
    out
}

/// The first `n` lines of `s` (all of it when it has fewer), so syntax
/// highlighting stops at the last line drawn.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub fn first_n_lines(s: &str, n: usize) -> &str {
    if n == 0 {
        return "";
    }
    match s.match_indices('\n').nth(n - 1) {
        Some((at, _)) => &s[..=at],
        None => s,
    }
}

#[cfg(test)]
mod tests {
    use super::super::{CONTEXT_LINES, WHOLE_CONTEXT_LINES};
    use super::*;

    fn numbered(n: usize) -> String {
        (1..=n)
            .map(|at| format!("line {at}\n"))
            .collect::<Vec<_>>()
            .concat()
    }

    #[test]
    fn a_hunk_keeps_one_row_of_context_each_side() {
        let before = numbered(10);
        let after = before.replace("line 5\n", "line five\n");
        let rows = rows(&before, &after);
        let hunks = hunks(&rows, CONTEXT_LINES);
        assert_eq!(hunks.len(), 1);
        let shown: Vec<&str> = rows[hunks[0].clone()]
            .iter()
            .map(|row| row.text.as_str())
            .collect();
        assert_eq!(shown, ["line 4", "line 5", "line five", "line 6"]);
        assert_eq!(counts(&rows), (1, 1));
        assert_eq!(pairs(&rows, hunks[0].clone()), [(4, 5)]);
    }

    /// The detail view's whole diff keeps three rows each side (§9.15).
    #[test]
    fn a_whole_diff_keeps_three_rows_of_context_each_side() {
        let before = numbered(10);
        let after = before.replace("line 5\n", "line five\n");
        let rows = rows(&before, &after);
        let hunks = hunks(&rows, WHOLE_CONTEXT_LINES);
        let shown: Vec<&str> = rows[hunks[0].clone()]
            .iter()
            .map(|row| row.text.as_str())
            .collect();
        assert_eq!(
            shown,
            [
                "line 2",
                "line 3",
                "line 4",
                "line 5",
                "line five",
                "line 6",
                "line 7",
                "line 8"
            ]
        );
    }

    #[test]
    fn changes_two_rows_apart_share_a_hunk_and_further_ones_do_not() {
        let before = numbered(20);
        let near = before
            .replace("line 5\n", "five\n")
            .replace("line 8\n", "eight\n");
        assert_eq!(hunks(&rows(&before, &near), CONTEXT_LINES).len(), 1);
        let far = before
            .replace("line 5\n", "five\n")
            .replace("line 9\n", "nine\n");
        assert_eq!(hunks(&rows(&before, &far), CONTEXT_LINES).len(), 2);
    }

    #[test]
    fn pairs_match_removed_and_added_rows_in_order() {
        let rows = rows("a\nb\nc\nz\n", "A\nB\nz\n");
        // a, b, c removed; A, B added: two pairs, `c` left alone.
        assert_eq!(pairs(&rows, 0..rows.len()), [(0, 3), (1, 4)]);
    }

    #[test]
    fn first_n_lines_stops_after_the_nth_newline() {
        assert_eq!(first_n_lines("a\nb\nc\n", 2), "a\nb\n");
        assert_eq!(first_n_lines("a\nb", 5), "a\nb");
        assert_eq!(first_n_lines("a\n", 0), "");
    }
}
