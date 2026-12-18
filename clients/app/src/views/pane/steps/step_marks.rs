//! The search's matches on the Steps tab, marked where they are drawn: in a
//! row of lines by bytes, and in a diff where the code starts after its sign.

use std::ops::Range;

use agent::turn::detail;
use gpui_kit::HighlightStyle;

use crate::theme::{Tokens, STRONG};
use crate::views::transcript::{DiffBlock, DiffRow, Marks};

/// Chars before the code in a diff's row of content: the sign and a space.
const PREFIX: usize = 2;
/// Chars a tab is drawn as in a diff.
const TAB: usize = 4;

/// The matches of a search in a diff, by row of the block. A row of the
/// content is `<sign> <code>` (`agent::turn::detail`), so a match in the code
/// starts two chars in; a tab in it is the four spaces the block draws.
pub(super) fn diff_marks(
    lines: &[detail::DetailRow],
    block: &DiffBlock,
    found: &[(usize, usize)],
    current: Option<usize>,
    query_len: usize,
    tokens: &Tokens,
) -> Marks {
    let mut marks = Marks::new();
    for (nth, (row, from)) in found.iter().enumerate() {
        let (Some(content), Some(DiffRow::Line(drawn))) = (lines.get(*row), block.rows.get(*row))
        else {
            continue;
        };
        let Some(start) = from.checked_sub(PREFIX) else {
            continue;
        };
        let code: Vec<char> = content.text.chars().skip(PREFIX).collect();
        // Chars of the drawn text up to the original char `at`.
        let drawn_chars = |at: usize| -> usize {
            code.iter()
                .take(at)
                .map(|ch| if *ch == '\t' { TAB } else { 1 })
                .sum()
        };
        let end = (start + query_len).min(code.len());
        let byte = |chars: usize| {
            drawn
                .text
                .char_indices()
                .nth(chars)
                .map_or(drawn.text.len(), |(at, _)| at)
        };
        let range = byte(drawn_chars(start))..byte(drawn_chars(end));
        let style = HighlightStyle {
            background_color: Some(tokens.accent_soft),
            font_weight: (current == Some(nth)).then_some(STRONG),
            ..HighlightStyle::default()
        };
        marks.entry(*row).or_default().push((range, style));
    }
    marks
}

/// The matches in line `row` as highlight ranges (bytes): on `accent_soft`,
/// the current one bold.
pub(super) fn marks_in(
    text: &str,
    row: usize,
    found: &[(usize, usize)],
    current: Option<usize>,
    query_len: usize,
    tokens: &Tokens,
) -> Vec<(Range<usize>, HighlightStyle)> {
    found
        .iter()
        .enumerate()
        .filter(|(_, (at, _))| *at == row)
        .map(|(nth, (_, from))| {
            let start = text
                .char_indices()
                .nth(*from)
                .map_or(text.len(), |(byte, _)| byte);
            let end = text
                .char_indices()
                .nth(from + query_len)
                .map_or(text.len(), |(byte, _)| byte);
            let style = HighlightStyle {
                background_color: Some(tokens.accent_soft),
                font_weight: (current == Some(nth)).then_some(STRONG),
                ..HighlightStyle::default()
            };
            (start..end, style)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use agent::present;
    use agent::turn::detail::Content;
    use agent::turn::diff::Extent;

    use super::*;

    /// A match in a diff is marked on its row of the block, after the sign
    /// and through the four spaces a tab is drawn as.
    #[test]
    fn a_match_in_a_diff_is_marked_where_the_code_is_drawn() {
        let tokens = Tokens::dark();
        let change = present::FileChange {
            path: "a.txt".to_string(),
            before: Some("keep\n\told thing\n".to_string()),
            after: "keep\n\tnew thing\n".to_string(),
        };
        let block = DiffBlock::build(
            &change,
            Extent::Whole,
            &gpui_kit::component::highlighter::HighlightTheme::default_dark(),
            &tokens,
        );
        let lines = Content::Diff(change).lines();
        let found = detail::occurrences(lines.iter().map(|row| row.text.as_str()), "thing");
        assert_eq!(found.len(), 2, "one in the removed line, one in the added");
        let marks = diff_marks(&lines, &block, &found, Some(1), 5, &tokens);
        for (row, ranges) in &marks {
            let Some(DiffRow::Line(line)) = block.rows.get(*row) else {
                panic!("a code row");
            };
            let (range, style) = &ranges[0];
            assert_eq!(&line.text[range.clone()], "thing", "{}", line.text);
            assert_eq!(
                style.font_weight.is_some(),
                found[1].0 == *row,
                "only the current match is bold"
            );
        }
        assert_eq!(marks.len(), 2);
        // A match in the sign cell is not in the code.
        assert!(diff_marks(&lines, &block, &[(found[0].0, 0)], None, 1, &tokens).is_empty());
    }

    #[test]
    fn a_match_is_marked_by_bytes_not_chars() {
        let tokens = Tokens::dark();
        let marks = marks_in("é timeout", 0, &[(0, 2)], Some(0), 7, &tokens);
        assert_eq!(marks.len(), 1);
        assert_eq!(marks[0].0, 3..10, "after the two-byte é and the space");
        assert_eq!(marks[0].1.font_weight, Some(STRONG));
        let others = marks_in("é timeout", 0, &[(0, 2)], Some(1), 7, &tokens);
        assert_eq!(others[0].1.font_weight, None, "only the current is bold");
        assert!(marks_in("x", 1, &[(0, 0)], None, 1, &tokens).is_empty());
    }
}
