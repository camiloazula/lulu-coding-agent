//! A row's cells: the columns every row lines up on, the label's and the
//! value's spans, and a line spread across the width.

use ratatui::{
    style::{Modifier, Style},
    text::{Line, Span},
};

use super::{Row, RowKind};
use crate::glyph::Glyph;
use crate::theme::theme;
use crate::ui_text::display_width;

/// Between the label column and a row's description.
pub(super) const LABEL_GAP: usize = 2;
/// The widest the label column grows; a longer label overflows it (design
/// spec §9.12). The one 32: the sessions sheet cuts its titles to it.
pub(crate) const MAX_LABEL: usize = 32;
/// The widths every row lines up on.
#[derive(Clone, Copy, Debug)]
pub(super) struct Columns {
    /// The widest label, at most [`MAX_LABEL`].
    pub(super) label: usize,
    /// Some row is a choice, so every row keeps the mark's two cells.
    pub(super) marks: bool,
}

impl Columns {
    /// Taken over every row, not only those the filter keeps, so the
    /// columns hold still while the filter narrows the list.
    pub(super) fn of(rows: &[Row]) -> Self {
        Self {
            label: rows
                .iter()
                .map(|row| display_width(&row.label))
                .max()
                .unwrap_or(0)
                .min(MAX_LABEL),
            marks: rows
                .iter()
                .any(|row| matches!(row.kind, RowKind::Choice { .. })),
        }
    }
}

/// A row's label padded to `width`: its [lead](super::row::LabelMarks::lead)
/// in `muted`, the characters a query
/// [matched](super::row::LabelMarks::hits) bold, the rest in `style`.
pub(super) fn label_spans(row: &Row, width: usize, style: Style) -> Vec<Span<'static>> {
    let padded = pad(&row.label, width);
    if row.marks.hits.is_empty() && row.marks.lead == 0 {
        return vec![Span::styled(padded, style)];
    }
    let muted = style.fg(theme().muted);
    let mut spans: Vec<Span<'static>> = Vec::new();
    let mut run = String::new();
    let mut run_style = style;
    for (at, ch) in padded.chars().enumerate() {
        let mut ch_style = if at < row.marks.lead { muted } else { style };
        if row.marks.hits.contains(&at) {
            ch_style = ch_style.add_modifier(Modifier::BOLD);
        }
        if ch_style != run_style && !run.is_empty() {
            spans.push(Span::styled(std::mem::take(&mut run), run_style));
        }
        run_style = ch_style;
        run.push(ch);
    }
    if !run.is_empty() {
        spans.push(Span::styled(run, run_style));
    }
    spans
}

/// A row's value column (§9.12).
pub(super) fn value_spans(row: &Row) -> Vec<Span<'static>> {
    let theme = theme();
    let text = Style::default().fg(theme.text);
    let hint = Style::default().fg(theme.hint);
    match &row.kind {
        RowKind::Choice { .. } if row.aside.is_empty() => Vec::new(),
        RowKind::Choice { .. } => vec![Span::styled(row.aside.clone(), hint)],
        // An action that is running says so in the value column (`testing…`).
        RowKind::Action { .. } if row.aside.is_empty() => Vec::new(),
        RowKind::Action { .. } => vec![Span::styled(row.aside.clone(), hint)],
        RowKind::Toggle { on: true } => vec![Span::styled("on", Style::default().fg(theme.ok))],
        RowKind::Toggle { on: false } => vec![Span::styled("off", hint)],
        RowKind::Value {
            value: Some(value), ..
        } => vec![Span::styled(value.clone(), text)],
        RowKind::Value { value: None, unset } => vec![Span::styled(unset.clone(), hint)],
        RowKind::Link { value } => vec![
            Span::styled(value.clone(), if row.quiet { hint } else { text }),
            Span::raw(" "),
            Span::styled(Glyph::Folded.as_str(), hint),
        ],
        RowKind::Locked => vec![Span::styled("locked", hint.add_modifier(Modifier::ITALIC))],
    }
}

/// `left`, then `right` flush with the right edge, when both fit in
/// `width` with a cell between them.
pub(super) fn spread(
    left: Vec<Span<'static>>,
    right: Vec<Span<'static>>,
    width: usize,
) -> Option<Line<'static>> {
    let left_width = crate::ui_text::line_width(&Line::from(left.clone()));
    let right_width = crate::ui_text::line_width(&Line::from(right.clone()));
    let gap = usize::from(!right.is_empty());
    if left_width + gap + right_width > width {
        return None;
    }
    let mut spans = left;
    spans.push(Span::raw(" ".repeat(width - left_width - right_width)));
    spans.extend(right);
    Some(Line::from(spans))
}

/// Like [`spread`], but the value on the right gives up its end so the first
/// `keep` cells of the left stay whole, then the rest of the left gives up
/// its end so the value shows. `right` ends with its padding space.
pub(super) fn spread_fit(
    left: Vec<Span<'static>>,
    mut right: Vec<Span<'static>>,
    keep: usize,
    width: usize,
) -> Line<'static> {
    let pad = right.pop();
    let room = width.saturating_sub(keep + 1 + usize::from(pad.is_some()));
    let mut right = crate::ui_text::fit_line_to_width(Line::from(right), room).spans;
    right.extend(pad);
    let right_width = crate::ui_text::line_width(&Line::from(right.clone()));
    let left_room = width.saturating_sub(right_width + usize::from(!right.is_empty()));
    let left = crate::ui_text::fit_line_to_width(Line::from(left), left_room).spans;
    spread(left, right.clone(), width)
        .unwrap_or_else(|| crate::ui_text::fit_line_to_width(Line::from(right), width))
}

fn pad(text: &str, width: usize) -> String {
    let len = display_width(text);
    match len.cmp(&width) {
        std::cmp::Ordering::Equal => text.to_string(),
        std::cmp::Ordering::Greater => crate::ui_text::truncate_to_width(text, width),
        std::cmp::Ordering::Less => {
            let mut out = text.to_string();
            out.push_str(&" ".repeat(width - len));
            out
        }
    }
}
