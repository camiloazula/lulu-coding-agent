//! Render the active-region content: the in-flight block.
//!
//! The slash-command palette is rendered separately by `tui::palette` in
//! its own dedicated layout slot below the input row.

use ratatui::{
    layout::Rect,
    text::{Line, Text},
    widgets::Paragraph,
};

use crate::app::App;
use crate::turn::render::active_block_to_lines;

pub(crate) fn render_active(
    app: &App,
    frame: &mut crate::runtime::terminal::Frame,
    active_area: Rect,
    width: usize,
) {
    // We only render the single in-flight block here. Everything else
    // has already been pushed to scrollback by `flush_pending`. This is
    // the core of the stacking feel: the viewport is just a mutable
    // "live tail" of the current block, not an aggregate of the whole
    // turn.
    let lines: Vec<Line<'static>> = match &app.active_block {
        Some(active) => active_block_to_lines(active, width),
        None => Vec::new(),
    };

    // Tail-only: when content exceeds the area, drop leading lines so
    // the bottom of the active block is what stays visible. When content
    // fits, render top-aligned; the viewport's per-frame `Clear` widget
    // means trailing rows are already blank, so no padding pass is
    // needed.
    let skip = lines.len().saturating_sub(active_area.height as usize);
    let display: Vec<Line<'static>> = lines.into_iter().skip(skip).collect();
    frame.render_widget(Paragraph::new(Text::from(display)), active_area);
}
