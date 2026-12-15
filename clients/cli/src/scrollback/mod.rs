//! Block-boundary live commit to terminal scrollback.
//!
//! Cells taken but not printed yet come first: a loaded session's turns,
//! read back and taken at once, printed folded ([`resume`]). Then two paths
//! feed scrollback, in order:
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
//!      — the block still being written, which the live area draws with
//!      the same markdown render until it closes (§9.8), so every row
//!      reaches scrollback exactly once.
//!
//!      Thinking blocks never stream: they land as one `✻ Thought for Xs`
//!      row when they settle.

use std::io::{self, Write};

use anyhow::Result;
use ratatui::{
    backend::Backend,
    buffer::Buffer,
    layout::Rect,
    text::{Line, Text},
    widgets::{Paragraph, Widget, Wrap},
};

pub(crate) mod fold;
pub(crate) mod resume;

use crate::app::App;
use crate::runtime::terminal::{insert_before, InlineTerminal};
use crate::turn::{
    render::{block_to_lines, buffer_rows_to_lines, render_text_block},
    BlockExt, BlockKind, TurnBlock,
};

/// Inserts a blank line when the incoming block's kind differs from
/// the last kind pushed to scrollback, and before every problem state and
/// diff (each is a block of its own, §7). Shared by `pending_lines` and
/// `reflow_now` so spacing is identical for live and rebuilt output.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn section_separator(
    combined: &mut Vec<Line<'static>>,
    last_blank: &mut bool,
    last_kind: &mut Option<BlockKind>,
    new_kind: BlockKind,
) {
    let own_block = matches!(new_kind, BlockKind::Problem | BlockKind::Diff);
    if last_kind.is_some_and(|k| k != new_kind || own_block) {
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

/// Print a flush's rows (from [`pending_lines`] at `width`) into scrollback
/// above the viewport. The run loop sizes the viewport between the two
/// (`events::flush_and_draw`).
pub(crate) fn print_lines<B>(
    terminal: &mut InlineTerminal<B>,
    lines: Vec<Line<'static>>,
    width: usize,
) -> Result<()>
where
    B: Backend<Error = io::Error> + Write,
{
    emit_wrapped(terminal, lines, width)
}

/// The logical rows one flush pushes into scrollback at `width` (the
/// flush): finalized pending blocks first, then the settled prefix of a
/// streaming Text block, joined with the same separator/dedup rules the
/// terminal path uses, and the joiner state on `app` updated. The returned
/// lines still need [`wrap_rows`] before they stand for physical rows.
/// Separate from the emit ([`print_lines`]) so the viewport can be sized in
/// between, and so a test can drive the real flush without a terminal (the
/// screenshot harness composes its own screen from these).
pub(crate) fn pending_lines(app: &mut App, width: usize) -> Vec<Line<'static>> {
    // Build the combined line stream from finalized pending blocks first,
    // then streamed lines, dedup consecutive blanks, and emit in one
    // insert_before call per flush. Single batch is both cheaper than N
    // per-block calls and easier to reason about for the dedup.
    let mut combined: Vec<Line<'static>> = Vec::new();
    let mut last_blank = app.conversation.last_pushed_was_blank;
    let mut last_kind = app.conversation.last_pushed_kind;

    // Cells taken but not printed yet (a loaded session's turns, and the
    // notices before them) print first, as a reflow would print them.
    if let Some(from) = app.conversation.folds.take_unprinted() {
        let conversation = &mut app.conversation;
        for cell in conversation
            .transcript
            .transcript_cells
            .iter()
            .filter(|cell| cell.id >= from)
        {
            append_cell(
                &mut conversation.render_cache,
                &conversation.folds,
                cell,
                width,
                &mut combined,
                &mut last_blank,
                &mut last_kind,
            );
        }
    }

    let pending = app.conversation.transcript.take_pending();
    let blocks = app.conversation.transcript.fold_settle(pending);
    if !blocks.is_empty() {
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
        let is_text = matches!(
            app.conversation.transcript.active_block,
            Some(TurnBlock::Text { .. })
        );
        trim_trailing_blanks(&mut streamed);
        if !streamed.is_empty() {
            if let Some(active) = &app.conversation.transcript.active_block {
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
        app.conversation.last_pushed_was_blank = last_blank;
    }
    app.conversation.last_pushed_kind = last_kind;

    combined
}

/// Max input lines wrapped + rendered into a single Buffer / `insert_before`
/// batch. `emit_wrapped` walks the whole transcript on reflow; batching bounds
/// the transient `Buffer` to roughly `w * (this * wrap_factor)` cells instead of
/// one allocation sized to the ENTIRE transcript (tens of MB on a long session,
/// GB-scale at the cell cap), and keeps every Buffer height well inside `u16`.
const EMIT_LINES_PER_BATCH: usize = 256;

/// Wrap `lines` to `width` via `Paragraph::wrap`, read each physical
/// row back as a styled `Line`, and push into terminal scrollback via
/// `insert_before`. Shared by `pending_lines` and `reflow_now` —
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
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn emit_wrapped<B>(
    terminal: &mut InlineTerminal<B>,
    lines: Vec<Line<'static>>,
    width: usize,
) -> Result<()>
where
    B: Backend<Error = io::Error> + Write,
{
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
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn emit_batch<B>(terminal: &mut InlineTerminal<B>, lines: Vec<Line<'static>>, w: u16) -> Result<()>
where
    B: Backend<Error = io::Error> + Write,
{
    let rows = wrap_rows(lines, w);
    if rows.is_empty() {
        return Ok(());
    }
    insert_before(terminal, rows)?;
    Ok(())
}

/// Word-wrap logical `lines` to `w` columns and read back one styled `Line`
/// per physical row — the exact rows `insert_before` pushes into scrollback.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(crate) fn wrap_rows(lines: Vec<Line<'static>>, w: u16) -> Vec<Line<'static>> {
    if lines.is_empty() {
        return Vec::new();
    }
    let para = Paragraph::new(Text::from(lines)).wrap(Wrap { trim: false });
    let n = para.line_count(w);
    if n == 0 {
        return Vec::new();
    }
    let h = u16::try_from(n).unwrap_or(u16::MAX);
    let area = Rect::new(0, 0, w, h);
    let mut buf = Buffer::empty(area);
    para.render(area, &mut buf);
    buffer_rows_to_lines(&buf)
}

/// Rebuild terminal scrollback from `app.conversation.transcript.transcript_cells` at the
/// terminal's current width. Called by the run loop when the reflow
/// scheduler decides the previously-emitted wrapping is stale (width
/// change, height grow that exposed previously-hidden rows, …).
///
/// Step-by-step:
///   1. Wipe terminal scrollback + visible screen + re-anchor the inline
///      viewport at row 0 (via `clear_scrollback_and_anchor_top`).
///   2. Reinsert the welcome block at the top of the rebuilt scrollback.
///   3. Reset the joiner's dedup/kind tracking on `App` so the rebuild
///      starts from a fresh page — first block won't get a leading
///      blank, kind transitions still get one separator.
///   4. Iterate the retained source blocks, run them through the same
///      `block_to_lines` + `section_separator` + `Paragraph::wrap`
///      pipeline that `pending_lines` uses.
///   5. Hand the wrapped rows to `insert_before` as a single batch.
///
/// Streaming-active blocks (the partial Text/Thinking tail still
/// arriving from the agent) are intentionally NOT rebuilt here — they
/// live in `app.conversation.transcript.active_block` and render into the live viewport region.
/// They become reflowable only once a block boundary peels a stable
/// prefix into `transcript_cells`.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(crate) fn reflow_now<B>(terminal: &mut InlineTerminal<B>, app: &mut App) -> Result<u16>
where
    B: Backend<Error = io::Error> + Write,
{
    let width = terminal.size().map_or(80, |r| r.width as usize).max(1);

    terminal.clear_scrollback_and_anchor_top()?;
    insert_before(terminal, app.welcome.lines(width))?;

    // Joiner state starts fresh — the previous-emission flags are about
    // a transcript that no longer exists on the terminal.
    app.conversation.last_pushed_was_blank = true;
    app.conversation.last_pushed_kind = None;

    if app.conversation.transcript.transcript_cells.is_empty() {
        return Ok(width as u16);
    }

    let mut combined: Vec<Line<'static>> = Vec::new();
    let mut last_blank = app.conversation.last_pushed_was_blank;
    let mut last_kind = app.conversation.last_pushed_kind;

    let conversation = &mut app.conversation;
    conversation
        .render_cache
        .retain(&conversation.transcript.transcript_cells);
    // A reflow prints everything: nothing taken waits to be printed after.
    conversation.folds.take_unprinted();
    for cell in &conversation.transcript.transcript_cells {
        append_cell(
            &mut conversation.render_cache,
            &conversation.folds,
            cell,
            width,
            &mut combined,
            &mut last_blank,
            &mut last_kind,
        );
    }

    emit_wrapped(terminal, combined, width)?;
    app.conversation.last_pushed_was_blank = last_blank;
    app.conversation.last_pushed_kind = last_kind;

    Ok(width as u16)
}

/// Append taken `cell`'s rows at `width` as the scrollback shows it: the rows
/// a loaded session prints before it ([`resume::Folds`]), then its own,
/// unless it is one that session does not print.
#[expect(clippy::too_many_arguments, reason = "over the 6-parameter limit")]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn append_cell(
    cache: &mut crate::turn::RenderCache,
    folds: &resume::Folds,
    cell: &agent::turn::TakenBlock,
    width: usize,
    combined: &mut Vec<Line<'static>>,
    last_blank: &mut bool,
    last_kind: &mut Option<BlockKind>,
) {
    for row in folds.before(cell.id) {
        let mut lines = row.lines(width);
        trim_trailing_blanks(&mut lines);
        append_rendered_block(combined, last_blank, last_kind, row.kind(), lines, false);
    }
    if folds.hides(cell.id) {
        return;
    }
    // Read the block's shape (Copy/bool) before the `&mut`-borrowing
    // `rendered` call so the memoized lines and these don't overlap.
    let kind = cell.block.kind();
    let trailing_blank = block_needs_trailing_blank(&cell.block);
    let is_text = matches!(cell.block, TurnBlock::Text { .. });
    // Reuse the cached render when the width is unchanged; only a width miss
    // pays for block_to_lines (pulldown-cmark / highlighting / diff).
    let lines = cache.rendered(cell, width, |block, w| {
        let mut lines = block_to_lines(block, w);
        trim_trailing_blanks(&mut lines);
        lines
    });
    if lines.is_empty() {
        return;
    }
    append_rendered_block(
        combined,
        last_blank,
        last_kind,
        kind,
        lines.iter().cloned(),
        trailing_blank,
    );
    // Mirror the live `pending_lines` path: consecutive same-kind Text peels
    // need a blank between them since `section_separator` only fires on kind
    // changes. Without this the post-resize rebuild flushes all paragraphs
    // against each other.
    if is_text {
        push_with_dedup(combined, last_blank, Line::raw(" "));
    }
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

#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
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
/// any open fence. Thinking prints nothing while it streams: it lands as one
/// `✻ Thought for 3s` row when its block settles.
pub(crate) fn collect_streaming_lines(app: &mut App, width: u16) -> Option<Vec<Line<'static>>> {
    match &app.conversation.transcript.active_block {
        Some(TurnBlock::Text { .. }) => collect_text_blocks(app, width),
        // Thinking no longer streams per-line into scrollback. The full
        // reasoning accumulates in `active_block.text` and only lands as a
        // single compact `✻ Thought for Xs` row when the block settles
        // (`flush_active` → `pending_lines` → `render_thinking_block`). While
        // still active, the chrome shows the live `✻ Thinking…` indicator
        // (`active_block_to_lines` in `turn/render.rs`).
        Some(TurnBlock::Thinking { .. }) => None,
        _ => None,
    }
}

fn collect_text_blocks(app: &mut App, width: u16) -> Option<Vec<Line<'static>>> {
    let split_at = match &app.conversation.transcript.active_block {
        Some(TurnBlock::Text { text }) => find_complete_block_end(text)?,
        _ => return None,
    };
    // The settled front leaves the active block; the block still being
    // written stays.
    let stable = app.conversation.transcript.take_text_front(split_at)?;
    if stable.trim().is_empty() {
        // Just whitespace ending: trimmed from the buffer so the viewport's
        // active region doesn't grow unboundedly.
        return None;
    }

    // Route through `render_text_block` (not `render_markdown_block`
    // directly) so the 2-space gutter is applied to the live streaming
    // peel: same path as the post-stream flush and the reflow rebuild.
    // Calling the raw markdown render here would emit lines flush-left and
    // the gutter would only appear after a resize.
    let lines = render_text_block(&stable, width as usize);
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
mod tests;
