//! The detail view (design spec §9.15), drawn on the alternate screen:
//!
//! ```text
//!   ✓ Edit    sdk/providers/src/http.rs          +2 −1 · 22ms  step 3 of 7
//!   ──────────────────────────────────────────────────────────────────────
//!        35     use std::time::Duration;
//!        …
//!   ──────────────────────────────────────────────────────────────────────
//!   ↑↓ scroll  ·  ←→ previous or next step  ·  / search  ·  y copy  ·  esc …
//! ● default  ·  nemotron-3.5-lightning  ·  effort low            ▰▰▰  28%
//! ```
//!
//! The title row is the step's row with its place among the steps on the
//! right; the content scrolls between the rules. With the search open, the
//! lower rule is its field: `/ query`, and `2 of 5` on the right.

use ratatui::{
    layout::Rect,
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{Clear, Paragraph},
};

use crate::app::detail::COUNTER_GAP;
use crate::app::App;
use crate::glyph::Glyph;
use crate::runtime::terminal::Frame;
use crate::theme::theme;
use crate::turn::detail::highlight;
use crate::turn::render::{LEFT_GUTTER, RIGHT_MARGIN};
use crate::ui_text::{display_width, line_width};

pub(crate) fn render(app: &mut App, frame: &mut Frame) {
    let area = frame.area();
    frame.render_widget(Clear, area);
    app.fit_detail(area.width, area.height);
    let Some((content, _)) = app.detail_content() else {
        return;
    };
    let Some(view) = app.detail.as_ref() else {
        return;
    };
    let width = usize::from(area.width);
    let bottom = area.bottom().saturating_sub(1);
    let row_at = |y: u16| Rect::new(area.x, y.min(bottom), area.width, 1);
    let inner = |y: u16| {
        Rect::new(
            area.x + LEFT_GUTTER,
            y.min(bottom),
            area.width.saturating_sub(LEFT_GUTTER + RIGHT_MARGIN),
            1,
        )
    };

    // ── the step's row, and where it is among the steps ──
    frame.render_widget(
        Paragraph::new(title_row(&content.row, &content.counter, width)),
        row_at(area.y),
    );
    frame.render_widget(Paragraph::new(rule(width)), inner(area.y + 1));

    // ── the content, from its scroll ──
    let rows = view.body_rows();
    let found = view.occurrences(&content.body);
    let current = view.search.as_ref().map(|search| search.current);
    let visible: Vec<Line<'static>> = content
        .body
        .iter()
        .enumerate()
        .skip(view.scroll)
        .take(rows)
        .map(|(at, line)| {
            let ranges: Vec<(usize, usize, bool)> = found
                .iter()
                .enumerate()
                .filter(|(_, (row, _))| *row == at)
                .map(|(nth, (_, from))| {
                    let len = view
                        .search
                        .as_ref()
                        .map_or(0, |search| search.query.chars().count());
                    (*from, len, current == Some(nth))
                })
                .collect();
            highlight(line.clone(), &ranges)
        })
        .collect();
    if rows > 0 {
        let body = Rect::new(
            area.x,
            area.y + 2,
            area.width,
            u16::try_from(rows).unwrap_or(u16::MAX),
        );
        frame.render_widget(Paragraph::new(visible), body);
    }

    // ── the lower rule: the search field, or what the last key did ──
    let lower = area.bottom().saturating_sub(3);
    let field = inner(lower);
    if let Some(search) = &view.search {
        let (line, caret) = search_row(&search.query, search.current, found.len(), width);
        frame.render_widget(Paragraph::new(line), field);
        frame.set_cursor_position((field.x + caret, field.y));
    } else if let Some((text, failed)) = &view.notice {
        let line = if *failed {
            Line::from(vec![
                Glyph::Failed.span(),
                Span::styled(text.clone(), Style::default().fg(theme().err)),
            ])
        } else {
            Line::from(vec![
                Glyph::Notice.span(),
                Span::styled(text.clone(), Style::default().fg(theme().muted)),
            ])
        };
        frame.render_widget(Paragraph::new(line), field);
    } else {
        frame.render_widget(Paragraph::new(rule(width)), field);
    }

    // ── the keys, and the status line ──
    let hints = crate::events::keys::keymap(app).hint_line(usize::from(field.width));
    frame.render_widget(
        Paragraph::new(hints),
        inner(area.bottom().saturating_sub(2)),
    );
    crate::tui::status::render_status_bar(app, frame, row_at(bottom));
}

/// The step's row (drawn as wide as the counter leaves it) with `step 3 of
/// 7` in `hint` ending two cells before the edge.
fn title_row(row: &Line<'static>, counter: &str, width: usize) -> Line<'static> {
    let edge = width.saturating_sub(usize::from(RIGHT_MARGIN));
    let room = edge.saturating_sub(display_width(counter) + COUNTER_GAP);
    let row = crate::ui_text::fit_line_to_width(trimmed(row.clone()), room);
    let pad = edge.saturating_sub(line_width(&row) + display_width(counter));
    let mut spans = row.spans;
    spans.push(Span::raw(" ".repeat(pad.max(1))));
    spans.push(Span::styled(
        counter.to_string(),
        Style::default().fg(theme().hint),
    ));
    Line::from(spans)
}

/// `line` without its trailing blanks.
fn trimmed(mut line: Line<'static>) -> Line<'static> {
    while line
        .spans
        .last()
        .is_some_and(|span| span.content.trim().is_empty())
    {
        line.spans.pop();
    }
    line
}

/// A rule across the content column, in `hint`.
fn rule(width: usize) -> Line<'static> {
    let cells = width.saturating_sub(usize::from(LEFT_GUTTER + RIGHT_MARGIN));
    Line::from(Span::styled(
        "─".repeat(cells),
        Style::default().fg(theme().hint),
    ))
}

/// The search field: `/ query` in `text`, and on the right the occurrence
/// the view is on (`2 of 5`) or `no matches`, in `hint`; and the caret's
/// column.
fn search_row(query: &str, current: usize, found: usize, width: usize) -> (Line<'static>, u16) {
    let cells = width.saturating_sub(usize::from(LEFT_GUTTER + RIGHT_MARGIN));
    let place = match (query.is_empty(), found) {
        (true, _) => String::new(),
        (false, 0) => "no matches".to_string(),
        (false, found) => format!("{} of {found}", current + 1),
    };
    let lead = Span::styled(
        "/ ",
        Style::default()
            .fg(theme().text)
            .add_modifier(Modifier::BOLD),
    );
    let room = cells.saturating_sub(display_width(&place) + 2 + 2);
    let shown = crate::ui_text::truncate_start_to_width(query, room);
    let caret = 2 + display_width(&shown);
    let pad = cells.saturating_sub(caret + display_width(&place));
    let line = Line::from(vec![
        lead,
        Span::styled(shown, Style::default().fg(theme().text)),
        Span::raw(" ".repeat(pad)),
        Span::styled(place, Style::default().fg(theme().hint)),
    ]);
    (line, u16::try_from(caret).unwrap_or(u16::MAX))
}
