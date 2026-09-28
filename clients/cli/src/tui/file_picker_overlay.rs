//! Inline `@`-mention file picker overlay (renders directly under the input bar).

use ratatui::{
    layout::Rect,
    style::Style,
    text::{Line, Span},
    widgets::Paragraph,
};

use crate::app::App;
use crate::file_picker;
use crate::theme::theme;

pub(crate) fn render_file_picker(
    app: &App,
    frame: &mut crate::runtime::terminal::Frame,
    area: Rect,
) {
    let mut lines: Vec<Line<'static>> = Vec::new();
    let page = file_picker::PICKER_PAGE;
    let total = app.composer.fp_entries.len();
    // Window the visible page around the selected index.
    let offset = if total <= page {
        0
    } else if app.composer.fp_idx >= page {
        app.composer.fp_idx + 1 - page
    } else {
        0
    };
    for (i, entry) in app
        .composer
        .fp_entries
        .iter()
        .enumerate()
        .skip(offset)
        .take(page)
    {
        let sel = i == app.composer.fp_idx;
        let prefix = if sel {
            crate::panels::SELECTION_MARK
        } else {
            crate::panels::SELECTION_GUTTER
        };
        let display = if entry.is_dir {
            format!("{}/", entry.rel_path)
        } else {
            entry.rel_path.clone()
        };
        let name_color = if sel {
            theme().accent
        } else if entry.is_dir {
            theme().info
        } else {
            theme().text
        };
        lines.push(crate::ui_text::fit_line_to_width(
            Line::from(vec![
                Span::styled(prefix.to_string(), Style::default().fg(theme().accent)),
                Span::styled(display, Style::default().fg(name_color)),
            ]),
            area.width as usize,
        ));
    }
    if total > 0 {
        let hint = Line::from(vec![
            Span::raw("  "),
            Span::styled(
                format!("{}/{}", app.composer.fp_idx + 1, total),
                Style::default().fg(theme().muted),
            ),
            Span::raw("  "),
            Span::styled("↑↓", Style::default().fg(theme().muted)),
            Span::styled(" navigate", Style::default().fg(theme().hint)),
            Span::raw("  "),
            Span::styled("tab", Style::default().fg(theme().muted)),
            Span::styled(" insert", Style::default().fg(theme().hint)),
            Span::raw("  "),
            Span::styled("↵", Style::default().fg(theme().muted)),
            Span::styled(" insert + space", Style::default().fg(theme().hint)),
        ]);
        lines.push(crate::ui_text::fit_line_to_width(hint, area.width as usize));
    }
    frame.render_widget(Paragraph::new(lines), area);
}
