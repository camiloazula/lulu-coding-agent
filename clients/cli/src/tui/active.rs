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
/// folding (`scrollback::fold`), the steps still running that streamed text
/// pushed out of the active block, then the current block: the assistant text
/// not yet printed (§9.8), the `◇ Thinking…` row, or a step. Viewport sizing
/// and drawing share this, so the live area is exactly as tall as what it
/// draws. A running step shows how long it has run (`running 4s`).
pub(crate) fn active_lines(app: &App, width: usize) -> Vec<Line<'static>> {
    let mut lines: Vec<Line<'static>> = crate::scrollback::fold::held(app)
        .iter()
        .flat_map(|block| block_to_lines(block, width))
        .collect();
    let running = |block: &TurnBlock| {
        let mut running = block.clone();
        if let TurnBlock::ToolCall {
            call_id,
            elapsed_ms,
            ..
        } = &mut running
        {
            let started = app.turn.started_tools.get(call_id.as_str());
            *elapsed_ms = started.map(|tool| tool.at.elapsed().as_millis() as u64);
        }
        running
    };
    // Steps still running that streamed text pushed out of the active
    // block (§7: the running step comes first).
    for step in &app.conversation.running_steps {
        lines.extend(active_block_to_lines(&running(step), width));
    }
    match &app.conversation.active_block {
        Some(
            block @ TurnBlock::ToolCall {
                status: ToolStatus::Running,
                ..
            },
        ) => lines.extend(active_block_to_lines(&running(block), width)),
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
    // has already been pushed to scrollback by `pending_lines`. This is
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
