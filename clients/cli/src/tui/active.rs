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
use crate::turn::render::{active_block_to_lines, block_to_lines};
use crate::turn::{ToolStatus, TurnBlock};

/// Renderable rows for the live blocks: the reads or searches held back for
/// folding (`scrollback::fold`), then the current block. Keeping this as the
/// shared source for both viewport sizing and drawing prevents an in-flight
/// `Text` tail (which intentionally renders only after it reaches
/// scrollback) from reserving invisible rows in the chrome. A running step
/// shows how long it has run (`running 4s`).
pub(crate) fn active_lines(app: &App, width: usize) -> Vec<Line<'static>> {
    let mut lines: Vec<Line<'static>> = crate::scrollback::fold::held(app)
        .iter()
        .flat_map(|block| block_to_lines(block, width))
        .collect();
    match &app.conversation.active_block {
        Some(
            block @ TurnBlock::ToolCall {
                status: ToolStatus::Running,
                ..
            },
        ) => {
            let mut running = block.clone();
            if let TurnBlock::ToolCall { elapsed_ms, .. } = &mut running {
                *elapsed_ms = app
                    .turn
                    .tool_started_at
                    .map(|start| start.elapsed().as_millis() as u64);
            }
            lines.extend(active_block_to_lines(&running, width));
        }
        Some(active) => lines.extend(active_block_to_lines(active, width)),
        None => {}
    }
    lines
}

pub(crate) fn render_active(
    frame: &mut crate::runtime::terminal::Frame,
    active_area: Rect,
    lines: Vec<Line<'static>>,
) {
    // We only render the single in-flight block here. Everything else
    // has already been pushed to scrollback by `flush_pending`. This is
    // the core of the stacking feel: the viewport is just a mutable
    // "live tail" of the current block, not an aggregate of the whole
    // turn.
    // Tail-only: when content exceeds the area, drop leading lines so
    // the bottom of the active block is what stays visible. When content
    // fits, render top-aligned; the viewport's per-frame `Clear` widget
    // means trailing rows are already blank, so no padding pass is
    // needed.
    let skip = lines.len().saturating_sub(active_area.height as usize);
    let display: Vec<Line<'static>> = lines.into_iter().skip(skip).collect();
    frame.render_widget(Paragraph::new(Text::from(display)), active_area);
}
