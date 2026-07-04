//! Block-boundary live commit to terminal scrollback.
//!
//! Two paths feed scrollback, in order:
//!
//!   1. `pending_blocks` — finalized, atomic blocks (`UserBar`, System,
//!      Stats, `ToolCall`, and the trailing remainder of any Text/Thinking
//!      block that finished without a closing block boundary).
//!
//!   2. `collect_streaming_lines` — for a streaming Text block, we wait
//!      for a *block boundary* (a blank line outside any open fenced
//!      code region) and then hand the completed prefix to the markdown
//!      renderer, which emits a `Vec<Line>` covering all the `CommonMark`
//!      / GFM constructs that ended at that boundary. The block's `text`
//!      field is then trimmed down to whatever sits after the boundary
//!      — the live partial block being typed, still rendered as wrapped
//!      plain text in the viewport's tiny active region.
//!
//!      Thinking blocks still stream line-by-line as dim italic (no
//!      markdown structure to wait for).

use std::io;

use anyhow::Result;
use ratatui::{
    backend::CrosstermBackend,
    buffer::Buffer,
    layout::Rect,
    text::{Line, Text},
    widgets::{Paragraph, Widget, Wrap},
};

use crate::app::App;
use crate::runtime::terminal::{insert_before, Terminal};
use crate::turn::{
    render::{block_to_lines, buffer_rows_to_lines, render_text_block},
    BlockKind, TurnBlock,
};

/// Inserts a blank line when the incoming block's kind differs from
/// the last kind pushed to scrollback. Shared by `flush_pending` and
/// `reflow_now` so spacing is identical for live and rebuilt output.
fn section_separator(
    combined: &mut Vec<Line<'static>>,
    last_blank: &mut bool,
    last_kind: &mut Option<BlockKind>,
    new_kind: BlockKind,
) {
    if last_kind.is_some_and(|k| k != new_kind) {
        push_with_dedup(combined, last_blank, Line::raw(" "));
    }
    *last_kind = Some(new_kind);
}

fn block_needs_trailing_blank(block: &TurnBlock) -> bool {
    matches!(block, TurnBlock::UserBar { .. })
}

fn append_rendered_block<I>(
    combined: &mut Vec<Line<'static>>,
    last_blank: &mut bool,
    last_kind: &mut Option<BlockKind>,
    kind: BlockKind,
    lines: I,
    trailing_blank: bool,
) where
    I: IntoIterator<Item = Line<'static>>,
{
    section_separator(combined, last_blank, last_kind, kind);
    for line in lines {
        push_with_dedup(combined, last_blank, line);
    }
    if trailing_blank {
        push_with_dedup(combined, last_blank, Line::raw(" "));
    }
}

pub(crate) fn flush_pending(
    terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
    app: &mut App,
) -> Result<()> {
    let width = terminal.size().map_or(80, |r| r.width as usize).max(1);

    // Build the combined line stream from finalized pending blocks first,
    // then streamed lines, dedup consecutive blanks, and emit in one
    // insert_before call per flush. Single batch is both cheaper than N
    // per-block calls and easier to reason about for the dedup.
    let mut combined: Vec<Line<'static>> = Vec::new();
    let mut last_blank = app.last_pushed_was_blank;
    let mut last_kind = app.last_pushed_kind;

    if !app.pending_blocks.is_empty() {
        let blocks: Vec<TurnBlock> = std::mem::take(&mut app.pending_blocks);
        for block in &blocks {
            let mut lines = block_to_lines(block, width);
            trim_trailing_blanks(&mut lines);
            if lines.is_empty() {
                continue;
            }
            append_rendered_block(
                &mut combined,
                &mut last_blank,
                &mut last_kind,
                block.kind(),
                lines,
                block_needs_trailing_blank(block),
            );
            // Record the source block so resize-driven reflow can re-render
            // at a different width later. Empty blocks (the `lines.is_empty()`
            // branch above already `continue`d) don't land here, so the
            // transcript stays in sync with what scrollback actually got.
            // The helper enforces the retention cap.
            app.push_transcript_cell(block.clone());
        }
    }

    if let Some(mut streamed) = collect_streaming_lines(app, width as u16) {
        let is_text = matches!(app.active_block, Some(TurnBlock::Text { .. }));
        trim_trailing_blanks(&mut streamed);
        if !streamed.is_empty() {
            if let Some(active) = &app.active_block {
                section_separator(
                    &mut combined,
                    &mut last_blank,
                    &mut last_kind,
                    active.kind(),
                );
            }
            for line in streamed {
                push_with_dedup(&mut combined, &mut last_blank, line);
            }
            // Streaming-text chunks always cut at a source-side block
            // boundary (blank line outside any open fence). The next
            // chunk of the same Text block won't get a `section_separator`
            // (same `BlockKind`) and its rendered output won't carry a
            // leading blank, so without this the source's paragraph
            // break collapses. Push one trailing blank — `push_with_dedup`
            // collapses it against whatever comes next.
            if is_text {
                push_with_dedup(&mut combined, &mut last_blank, Line::raw(" "));
            }
        }
    }

    if !combined.is_empty() {
        emit_wrapped(terminal, combined, width)?;
        app.last_pushed_was_blank = last_blank;
    }
    app.last_pushed_kind = last_kind;

    Ok(())
}

/// Max input lines wrapped + rendered into a single Buffer / `insert_before`
/// batch. `emit_wrapped` walks the whole transcript on reflow; batching bounds
/// the transient `Buffer` to roughly `w * (this * wrap_factor)` cells instead of
/// one allocation sized to the ENTIRE transcript (tens of MB on a long session,
/// GB-scale at the cell cap), and keeps every Buffer height well inside `u16`.
const EMIT_LINES_PER_BATCH: usize = 256;

/// Wrap `lines` to `width` via `Paragraph::wrap`, read each physical
/// row back as a styled `Line`, and push into terminal scrollback via
/// `insert_before`. Shared by `flush_pending` and `reflow_now` —
/// `insert_before` treats each `Line` as one physical row, so wrap MUST
/// happen before the handoff. `Wrap { trim: false }` preserves leading
/// whitespace so the 2-space gutter survives onto continuation rows.
///
/// Emits in bounded batches: ratatui word-wraps each `Line` independently onto
/// physical rows and never merges across line boundaries, so wrapping the input
/// in slices of [`EMIT_LINES_PER_BATCH`] and emitting each yields output
/// identical to wrapping the whole thing at once — while bounding memory and
/// dodging the `usize -> u16` row-count overflow of the old single-Buffer path
/// (`line_count as u16` truncated modulo `65_536` past `65_535` rows, silently
/// dropping most of a long transcript from rendered scrollback on resize).
fn emit_wrapped(
    terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
    lines: Vec<Line<'static>>,
    width: usize,
) -> Result<()> {
    if lines.is_empty() {
        return Ok(());
    }
    let w = (width as u16).max(1);
    let mut batch: Vec<Line<'static>> = Vec::new();
    for line in lines {
        batch.push(line);
        if batch.len() >= EMIT_LINES_PER_BATCH {
            emit_batch(terminal, std::mem::take(&mut batch), w)?;
        }
    }
    emit_batch(terminal, batch, w)
}

/// Wrap one bounded batch of lines and push its physical rows into scrollback.
///
/// Sizing: use `Paragraph::line_count` for the EXACT post-wrap row count from
/// ratatui itself, then allocate a buffer of that height. The count stays in
/// `usize`; only the Buffer height is narrowed to `u16`, saturating rather than
/// wrapping. With a bounded batch the count never approaches `u16::MAX` in
/// practice, so the saturating clamp is a defensive floor against a single
/// pathologically long line, not a routine truncation.
fn emit_batch(
    terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
    lines: Vec<Line<'static>>,
    w: u16,
) -> Result<()> {
    if lines.is_empty() {
        return Ok(());
    }
    let para = Paragraph::new(Text::from(lines)).wrap(Wrap { trim: false });
    let n = para.line_count(w);
    if n == 0 {
        return Ok(());
    }
    let h = u16::try_from(n).unwrap_or(u16::MAX);
    let area = Rect::new(0, 0, w, h);
    let mut buf = Buffer::empty(area);
    para.render(area, &mut buf);
    insert_before(terminal, buffer_rows_to_lines(&buf))?;
    Ok(())
}

/// Rebuild terminal scrollback from `app.transcript_cells` at the
/// terminal's current width. Called by the run loop when the reflow
/// scheduler decides the previously-emitted wrapping is stale (width
/// change, height grow that exposed previously-hidden rows, …).
///
/// Step-by-step:
///   1. Wipe terminal scrollback + visible screen + re-anchor the inline
///      viewport at row 0 (via `clear_scrollback_and_anchor_top`).
///   2. Reset the joiner's dedup/kind tracking on `App` so the rebuild
///      starts from a fresh page — first block won't get a leading
///      blank, kind transitions still get one separator.
///   3. Iterate the retained source blocks, run them through the same
///      `block_to_lines` + `section_separator` + `Paragraph::wrap`
///      pipeline that `flush_pending` uses.
///   4. Hand the wrapped rows to `insert_before` as a single batch.
///
/// Streaming-active blocks (the partial Text/Thinking tail still
/// arriving from the engine) are intentionally NOT rebuilt here — they
/// live in `app.active_block` and render into the live viewport region.
/// They become reflowable only once a block boundary peels a stable
/// prefix into `transcript_cells`.
pub(crate) fn reflow_now(
    terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
    app: &mut App,
) -> Result<u16> {
    let width = terminal.size().map_or(80, |r| r.width as usize).max(1);

    terminal.clear_scrollback_and_anchor_top()?;

    // Joiner state starts fresh — the previous-emission flags are about
    // a transcript that no longer exists on the terminal.
    app.last_pushed_was_blank = true;
    app.last_pushed_kind = None;

    if app.transcript_cells.is_empty() {
        return Ok(width as u16);
    }

    let mut combined: Vec<Line<'static>> = Vec::new();
    let mut last_blank = app.last_pushed_was_blank;
    let mut last_kind = app.last_pushed_kind;

    for cell in &mut app.transcript_cells {
        // Read the block's shape (Copy/bool) before the `&mut`-borrowing
        // `rendered` call so the memoized lines and these don't overlap.
        let kind = cell.block.kind();
        let trailing_blank = block_needs_trailing_blank(&cell.block);
        let is_text = matches!(cell.block, TurnBlock::Text { .. });
        // Reuse the cached render when the width is unchanged; only a
        // width miss (or a cell invalidated by a thinking-toggle) pays for
        // block_to_lines (pulldown-cmark / highlighting / diff).
        let lines = cell.rendered(width, |block, w| {
            let mut lines = block_to_lines(block, w);
            trim_trailing_blanks(&mut lines);
            lines
        });
        if lines.is_empty() {
            continue;
        }
        append_rendered_block(
            &mut combined,
            &mut last_blank,
            &mut last_kind,
            kind,
            lines.iter().cloned(),
            trailing_blank,
        );
        // Mirror the live `flush_pending` path: consecutive same-kind
        // Text peels need a blank between them since `section_separator`
        // only fires on kind changes. Without this the post-resize
        // rebuild flushes all paragraphs against each other.
        if is_text {
            push_with_dedup(&mut combined, &mut last_blank, Line::raw(" "));
        }
    }

    emit_wrapped(terminal, combined, width)?;
    app.last_pushed_was_blank = last_blank;
    app.last_pushed_kind = last_kind;

    Ok(width as u16)
}

/// Drop trailing blank lines from a block's rendered output. Internal
/// blanks (paragraph separators within a markdown block, etc.) survive
/// — only the tail is trimmed. This keeps each block "tight" so the
/// `section_separator` is the single source of inter-section spacing
/// regardless of what trailing whitespace any one renderer leaves behind.
fn trim_trailing_blanks(lines: &mut Vec<Line<'static>>) {
    while lines.last().is_some_and(line_is_default_blank) {
        lines.pop();
    }
}

fn line_is_default_blank(line: &Line<'_>) -> bool {
    line.spans
        .iter()
        .all(|s| s.content.chars().all(char::is_whitespace) && s.style.bg.is_none())
}

/// Append `line` to `out`, but skip it when both `*last_blank` and the new
/// line are blank — that's the rule that collapses runs of empty rows to a
/// single blank. Updates `*last_blank` to reflect what was actually pushed.
///
/// "Blank" means whitespace content AND default styling. Whitespace with a
/// background color (e.g. a user-bar padding row) is a deliberate visual
/// element and never gets collapsed; the block's vertical centering depends
/// on those padding rows surviving the dedup.
pub(crate) fn push_with_dedup(
    out: &mut Vec<Line<'static>>,
    last_blank: &mut bool,
    line: Line<'static>,
) {
    let is_blank = line_is_default_blank(&line);
    if is_blank && *last_blank {
        return;
    }
    *last_blank = is_blank;
    out.push(line);
}

/// Peel the latest completed *block* off the active Text/Thinking buffer
/// and render it. For Text this means a `CommonMark` block (paragraph, list,
/// table, fenced code, blockquote, ...) bounded by a blank line outside
/// any open fence. For Thinking we stream line-by-line as before — no
/// markdown structure to wait for.
pub(crate) fn collect_streaming_lines(app: &mut App, width: u16) -> Option<Vec<Line<'static>>> {
    match &app.active_block {
        Some(TurnBlock::Text { .. }) => collect_text_blocks(app, width),
        // Thinking no longer streams per-line into scrollback. The full
        // reasoning accumulates in `active_block.text` and only lands as a
        // single compact `◇ Thought for Xs` row when the block settles
        // (`flush_active` → `flush_pending` → `render_thinking_block`). While
        // still active, the chrome shows the live `◇ Thinking…` indicator
        // (`active_block_to_lines` in `turn/render.rs`).
        Some(TurnBlock::Thinking { .. }) => None,
        _ => None,
    }
}

fn collect_text_blocks(app: &mut App, width: u16) -> Option<Vec<Line<'static>>> {
    let text = match &app.active_block {
        Some(TurnBlock::Text { text }) => text.clone(),
        _ => return None,
    };

    let split_at = find_complete_block_end(&text)?;
    let stable = text[..split_at].to_string();
    let tail = text[split_at..].to_string();
    if stable.trim().is_empty() {
        // Just whitespace ending — still trim it from the buffer so the
        // viewport's active region doesn't grow unboundedly.
        if let Some(TurnBlock::Text { text }) = &mut app.active_block {
            *text = tail;
        }
        return None;
    }

    // Route through `render_text_block` (not `render_markdown_block`
    // directly) so the 2-space gutter is applied to the live streaming
    // peel — same path as the post-stream flush and the reflow
    // rebuild. Calling the raw markdown render here would emit lines
    // flush-left and the gutter would only appear after a resize.
    let lines = render_text_block(&stable, width as usize);
    if let Some(TurnBlock::Text { text }) = &mut app.active_block {
        *text = tail;
    }
    if lines.is_empty() {
        None
    } else {
        // Record the stable source so reflow can re-render it at the new
        // width. The terminal-side lines we just computed are for the
        // current width only.
        app.push_transcript_cell(TurnBlock::Text { text: stable });
        Some(lines)
    }
}

/// Find the byte offset of the latest *block boundary* in `text` — i.e.,
/// the position just after a blank line that's not inside an open fenced
/// code block. Returns `None` if no such boundary exists yet (so the
/// whole buffer is still "in flight" and should not be flushed).
///
/// Fence tracking follows `CommonMark`: a closing fence must be *bare* (only
/// backticks/tildes, optionally followed by whitespace). A line that opens
/// with three backticks followed by an info string (e.g. a language tag)
/// inside an already-open fence is *content*, not a close — without this
/// rule, model output that includes an inner fence with an info string
/// makes the tracker think it's still inside the outer block long after
/// the outer block actually ended.
fn find_complete_block_end(text: &str) -> Option<usize> {
    let mut last_boundary: Option<usize> = None;
    let mut in_fence = false;
    let mut line_start: usize = 0;
    let bytes = text.as_bytes();

    for i in 0..bytes.len() {
        if bytes[i] == b'\n' {
            let line = &text[line_start..i];
            let trimmed = line.trim();

            if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
                if in_fence {
                    // A close requires no info string after the fence
                    // characters. Anything else is content of the open
                    // block.
                    let rest = trimmed.trim_start_matches(['`', '~']).trim();
                    if rest.is_empty() {
                        in_fence = false;
                    }
                } else {
                    in_fence = true;
                }
            }

            if trimmed.is_empty() && !in_fence {
                last_boundary = Some(i + 1);
            }
            line_start = i + 1;
        }
    }
    last_boundary
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line_text(line: &Line<'_>) -> String {
        line.spans
            .iter()
            .map(|span| span.content.as_ref())
            .collect()
    }

    #[test]
    fn user_bar_trailing_blank_separates_consecutive_local_commands() {
        let first = TurnBlock::UserBar {
            text: "/capabilities".to_string(),
        };
        let second = TurnBlock::UserBar {
            text: "! true".to_string(),
        };
        let mut combined = Vec::new();
        let mut last_blank = true;
        let mut last_kind = None;

        append_rendered_block(
            &mut combined,
            &mut last_blank,
            &mut last_kind,
            first.kind(),
            vec![Line::raw("/capabilities")],
            block_needs_trailing_blank(&first),
        );
        append_rendered_block(
            &mut combined,
            &mut last_blank,
            &mut last_kind,
            second.kind(),
            vec![Line::raw("! true")],
            block_needs_trailing_blank(&second),
        );

        assert_eq!(combined.len(), 4);
        assert_eq!(line_text(&combined[0]), "/capabilities");
        assert!(line_is_default_blank(&combined[1]));
        assert_eq!(line_text(&combined[2]), "! true");
        assert!(line_is_default_blank(&combined[3]));
    }

    #[test]
    fn user_bar_trailing_blank_dedups_before_command_output() {
        let command = TurnBlock::UserBar {
            text: "! pwd".to_string(),
        };
        let mut combined = Vec::new();
        let mut last_blank = true;
        let mut last_kind = None;

        append_rendered_block(
            &mut combined,
            &mut last_blank,
            &mut last_kind,
            command.kind(),
            vec![Line::raw("! pwd")],
            block_needs_trailing_blank(&command),
        );
        append_rendered_block(
            &mut combined,
            &mut last_blank,
            &mut last_kind,
            BlockKind::System,
            vec![Line::raw("$ pwd")],
            false,
        );

        assert_eq!(combined.len(), 3);
        assert_eq!(line_text(&combined[0]), "! pwd");
        assert!(line_is_default_blank(&combined[1]));
        assert_eq!(line_text(&combined[2]), "$ pwd");
    }
}
