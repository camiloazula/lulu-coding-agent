//! Inline `@`-mention file picker overlay (renders directly under the input bar).

use ratatui::{
    layout::Rect,
    style::{Color, Style},
    text::{Line, Span},
    widgets::Paragraph,
};

use crate::app::App;
use crate::file_picker;
use crate::theme::{DIM_COLOR, PRIMARY, SECONDARY};

pub(crate) fn render_file_picker(
    app: &App,
    frame: &mut crate::runtime::terminal::Frame,
    area: Rect,
) {
    let mut lines: Vec<Line<'static>> = Vec::new();
    let page = file_picker::PICKER_PAGE;
    let total = app.fp_entries.len();
    // Window the visible page around the selected index.
    let offset = if total <= page {
        0
    } else if app.fp_idx >= page {
        app.fp_idx + 1 - page
    } else {
        0
    };
    for (i, entry) in app.fp_entries.iter().enumerate().skip(offset).take(page) {
        let sel = i == app.fp_idx;
        let prefix = if sel { "  → " } else { "    " };
        let display = if entry.is_dir {
            format!("{}/", entry.rel_path)
        } else {
            entry.rel_path.clone()
        };
        let name_color = if sel {
            PRIMARY
        } else if entry.is_dir {
            SECONDARY
        } else {
            Color::Reset
        };
        lines.push(Line::from(vec![
            Span::styled(prefix.to_string(), Style::default().fg(PRIMARY)),
            Span::styled(display, Style::default().fg(name_color)),
        ]));
    }
    if total > 0 {
        lines.push(Line::from(Span::styled(
            format!(
                "  ({}/{} — tab inserts, ↵ inserts + space, ↑↓ navigate)",
                app.fp_idx + 1,
                total
            ),
            Style::default().fg(DIM_COLOR),
        )));
    }
    frame.render_widget(Paragraph::new(lines), area);
}
