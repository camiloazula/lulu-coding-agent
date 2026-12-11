//! Per-block rendering for finalized scrollback rows and the in-flight active
//! block in the live viewport.
//!
//! Each block flushes to scrollback independently, so each renderer outputs
//! only the lines for its own kind. The "active block" renderer further down
//! is similar but renders an in-flight, possibly partial block for the live
//! viewport (it shows e.g. a spinner-prefixed Thinking label rather than the
//! finalized one).

use crate::format;
use crate::glyph::Glyph;
use crate::markdown::render_markdown_block;
use crate::sanitize::sanitize_lines;
use crate::theme::theme;
use crate::tui::typed;
use ratatui::{
    buffer::{Buffer, CellWidth},
    layout::Rect,
    style::{Color, Style},
    text::{Line, Span, Text},
    widgets::{Paragraph, Widget, Wrap},
};

mod problem;
mod tool;

use crate::turn::{ToolStatus, TurnBlock};
use problem::{
    render_agent_gone, render_cancelled, render_error, render_failed, render_incomplete,
};
pub(crate) use tool::diff_counts;
use tool::{render_folded_steps, render_tool_call_block};

/// Your message shows at most this many rows; a longer one shows one row
/// fewer, then `… N more lines` (§9.4).
const MESSAGE_MAX_ROWS: usize = 6;

/// Inner-content margins for "turn content" blocks (thinking, tools,
/// stats, assistant text, your message).
///
///   ┌──screen width─────────────────────────────────┐
///   │←LEFT→ block content                  ←RIGHT→  │
///
/// Renderers that produce wrappable content (markdown, multi-line tool
/// results, thinking bodies) render at `width - LEFT - RIGHT` so wrap
/// continuations stay within the inner column band. The `LEFT` band
/// is filled by an explicit `Span::raw("  ")` prefix on every emitted
/// line; the `RIGHT` band stays as blank cells — the terminal renders
/// nothing past the last styled cell, so we don't need to write
/// trailing whitespace to produce the visual gap.
pub(crate) const LEFT_GUTTER: u16 = format::GUTTER.len() as u16;
pub(crate) const RIGHT_MARGIN: u16 = format::GUTTER.len() as u16;
const HORIZ_MARGIN: u16 = LEFT_GUTTER + RIGHT_MARGIN;

/// Truncate `s` to a terminal-cell budget and mark overflow with `…`.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(crate) fn truncate_with_ellipsis(s: &str, max_width: usize) -> String {
    crate::ui_text::truncate_to_width(s, max_width)
}

// ── build ratatui lines per finalized block ──────────────────────────────────

/// Every block's text came from the model, a tool result or a workspace
/// file, so this boundary is where terminal controls, bidi overrides and
/// zero-width characters are stripped before a line can reach the
/// scrollback printer or the clipboard.
pub(crate) fn block_to_lines(block: &TurnBlock, width: usize) -> Vec<Line<'static>> {
    sanitize_lines(match block {
        TurnBlock::UserBar { text, verb_len } => render_user_bar(text, *verb_len, width),
        TurnBlock::Thinking { text, elapsed_ms } => render_thinking_block(text, *elapsed_ms),
        TurnBlock::Text { text } => render_text_block(text, width),
        TurnBlock::RejectedDraft {
            capability, reason, ..
        } => vec![rejected_draft_row(capability, reason, false, width)],
        TurnBlock::ToolCall {
            name,
            label,
            status,
            result,
            elapsed_ms,
            ..
        } => render_tool_call_block(name, label, *status, result.as_deref(), *elapsed_ms, width),
        TurnBlock::Steps { steps } => render_folded_steps(steps, width),
        TurnBlock::Stats {
            in_tok,
            out_tok,
            elapsed_ms,
            work,
        } => render_stats_block(*in_tok, *out_tok, *elapsed_ms, *work),
        TurnBlock::Cancelled { elapsed_ms } => render_cancelled(*elapsed_ms),
        TurnBlock::Incomplete { ending } => render_incomplete(ending, width),
        TurnBlock::Failed { failure, message } => render_failed(*failure, message, width),
        TurnBlock::AgentGone => render_agent_gone(width),
        TurnBlock::System { text } => render_system_block(text),
        TurnBlock::Error { text } => render_error(text, width),
    })
}

/// Your message (§9.4): every row behind `▌ ` in accent, in the content
/// column, wrapped and never cut to one row. A message longer than six rows
/// shows five, then `▌ … N more lines`.
/// Your message (§9.4): each wrapped row behind `▌`, in the colours the input
/// drew it in (`tui::typed`: the command, a `!cmd`, each `@path` and chip),
/// the first five rows then `… N more lines` past six.
fn render_user_bar(text: &str, verb_len: Option<usize>, width: usize) -> Vec<Line<'static>> {
    let marker = crate::ui_text::display_width(&Glyph::YourMessage.marker());
    let body = width.saturating_sub(HORIZ_MARGIN as usize + marker).max(1);
    let base = Style::default().fg(theme().text);
    let text = text.trim_end();
    let styles = typed::styles(&typed::Typed {
        text,
        base,
        verb_len,
        held: typed::EVERY_CHIP,
    });
    // Each row with the styles of its chars: a wrapped row is a slice of its
    // line, found from where the row before it ended.
    let mut rows: Vec<Vec<Span<'static>>> = Vec::new();
    let mut line_chars = 0;
    for raw in text.split('\n') {
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        if line.trim().is_empty() {
            rows.push(Vec::new());
        } else {
            let mut from = 0;
            for row in textwrap::wrap(line, body) {
                let row: &str = &row;
                let at = line[from..].find(row).map_or(from, |at| from + at);
                let start = line_chars + line[..at].chars().count();
                let chars: Vec<char> = row.chars().collect();
                rows.push(typed::spans(&chars, &styles[start..start + chars.len()]));
                from = at + row.len();
            }
        }
        // The `\r` a line was stripped of still counts: the styles cover it.
        line_chars += raw.chars().count() + 1;
    }
    let mut more = None;
    if rows.len() > MESSAGE_MAX_ROWS {
        more = Some(rows.len() - (MESSAGE_MAX_ROWS - 1));
        rows.truncate(MESSAGE_MAX_ROWS - 1);
    }
    let row = |spans: Vec<Span<'static>>| {
        let mut all = vec![Span::raw("  "), Glyph::YourMessage.span()];
        all.extend(spans);
        Line::from(all)
    };
    // Pure content — the joiner pass in `pending_lines` inserts the
    // blank line that separates this from the surrounding cells.
    let mut out: Vec<Line<'static>> = rows.into_iter().map(row).collect();
    if let Some(more) = more {
        out.push(row(vec![Span::styled(
            format!("… {more} more lines"),
            Style::default().fg(theme().hint),
        )]));
    }
    out
}

/// A settled thinking block (§9.5): one row, `✻ Thought for 3s  ▸`. The
/// reasoning itself opens in the detail view (`ctrl+o`).
fn render_thinking_block(text: &str, elapsed_ms: Option<u64>) -> Vec<Line<'static>> {
    if text.trim().is_empty() {
        return Vec::new();
    }
    vec![thinking_row(elapsed_ms, false)]
}

/// The row of a settled thinking block, all in `hint`: the reasoning glyph,
/// `Thought for 3.2s` (just `Thought` when no time was stamped), and the
/// fold arrow: `▾` when the detail view shows the reasoning under it.
pub(crate) fn thinking_row(elapsed_ms: Option<u64>, expanded: bool) -> Line<'static> {
    let label = elapsed_ms.map_or_else(
        || "Thought".to_string(),
        |ms| format!("Thought for {}", format::duration(ms)),
    );
    // 2-space left gutter aligns with the tool-call rows and the stats
    // line so all "agent activity" blocks share the same indent level.
    Line::from(vec![
        Span::raw("  "),
        Glyph::Reasoning.span(),
        Span::styled(label, Style::default().fg(theme().hint)),
        Span::raw("  "),
        Span::styled(
            Glyph::fold(expanded).as_str(),
            Style::default().fg(theme().hint),
        ),
    ])
}

/// An answer a capability sent back (§9.10): one row in `hint` naming the
/// capability and the first line of its reason:
///   `↻ Draft rejected by grounding: <reason>  ▸`
/// The detail view (`ctrl+o`) shows the draft, under the row with `▾`.
pub(crate) fn rejected_draft_row(
    capability: &str,
    reason: &str,
    expanded: bool,
    width: usize,
) -> Line<'static> {
    let arrow = Glyph::fold(expanded).as_str();
    // Gutter, glyph, and the arrow with its gap come off the label's budget.
    let budget = width.saturating_sub(HORIZ_MARGIN as usize + 2 + 3);
    let label = truncate_with_ellipsis(
        &format!(
            "Draft rejected by {capability}: {}",
            agent::first_line(reason)
        ),
        budget,
    );
    Line::from(vec![
        Span::raw("  "),
        Glyph::Retried.span(),
        Span::styled(label, Style::default().fg(theme().hint)),
        Span::raw("  "),
        Span::styled(arrow, Style::default().fg(theme().hint)),
    ])
}

pub(crate) fn render_text_block(text: &str, width: usize) -> Vec<Line<'static>> {
    // Finalized Text block — full markdown render via pulldown-cmark.
    // Single-line prose, unclosed fences, tables, etc.
    //
    // Gutter: assistant content sits at column 2 to match the rest of
    // the turn (thinking, tools, stats). Just prepending `"  "` to each
    // logical line isn't enough because long paragraphs wrap in
    // `emit_wrapped`'s `Paragraph::wrap` and the prefix doesn't carry
    // onto continuation rows. Instead we wrap the markdown output here
    // into a buffer of `width - 2`, then prepend `"  "` to every
    // physical row before handing the lines back — every wrap
    // continuation gets its own gutter.
    if text.is_empty() {
        return Vec::new();
    }
    let inner_w = (width as u16).saturating_sub(HORIZ_MARGIN).max(1);
    // Sanitised before layout, so a table measures what is printed (a
    // stripped joiner turns one wide emoji into two), and again after, as
    // in `block_to_lines`: the streaming peel in `scrollback` calls this
    // directly for stable text.
    let logical = render_markdown_block(&crate::sanitize::sanitize_text(text), inner_w);
    sanitize_lines(pre_wrap_with_gutter(logical, inner_w))
}

/// Wrap `lines` to `inner_w` via `Paragraph::wrap`, then prepend a
/// `"  "` left-gutter span to every physical row. The returned lines
/// already fit in `inner_w + 2 = width`, so the outer `emit_wrapped`
/// pass won't re-wrap them and the gutter survives.
///
/// Used only by `render_text_block` — other blocks (thinking, tools)
/// bake their gutter directly into their per-line output.
fn pre_wrap_with_gutter(lines: Vec<Line<'static>>, inner_w: u16) -> Vec<Line<'static>> {
    let mut rows = wrap_logical_lines(lines, inner_w);
    for row in &mut rows {
        row.spans.insert(0, Span::raw("  "));
    }
    rows
}

#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn wrap_logical_lines(lines: Vec<Line<'static>>, inner_w: u16) -> Vec<Line<'static>> {
    if lines.is_empty() {
        return Vec::new();
    }
    let w = inner_w.max(1);
    let para = Paragraph::new(Text::from(lines)).wrap(Wrap { trim: false });
    let n = para.line_count(w) as u16;
    if n == 0 {
        return Vec::new();
    }
    let area = Rect::new(0, 0, w, n);
    let mut buf = Buffer::empty(area);
    para.render(area, &mut buf);
    buffer_rows_to_lines(&buf)
}

/// Read each row of `buf` back as a styled `Line<'static>`. Each cell
/// becomes its own `Span` carrying that cell's style; trailing whitespace
/// on each row is dropped. A wide character (an emoji, CJK) fills the cells
/// after its own with blanks the terminal never sees: they are skipped, or
/// every one would push the rest of its row a cell right (a table's right
/// border out of line). Shared with `scrollback`, which already depends on
/// this module.
pub(crate) fn buffer_rows_to_lines(buf: &Buffer) -> Vec<Line<'static>> {
    let area = buf.area;
    let mut out = Vec::with_capacity(area.height as usize);
    for y in 0..area.height {
        let mut spans: Vec<Span<'static>> = Vec::with_capacity(area.width as usize);
        let mut last_nonblank = 0usize;
        let mut hidden = 0usize;
        for x in 0..area.width {
            if hidden > 0 {
                hidden -= 1;
                continue;
            }
            let cell = &buf[(x, y)];
            // The width ratatui laid the cell out at, not the text's own.
            hidden = usize::from(cell.cell_width()).saturating_sub(1);
            let style = Style::default()
                .fg(cell.fg)
                .bg(cell.bg)
                .add_modifier(cell.modifier);
            spans.push(Span::styled(cell.symbol().to_string(), style));
            if cell.symbol() != " " || cell.bg != Color::Reset {
                last_nonblank = spans.len();
            }
        }
        spans.truncate(last_nonblank);
        out.push(Line::from(spans));
    }
    out
}

/// The turn footer (§8, §9.8) in hint: what the turn's work came to, then its
/// time and tokens, `6 steps · +3 −3 · 24.8s · 6.1k in · 412 out`
/// (`agent::present::work_footer`); a turn that ran no step says its time
/// and tokens alone, and one that counted no tokens its time.
fn render_stats_block(
    in_tok: u32,
    out_tok: u32,
    elapsed_ms: u64,
    work: agent::turn::Tally,
) -> Vec<Line<'static>> {
    let footer = format::work_footer(work, elapsed_ms, u64::from(in_tok), u64::from(out_tok));
    // 2-space gutter so the footer aligns with the input text (column 2,
    // after the prompt glyph).
    vec![Line::from(Span::styled(
        format!("  {footer}"),
        Style::default().fg(theme().hint),
    ))]
}

/// The one row a resumed turn's work is printed as (§9.4, Resume): `▸ 6
/// steps · +3 −3 · 24.8s`, the glyph in `hint` where a step's glyph stands,
/// the facts in `muted` with `+A` in `ok` and `−D` in `err`, in the words of
/// `agent::present::WorkFacts`. `ctrl+o` opens the steps it stands for.
pub(crate) fn work_row(facts: &agent::present::WorkFacts) -> Line<'static> {
    let muted = Style::default().fg(theme().muted);
    let mut spans = vec![Span::raw("  "), Glyph::Folded.span()];
    let agent::present::WorkFacts { steps, lines, time } = facts;
    let mut first = true;
    let mut separate = |spans: &mut Vec<Span<'static>>| {
        if !std::mem::take(&mut first) {
            spans.push(Span::styled(format::FACT_SEPARATOR, muted));
        }
    };
    if let Some(steps) = steps {
        separate(&mut spans);
        spans.push(Span::styled(steps.clone(), muted));
    }
    if let Some((added, removed)) = lines {
        separate(&mut spans);
        spans.push(Span::styled(
            format!("+{added}"),
            Style::default().fg(theme().ok),
        ));
        spans.push(Span::styled(" ", muted));
        spans.push(Span::styled(
            format!("−{removed}"),
            Style::default().fg(theme().err),
        ));
    }
    if let Some(time) = time {
        separate(&mut spans);
        spans.push(Span::styled(time.clone(), muted));
    }
    Line::from(spans)
}

/// A notice (design spec §9.9): `→ ` and one line in `muted`. No producer
/// of a `System` block writes markdown, so none is rendered.
fn render_system_block(text: &str) -> Vec<Line<'static>> {
    // First row carries the notice glyph; every later row gets a matching
    // 2-col gutter so the body stays aligned with the rest of the turn (tool
    // calls, stats, thinking).
    text.lines()
        .enumerate()
        .map(|(i, line)| {
            let prefix = if i == 0 {
                Glyph::Notice.span()
            } else {
                Span::raw("  ")
            };
            Line::from(vec![
                Span::raw("  "),
                prefix,
                Span::styled(line.to_string(), Style::default().fg(theme().muted)),
            ])
        })
        .collect()
}

/// The assistant text not yet printed, as the live area draws it: the rows
/// `render_text_block` will print when its block closes, without the blank
/// rows a flush trims from a block's end (the tail's own trailing blank line
/// would otherwise hold a row between it and the live line).
fn live_text_lines(text: &str, width: usize) -> Vec<Line<'static>> {
    let mut lines = render_text_block(text, width);
    while lines.last().is_some_and(|line| {
        line.spans
            .iter()
            .all(|span| span.content.trim().is_empty() && span.style.bg.is_none())
    }) {
        lines.pop();
    }
    lines
}

// ── active block rendering (live viewport) ────────────────────────────────────
//
// Assistant text streams here as it arrives (§9.8): the markdown block still
// being written, drawn as it will be printed. Blocks that closed are already
// in scrollback (`scrollback::collect_streaming_lines` peels them off the
// active block's text), so no row is ever both here and there. Reasoning
// shows its `✻ Thinking…` row and its last rows; tool calls show their step
// row, and a call still being written its pending row.

pub(crate) fn active_block_to_lines(block: &TurnBlock, width: usize) -> Vec<Line<'static>> {
    sanitize_lines(match block {
        TurnBlock::Text { text } => live_text_lines(text, width),
        TurnBlock::Thinking { text, .. } => {
            // Live while the model reasons: the `✻ Thinking…` row and the
            // reasoning's last rows under it. Once the block settles only
            // the compact `✻ Thought for Xs` row is printed (`flush_active`);
            // the whole text is the detail view's.
            let mut lines = vec![Line::from(vec![
                Span::raw("  "),
                Glyph::Reasoning.span(),
                Span::styled("Thinking…", Style::default().fg(theme().hint)),
            ])];
            lines.extend(reasoning_tail(text, width));
            lines
        }
        TurnBlock::ToolCall {
            name,
            label,
            status,
            result,
            elapsed_ms,
            ..
        } => {
            // ToolCall never streams character-by-character — render the
            // same way it'll appear in scrollback once finalized.
            let live_result = if matches!(status, ToolStatus::Running) {
                None
            } else {
                result.as_deref()
            };
            render_tool_call_block(name, label, *status, live_result, *elapsed_ms, width)
        }
        _ => Vec::new(),
    })
}

/// Rows of reasoning drawn live under `✻ Thinking…` (§9.5): the sentence
/// being written and some of the one before. More would push the input down
/// for text that is gone once the block settles.
pub(crate) const REASONING_TAIL_ROWS: usize = 3;

/// The last [`REASONING_TAIL_ROWS`] rows of `text` wrapped at `width`, in
/// `hint`, under the `Thinking…` word. Blank lines are not rows. Only the
/// end of the text is wrapped, so a long thought costs a frame no more than
/// a short one. Too narrow for a readable row, there is none.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(crate) fn reasoning_tail(text: &str, width: usize) -> Vec<Line<'static>> {
    // `  ✻ ` comes off the row's width, and the right margin.
    let indent = LEFT_GUTTER as usize + crate::ui_text::display_width(&Glyph::Reasoning.marker());
    let budget = width.saturating_sub(indent + RIGHT_MARGIN as usize);
    if budget < 12 {
        return Vec::new();
    }
    // A paragraph's end, a few times the bytes the tail's rows can hold: the
    // row it starts on is cut mid-word and falls outside the tail.
    let keep = budget * (REASONING_TAIL_ROWS + 1) * 4;
    let mut rows: Vec<String> = Vec::new();
    'lines: for line in text.lines().rev().map(str::trim).filter(|l| !l.is_empty()) {
        let start = line.len().saturating_sub(keep);
        let start = (start..line.len())
            .find(|&at| line.is_char_boundary(at))
            .unwrap_or(line.len());
        for piece in textwrap::wrap(&line[start..], budget).into_iter().rev() {
            rows.push(piece.into_owned());
            if rows.len() == REASONING_TAIL_ROWS {
                break 'lines;
            }
        }
    }
    let style = Style::default().fg(theme().hint);
    rows.into_iter()
        .rev()
        .map(|row| {
            Line::from(vec![
                Span::raw(" ".repeat(indent)),
                Span::styled(row, style),
            ])
        })
        .collect()
}

/// The call the model is writing, while its arguments stream (§9.6):
/// `⊙ Edit    …    writing 4s`. Only the live area draws it; the step's own
/// row takes its place once the call is whole and dispatched.
pub(crate) fn pending_call_lines(verb: &str, elapsed_ms: u64, width: usize) -> Vec<Line<'static>> {
    sanitize_lines(vec![tool::render_pending_call(verb, elapsed_ms, width)])
}

/// The stream gone quiet, while a call may be written (§9.6):
/// `⊙ Call    writing a tool call, no output yet    14s`. Only the live area
/// draws it, in the place of the pending call's row.
pub(crate) fn pending_quiet_lines(elapsed_ms: u64, width: usize) -> Vec<Line<'static>> {
    sanitize_lines(vec![tool::render_pending_quiet(elapsed_ms, width)])
}

#[cfg(test)]
mod tests;
