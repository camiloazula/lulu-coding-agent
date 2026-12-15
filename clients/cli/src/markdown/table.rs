//! Markdown table rendering with full box-drawing borders.
//!
//! pulldown-cmark gives us per-cell events. We accumulate them into a 2D
//! grid (header + body rows, each row is a list of cells, each cell is a
//! list of styled spans), then at render time:
//!
//!   1. Decide column widths to fit the viewport (proportional shrink
//!      with a per-column floor).
//!   2. Wrap each cell's content within its column width.
//!   3. Emit Unicode box-drawing borders: outer frame + a divider rule
//!      between every row (not just under the header).
//!
//! Layout:
//!
//! ```text
//! ┌────────┬───────────┬───────────┐
//! │ Col 1  │ Col 2     │ Col 3     │
//! ├────────┼───────────┼───────────┤
//! │ Cell A │ Cell B    │ Cell C    │
//! │ wraps  │           │ wraps to  │
//! │ here   │           │ multiple  │
//! │        │           │ lines     │
//! ├────────┼───────────┼───────────┤
//! │ ...    │ ...       │ ...       │
//! └────────┴───────────┴───────────┘
//! ```

use ratatui::{
    style::Style,
    text::{Line, Span},
};
use unicode_width::UnicodeWidthStr;

use crate::theme::theme;

type Cell = Vec<Span<'static>>;
type Row = Vec<Cell>;

pub(crate) struct TableBuilder {
    head: Option<Row>,
    body: Vec<Row>,
    in_head: bool,
    cur_row: Row,
    cur_cell: Cell,
    style_stack: Vec<Style>,
}

impl TableBuilder {
    pub(crate) fn new() -> Self {
        Self {
            head: None,
            body: Vec::new(),
            in_head: false,
            cur_row: Vec::new(),
            cur_cell: Vec::new(),
            style_stack: Vec::new(),
        }
    }

    pub(crate) fn begin_head(&mut self) {
        self.in_head = true;
    }
    pub(crate) fn end_head(&mut self) {
        self.in_head = false;
        let row = std::mem::take(&mut self.cur_row);
        if !row.is_empty() {
            self.head = Some(row);
        }
    }

    pub(crate) fn begin_row(&mut self) {
        self.cur_row.clear();
    }
    pub(crate) fn end_row(&mut self) {
        let row = std::mem::take(&mut self.cur_row);
        if !row.is_empty() && !self.in_head {
            self.body.push(row);
        }
    }

    pub(crate) fn begin_cell(&mut self) {
        self.cur_cell.clear();
    }
    pub(crate) fn end_cell(&mut self) {
        let cell = std::mem::take(&mut self.cur_cell);
        self.cur_row.push(cell);
    }

    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    pub(crate) fn push_text(&mut self, t: &str) {
        let style = self.merged_style();
        self.cur_cell.push(Span::styled(t.to_string(), style));
    }

    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    pub(crate) fn push_styled(&mut self, content: String, base: Style) {
        let mut s = base;
        for layer in &self.style_stack {
            s = s.patch(*layer);
        }
        self.cur_cell.push(Span::styled(content, s));
    }

    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    pub(crate) fn push_style(&mut self, s: Style) {
        self.style_stack.push(s);
    }
    pub(crate) fn pop_style(&mut self) {
        self.style_stack.pop();
    }

    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    fn merged_style(&self) -> Style {
        let mut s = Style::default();
        for layer in &self.style_stack {
            s = s.patch(*layer);
        }
        s
    }

    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    pub(crate) fn render(self, width: u16) -> Vec<Line<'static>> {
        let all_rows: Vec<&Row> = self.head.iter().chain(self.body.iter()).collect();
        let num_cols = all_rows.iter().map(|r| r.len()).max().unwrap_or(0);
        if num_cols == 0 {
            return Vec::new();
        }

        // Chrome = vertical separators (`│ ... │ ... │`). Each separator
        // is " │ " = 3 cells, plus outer `│ ` and ` │` = 4 cells. There
        // are (num_cols - 1) interior separators + 2 outer edges.
        let chrome = 3 * num_cols.saturating_sub(1) + 4;
        let inner_budget = (width as usize).saturating_sub(chrome).max(num_cols);
        let col_widths = compute_col_widths(&all_rows, num_cols, inner_budget);

        let mut lines: Vec<Line<'static>> = Vec::new();
        lines.push(border_row(&col_widths, BorderRow::Top));

        if let Some(head) = &self.head {
            lines.extend(render_row(head, &col_widths));
            lines.push(border_row(&col_widths, BorderRow::Mid));
        }

        let body_len = self.body.len();
        for (row_index, row) in self.body.iter().enumerate() {
            lines.extend(render_row(row, &col_widths));
            if row_index + 1 < body_len {
                lines.push(border_row(&col_widths, BorderRow::Mid));
            }
        }

        lines.push(border_row(&col_widths, BorderRow::Bottom));
        lines
    }
}

/// Assign each column a width. Start at "max natural content width per
/// column"; while the total exceeds the viewport budget, take a cell from
/// the widest column, so narrow columns keep their text and the table never
/// grows wider than the budget (a wider row would wrap and break its
/// borders). No column goes under 4 cells while the budget has room for
/// that, so text stays readable instead of single-character columns.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn compute_col_widths(rows: &[&Row], num_cols: usize, budget: usize) -> Vec<usize> {
    let mut widths: Vec<usize> = (0..num_cols)
        .map(|i| {
            rows.iter()
                .map(|row| {
                    row.get(i).map_or(0, |cell| {
                        cell.iter()
                            .map(|s| UnicodeWidthStr::width(s.content.as_ref()))
                            .sum::<usize>()
                    })
                })
                .max()
                .unwrap_or(0)
                .max(4)
        })
        .collect();
    let min_per_col = (budget / num_cols.max(1)).clamp(1, 4);
    let mut total: usize = widths.iter().sum();
    while total > budget {
        let Some(widest) = widths
            .iter_mut()
            .filter(|w| **w > min_per_col)
            .max_by_key(|w| **w)
        else {
            break;
        };
        *widest -= 1;
        total -= 1;
    }
    widths
}

/// One logical row → one or more visual lines, each starting/ending with
/// the outer `│` border and column-separated by interior `│`. Cell
/// content is pre-wrapped within `col_widths[i]`, so the resulting Lines
/// fit exactly and `Paragraph::wrap` never has to re-split them.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn render_row(row: &Row, col_widths: &[usize]) -> Vec<Line<'static>> {
    let cell_lines: Vec<Vec<String>> = row
        .iter()
        .enumerate()
        .map(|(i, cell)| {
            let plain: String = cell.iter().map(|s| s.content.as_ref()).collect();
            let collapsed = plain.replace('\n', " ");
            let w = col_widths.get(i).copied().unwrap_or(0).max(1);
            if collapsed.is_empty() {
                vec![String::new()]
            } else {
                wrap_to_fit(&collapsed, w)
            }
        })
        .collect();

    let row_height = cell_lines.iter().map(Vec::len).max().unwrap_or(1).max(1);
    let border = || Span::styled("│".to_string(), Style::default().fg(theme().hint));

    (0..row_height)
        .map(|visual_row| {
            let mut spans: Vec<Span<'static>> = Vec::new();
            spans.push(border());
            for (i, lines) in cell_lines.iter().enumerate() {
                if i > 0 {
                    spans.push(border());
                }
                let target = col_widths.get(i).copied().unwrap_or(0);
                let text = lines.get(visual_row).cloned().unwrap_or_default();
                let used = UnicodeWidthStr::width(text.as_str());
                spans.push(Span::raw(" "));
                spans.push(Span::raw(text));
                if used < target {
                    spans.push(Span::raw(" ".repeat(target - used)));
                }
                spans.push(Span::raw(" "));
            }
            spans.push(border());
            Line::from(spans)
        })
        .collect()
}

/// `text` wrapped so every line is at most `width` cells as the padding
/// and the terminal measure it. textwrap counts by character, so a
/// grapheme like `⚠️` (2 cells) counts 1 and a line can come back a cell
/// too wide; it is wrapped narrower until every line fits.
fn wrap_to_fit(text: &str, width: usize) -> Vec<String> {
    let mut wrap_at = width;
    loop {
        let lines: Vec<String> = textwrap::wrap(text, wrap_at)
            .into_iter()
            .map(std::borrow::Cow::into_owned)
            .collect();
        if wrap_at == 1
            || lines
                .iter()
                .all(|line| UnicodeWidthStr::width(line.as_str()) <= width)
        {
            return lines;
        }
        wrap_at -= 1;
    }
}

#[derive(Copy, Clone)]
enum BorderRow {
    /// `┌─┬─┐`
    Top,
    /// `├─┼─┤`
    Mid,
    /// `└─┴─┘`
    Bottom,
}

#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn border_row(col_widths: &[usize], kind: BorderRow) -> Line<'static> {
    let (left, mid, right) = match kind {
        BorderRow::Top => ('┌', '┬', '┐'),
        BorderRow::Mid => ('├', '┼', '┤'),
        BorderRow::Bottom => ('└', '┴', '┘'),
    };
    let mut s = String::new();
    s.push(left);
    for (i, &w) in col_widths.iter().enumerate() {
        if i > 0 {
            s.push(mid);
        }
        // +2 for the " <content> " padding cells inside each column.
        s.extend(std::iter::repeat_n('─', w + 2));
    }
    s.push(right);
    Line::from(Span::styled(s, Style::default().fg(theme().hint)))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// textwrap counts `⚠️` (a character and a variation selector, 2 cells)
    /// as 1, so at some widths its lines came back a cell too wide for
    /// their column; every line fits now.
    #[test]
    fn a_wrapped_cell_fits_its_column_as_the_terminal_measures_it() {
        let text = "⚠️ maybe ⚠️ maybe ⚠️ maybe";
        for width in 2..30 {
            for line in wrap_to_fit(text, width) {
                assert!(
                    UnicodeWidthStr::width(line.as_str()) <= width,
                    "{width}: {line}"
                );
            }
        }
        assert_eq!(wrap_to_fit("plain words", 20), ["plain words"]);
    }
}
