//! Shared panel layout and rendering primitives.

use ratatui::{
    layout::{Constraint, Direction, Layout, Rect},
    style::Style,
    text::{Line, Span},
    widgets::Paragraph,
};

use crate::runtime::terminal::Frame;

use crate::theme::theme;

/// Left inset for panel content that does not carry a selection-arrow slot:
/// tabs, summaries, read-only prose, empty states, and footer hints. Selectable
/// rows deliberately use the full panel width so `→` occupies column zero.
pub(crate) const PANEL_CONTENT_GUTTER: u16 = 2;

/// Inset non-selectable panel content while preserving the original right edge.
pub(crate) fn inset_panel_content(area: Rect) -> Rect {
    let gutter = PANEL_CONTENT_GUTTER.min(area.width);
    Rect::new(
        area.x.saturating_add(gutter),
        area.y,
        area.width.saturating_sub(gutter),
        area.height,
    )
}

/// Render `↑↓ navigate  ↵ open  esc close` style hints. The given `area`
/// is the 2-row hint slot from [`split_panel`]; row 0 is left blank as a
/// visual separator and row 1 carries the hints, aligned with row content after
/// the selection-arrow slot. On narrow terminals, secondary actions collapse
/// before the primary navigation and final close/back hints.
pub(crate) fn render_hints(frame: &mut Frame, area: Rect, hints: &[(&str, &str)]) {
    let bottom = inset_panel_content(Rect::new(
        area.x,
        area.y + area.height.saturating_sub(1),
        area.width,
        1,
    ));
    let line = hint_line(hints, bottom.width as usize);
    frame.render_widget(Paragraph::new(line), bottom);
}

/// Narrowest key column in a hint. A single glyph such as `↵` or `→` is one
/// cell to the width tables but many terminal fonts draw it wider, eating the
/// gap before its label; giving it two cells keeps every hint's spacing even.
const HINT_KEY_MIN_W: usize = 2;

/// A hint's key padded to at least [`HINT_KEY_MIN_W`] cells.
fn hint_key(key: &str) -> String {
    let w = crate::ui_text::display_width(key);
    super::pad(key, w.max(HINT_KEY_MIN_W))
}

pub(super) fn hint_line(hints: &[(&str, &str)], width: usize) -> Line<'static> {
    let group_width = |(key, label): &(&str, &str)| {
        crate::ui_text::display_width(&hint_key(key)) + 1 + crate::ui_text::display_width(label)
    };
    let total_width =
        hints.iter().map(group_width).sum::<usize>() + hints.len().saturating_sub(1) * 2;
    let visible: Vec<usize> = if total_width <= width || hints.len() <= 1 {
        (0..hints.len()).collect()
    } else {
        // The final close/back hint has highest priority. Keep primary
        // navigation too when it fits, then add middle actions opportunistically.
        let last = hints.len() - 1;
        let mut indices = vec![last];
        let mut used = group_width(&hints[last]);
        if group_width(&hints[0]) + 2 + used <= width {
            indices.insert(0, 0);
            used += 2 + group_width(&hints[0]);
        }
        for (i, hint) in hints.iter().enumerate().take(last).skip(1) {
            let candidate = 2 + group_width(hint);
            if used + candidate > width {
                continue;
            }
            indices.insert(indices.len() - 1, i);
            used += candidate;
        }
        indices
    };

    let mut spans: Vec<Span<'static>> = Vec::new();
    for (position, i) in visible.into_iter().enumerate() {
        let (key, label) = hints[i];
        if position > 0 {
            spans.push(Span::raw("  "));
        }
        spans.push(Span::styled(
            hint_key(key),
            Style::default().fg(theme().muted),
        ));
        spans.push(Span::raw(" "));
        spans.push(Span::styled(
            label.to_string(),
            Style::default().fg(theme().hint),
        ));
    }
    crate::ui_text::fit_line_to_width(Line::from(spans), width)
}

/// Layout helper: split the panel area into `[body, hints]` without adding a
/// horizontal gutter. Selection arrows occupy the first panel column and each
/// row owns only its structural indentation. The bordered header was removed —
/// panels are identified by the slash command that opened them, no need for an
/// in-frame title. Hint slot is 2 rows: a blank separator row above the actual
/// hint line.
pub(crate) fn split_panel(area: Rect) -> (Rect, Rect) {
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Min(1),    // body
            Constraint::Length(2), // blank + hint row
        ])
        .split(area);
    (chunks[0], chunks[1])
}

/// Index of the first visible row in a windowed list, chosen so that
/// `selected` stays in view (centered when there's room above and below).
/// `total` is the item count, `page` the number of visible rows. Returns 0
/// when everything fits or the inputs are degenerate.
pub(crate) fn scroll_offset(total: usize, page: usize, selected: usize) -> usize {
    if page == 0 || total <= page {
        return 0;
    }
    let half = page / 2;
    if selected < half {
        0
    } else if selected >= total - half {
        total - page
    } else {
        selected - half
    }
}
/// The selected-row marker, the same `❯` the composer prompt uses so the
/// list cursor and the input cursor read as one thing. Every list in the
/// TUI (panels, the slash palette, the file picker) draws its selection with
/// this; unselected rows get [`SELECTION_GUTTER`] so columns line up.
pub(crate) const SELECTION_MARK: &str = "❯ ";
/// Two cells of gutter matching [`SELECTION_MARK`]'s width.
pub(crate) const SELECTION_GUTTER: &str = "  ";

/// The selection-marker span for a list row: [`SELECTION_MARK`] when
/// selected, the gutter otherwise, styled in the accent color.
pub(crate) fn prefix_span(is_sel: bool) -> Span<'static> {
    Span::styled(
        if is_sel {
            SELECTION_MARK
        } else {
            SELECTION_GUTTER
        },
        Style::default().fg(theme().accent),
    )
}
/// Render pre-built panel rows with consistent, cell-aware overflow handling.
pub(crate) fn render_panel_lines(frame: &mut Frame, area: Rect, lines: Vec<Line<'static>>) {
    let lines = lines
        .into_iter()
        .map(|line| crate::ui_text::fit_line_to_width(line, area.width as usize))
        .collect::<Vec<_>>();
    frame.render_widget(Paragraph::new(lines), area);
}

/// Render a TableList-style scrollable selectable list. Returns (visible, offset).
pub(crate) fn render_table_list<F>(
    frame: &mut Frame,
    area: Rect,
    items: usize,
    selected: usize,
    mut render_row: F,
) where
    F: FnMut(usize, bool) -> Line<'static>,
{
    let page = area.height as usize;
    if items == 0 || page == 0 {
        let para = Paragraph::new(Line::from(Span::styled(
            "(nothing to show)",
            Style::default().fg(theme().hint),
        )));
        frame.render_widget(para, inset_panel_content(area));
        return;
    }
    let offset = scroll_offset(items, page, selected);
    let mut lines: Vec<Line<'static>> = Vec::new();
    for i in 0..page.min(items - offset) {
        let real = offset + i;
        let sel = real == selected;
        lines.push(crate::ui_text::fit_line_to_width(
            render_row(real, sel),
            area.width as usize,
        ));
    }
    frame.render_widget(Paragraph::new(lines), area);
}
