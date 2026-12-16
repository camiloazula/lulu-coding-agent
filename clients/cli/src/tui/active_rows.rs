//! Render the active-region content: the in-flight block.
//!
//! The slash-command palette is rendered separately by `tui::palette_list` in
//! its own dedicated layout slot below the input row.

use ratatui::{
    layout::Rect,
    text::{Line, Text},
    widgets::Paragraph,
};

use crate::app::App;
use crate::turn::render::{
    active_block_to_lines, block_to_lines, pending_call_lines, pending_quiet_lines, reasoning_tail,
};
use crate::turn::{ToolStatus, TurnBlock};

/// Renderable rows for the live blocks: the reads or searches held back for
/// folding (`scrollback::fold`), the steps still running that streamed text
/// pushed out of the active block, then the current block: the assistant text
/// not yet printed (§9.8), the `✻ Thinking…` row and the reasoning's last
/// rows, or a step; then the call the model is still writing. Viewport sizing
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
            *elapsed_ms = app.conversation.transcript.running_ms(call_id);
        }
        running
    };
    // Steps still running that streamed text pushed out of the active
    // block (§7: the running step comes first).
    for step in &app.conversation.transcript.running_steps {
        lines.extend(active_block_to_lines(&running(step), width));
    }
    match &app.conversation.transcript.active_block {
        Some(
            block @ TurnBlock::ToolCall {
                status: ToolStatus::Running,
                ..
            },
        ) => lines.extend(active_block_to_lines(&running(block), width)),
        Some(active) => lines.extend(active_block_to_lines(active, width)),
        None => {}
    }
    // The call the model is writing, under what it wrote before it (§9.6).
    if let Some((verb, since)) = app.turn.phase.pending_call() {
        lines.extend(pending_call_lines(
            verb,
            since.elapsed().as_millis() as u64,
            width,
        ));
    } else if let Some(since) = app.turn.phase.quiet_since() {
        // The stream is quiet: a call may be being written whole (§9.6).
        lines.extend(pending_quiet_lines(
            since.elapsed().as_millis() as u64,
            width,
        ));
    }
    lines
}

/// How many of [`active_lines`]' last rows are the reasoning's live tail
/// (§9.5): the first rows the live area gives up when it is short (§7).
pub(crate) fn tail_rows(app: &App, width: usize) -> usize {
    match &app.conversation.transcript.active_block {
        Some(TurnBlock::Thinking { text, .. })
            if app.turn.phase.pending_call().is_none()
                && app.turn.phase.quiet_since().is_none() =>
        {
            reasoning_tail(text, width).len()
        }
        _ => 0,
    }
}

/// Draw the live rows into `active_area`. Short of rows, the reasoning's tail
/// (the last `tail` of `lines`, [`tail_rows`]) gives up its oldest rows
/// first, so the `✻ Thinking…` row stays; then the oldest rows go, so the
/// bottom of the live block stays.
pub(crate) fn render_active(
    frame: &mut crate::runtime::terminal::Frame,
    active_area: Rect,
    mut lines: Vec<Line<'static>>,
    tail: usize,
) {
    let over = lines.len().saturating_sub(active_area.height as usize);
    let from = lines.len().saturating_sub(tail);
    lines.drain(from..from + over.min(tail));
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
