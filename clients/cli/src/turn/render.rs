//! Per-block rendering for finalized scrollback rows and the in-flight active
//! block in the live viewport.
//!
//! Each block flushes to scrollback independently, so each renderer outputs
//! only the lines for its own kind. The "active block" renderer further down
//! is similar but renders an in-flight, possibly partial block for the live
//! viewport (it shows e.g. a spinner-prefixed Thinking label rather than the
//! finalized one).

use crate::markdown::render_markdown_block;
use crate::sanitize::sanitize_lines;
use crate::theme::{DIM_COLOR, ERROR_COLOR, PRIMARY};
use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::{Color, Modifier, Style},
    text::{Line, Span, Text},
    widgets::{Paragraph, Widget, Wrap},
};

mod tool;

use crate::turn::{ToolStatus, TurnBlock};
pub(crate) use tool::approval_summary;
#[cfg(test)]
use tool::format_tool_elapsed;
use tool::render_tool_call_block;

const USER_BAR_BG: Color = Color::Rgb(37, 38, 46);
const USER_BAR_FG: Color = Color::Rgb(190, 195, 220);

/// Inner-content margins for "turn content" blocks (thinking, tools,
/// stats, assistant text). `UserBar` is exempt — it keeps its full-width
/// gray bar.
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
pub(crate) const LEFT_GUTTER: u16 = 2;
pub(crate) const RIGHT_MARGIN: u16 = 2;
const HORIZ_MARGIN: u16 = LEFT_GUTTER + RIGHT_MARGIN;

/// Truncate `s` to a terminal-cell budget and mark overflow with `…`.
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
        TurnBlock::UserBar { text } => render_user_bar(text, width),
        TurnBlock::Thinking {
            text,
            elapsed_ms,
            expanded,
        } => render_thinking_block(text, *elapsed_ms, *expanded, width),
        TurnBlock::Text { text } => render_text_block(text, width),
        TurnBlock::RejectedDraft {
            text,
            capability,
            reason,
            expanded,
        } => render_rejected_draft(text, capability, reason, *expanded, width),
        TurnBlock::ToolCall {
            name,
            args,
            status,
            result,
            elapsed_ms,
            ..
        } => render_tool_call_block(name, args, status, result.as_deref(), *elapsed_ms, width),
        TurnBlock::Stats {
            in_tok,
            out_tok,
            elapsed_ms,
        } => render_stats_block(*in_tok, *out_tok, *elapsed_ms),
        TurnBlock::Cancelled => render_cancelled_block(),
        TurnBlock::Incomplete { text } => render_incomplete_block(text),
        TurnBlock::System { text } => render_system_block(text, width),
        TurnBlock::Error { text } => render_error_block(text, width),
    })
}

fn render_user_bar(text: &str, width: usize) -> Vec<Line<'static>> {
    // Single-row gray bar spanning the full viewport width.
    let prefix = "❯ ";
    let prefix_visual = crate::ui_text::display_width(prefix);
    let max = width.saturating_sub(prefix_visual);
    let single = text.replace('\n', " ");
    let single_width = crate::ui_text::display_width(&single);
    let display: String = if single_width > max {
        crate::ui_text::truncate_to_width(&single, max)
    } else {
        format!("{}{}", single, " ".repeat(max.saturating_sub(single_width)))
    };
    // Pure content — the joiner pass in `flush_pending` inserts the
    // blank line that separates this from the surrounding cells.
    vec![Line::from(Span::styled(
        prefix.to_string() + &display,
        Style::default().bg(USER_BAR_BG).fg(USER_BAR_FG),
    ))]
}

/// Render a settled thinking block.
///
/// `compact` (the default) is one row:
///   `◇ Thought for Xs`
///
/// `expanded` is the header row plus the full reasoning indented two
/// spaces, dim-italic — i.e. the older "verbose thinking" rendering.
/// The user toggles between the two with `Ctrl+R`; the `expanded` flag
/// rides along on the [`TurnBlock::Thinking`] and survives reflow.
fn render_thinking_block(
    text: &str,
    elapsed_ms: Option<u64>,
    expanded: bool,
    width: usize,
) -> Vec<Line<'static>> {
    if text.trim().is_empty() {
        return Vec::new();
    }

    let header = thinking_header_line(elapsed_ms, expanded);
    if !expanded {
        return vec![header];
    }

    let mut out = vec![header];
    push_dim_body(
        &mut out,
        text,
        width,
        Style::default()
            .fg(DIM_COLOR)
            .add_modifier(Modifier::ITALIC),
    );
    out
}

/// Append `text` under a header row as an indented body in `style`, the shape
/// of an expanded thinking block or rejected draft.
fn push_dim_body(out: &mut Vec<Line<'static>>, text: &str, width: usize, style: Style) {
    // Pre-wrap each source line at `width - RIGHT_MARGIN` (textwrap
    // counts the leading "  " inside its width budget), with "  " as
    // both initial and subsequent indent. Each emitted row gets its
    // own left gutter; the right margin falls out naturally because
    // every row caps short of the screen edge by `RIGHT_MARGIN` cols.
    let body_width = width.saturating_sub(RIGHT_MARGIN as usize).max(3);
    let opts = textwrap::Options::new(body_width)
        .initial_indent("  ")
        .subsequent_indent("  ");
    for raw in text.lines() {
        if raw.trim().is_empty() {
            // Preserve paragraph-style internal blanks but drop runs —
            // matches the old streamed dim-italic behavior.
            if !matches!(out.last(), Some(l) if l.spans.is_empty()) {
                out.push(Line::from(""));
            }
            continue;
        }
        for piece in textwrap::wrap(raw, &opts) {
            out.push(Line::from(Span::styled(piece.to_string(), style)));
        }
    }
}

/// Header row for a settled thinking block. Glyph in primary color,
/// label dim. `▾` arrow when expanded; `▸` arrow + first-time hint
/// otherwise. The hint is benign once users learn it — a second pass
/// could suppress it after the first toggle.
fn thinking_header_line(elapsed_ms: Option<u64>, expanded: bool) -> Line<'static> {
    let elapsed = match elapsed_ms {
        Some(ms) if ms >= 60_000 => format!("{}m{}s", ms / 60_000, (ms / 1000) % 60),
        Some(ms) if ms >= 1000 => format!("{}s", ms / 1000),
        Some(ms) => format!("{ms}ms"),
        None => "—".to_string(),
    };
    let label = format!("Thought for {elapsed}");
    let arrow = if expanded { "▾" } else { "▸" };
    // 2-space left gutter aligns with the tool-call rows and the stats
    // line so all "agent activity" blocks share the same indent level.
    Line::from(vec![
        Span::raw("  "),
        Span::styled("◇ ", Style::default().fg(PRIMARY)),
        Span::styled(label, Style::default().fg(DIM_COLOR)),
        Span::raw("  "),
        Span::styled(arrow, Style::default().fg(DIM_COLOR)),
    ])
}

/// Render an answer a capability sent back. Collapsed (the default) it is one
/// dim row naming the capability and the first line of its reason:
///   `↻ grounding rejected this draft: <reason>  ▸`
/// Expanded, the draft text follows, dimmed, like an expanded thought.
fn render_rejected_draft(
    text: &str,
    capability: &str,
    reason: &str,
    expanded: bool,
    width: usize,
) -> Vec<Line<'static>> {
    let arrow = if expanded { "▾" } else { "▸" };
    // Gutter, glyph, and the arrow with its gap come off the label's budget.
    let budget = width.saturating_sub(2 + 2 + 3 + RIGHT_MARGIN as usize);
    let label = truncate_with_ellipsis(
        &format!(
            "{capability} rejected this draft: {}",
            crate::ui_text::first_line(reason)
        ),
        budget,
    );
    let header = Line::from(vec![
        Span::raw("  "),
        Span::styled("↻ ", Style::default().fg(PRIMARY)),
        Span::styled(
            label,
            Style::default()
                .fg(DIM_COLOR)
                .add_modifier(Modifier::ITALIC),
        ),
        Span::raw("  "),
        Span::styled(arrow, Style::default().fg(DIM_COLOR)),
    ]);
    let mut out = vec![header];
    if expanded {
        push_dim_body(&mut out, text, width, Style::default().fg(DIM_COLOR));
    }
    out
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
    let logical = render_markdown_block(text, inner_w);
    // Sanitised here as well as in `block_to_lines`: the streaming peel in
    // `scrollback` calls this directly for stable text.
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
/// on each row is dropped. Shared with `scrollback`, which already depends
/// on this module.
pub(crate) fn buffer_rows_to_lines(buf: &Buffer) -> Vec<Line<'static>> {
    let area = buf.area;
    let mut out = Vec::with_capacity(area.height as usize);
    for y in 0..area.height {
        let mut spans: Vec<Span<'static>> = Vec::with_capacity(area.width as usize);
        let mut last_nonblank = 0usize;
        for x in 0..area.width {
            let cell = &buf[(x, y)];
            let style = Style::default()
                .fg(cell.fg)
                .bg(cell.bg)
                .add_modifier(cell.modifier);
            spans.push(Span::styled(cell.symbol().to_string(), style));
            if cell.symbol() != " " || cell.bg != Color::Reset {
                last_nonblank = (x as usize) + 1;
            }
        }
        spans.truncate(last_nonblank);
        out.push(Line::from(spans));
    }
    out
}

fn render_stats_block(in_tok: u32, out_tok: u32, elapsed_ms: u64) -> Vec<Line<'static>> {
    let sec = elapsed_ms as f64 / 1000.0;
    let elapsed_str = if sec < 60.0 {
        format!("{sec:.1}s")
    } else {
        format!("{}m{}s", (sec as u64) / 60, (sec as u64) % 60)
    };
    // 2-space gutter so the stats line aligns with the input cursor
    // (which sits at column 2, after the "❯ " prompt prefix).
    let label = if in_tok > 0 || out_tok > 0 {
        format!("  {elapsed_str} - ↑{in_tok} ↓{out_tok} tokens")
    } else {
        format!("  ({elapsed_str})")
    };
    vec![Line::from(Span::styled(
        label,
        Style::default().fg(DIM_COLOR),
    ))]
}

/// The footer of a turn the user stopped: `✗ cancelled`, in the stats row's
/// slot and gutter. The glyph is the accent colour (a user action), not the
/// error colour, which stays reserved for things that actually failed.
fn render_cancelled_block() -> Vec<Line<'static>> {
    vec![Line::from(vec![
        Span::raw("  "),
        Span::styled("✗ ", Style::default().fg(PRIMARY)),
        Span::styled("cancelled", Style::default().fg(DIM_COLOR)),
    ])]
}

/// `⚠ Stopped before finishing: …` in the accent colour, where an answer
/// would be: the turn's text above it was unfinished narration.
fn render_incomplete_block(text: &str) -> Vec<Line<'static>> {
    text.lines()
        .enumerate()
        .map(|(index, line)| {
            let prefix = if index == 0 { "⚠ " } else { "  " };
            Line::from(vec![
                Span::raw("  "),
                Span::styled(prefix.to_string() + line, Style::default().fg(PRIMARY)),
            ])
        })
        .collect()
}

fn render_system_block(text: &str, width: usize) -> Vec<Line<'static>> {
    if system_text_is_markdown(text) {
        return render_text_block(text, width);
    }

    // First row carries the `→ ` indicator in the accent color; every later
    // row gets a matching 2-col gutter so the body stays aligned with the
    // rest of the turn (tool calls, stats, thinking). Ordinary system prose
    // always uses the terminal foreground; only the arrow itself is accented.
    text.lines()
        .enumerate()
        .map(|(i, line)| {
            let prefix = if i == 0 {
                Span::styled("→ ", Style::default().fg(PRIMARY))
            } else {
                Span::raw("  ")
            };
            Line::from(vec![
                Span::raw("  "),
                prefix,
                Span::styled(line.to_string(), Style::default().fg(Color::Reset)),
            ])
        })
        .collect()
}

fn render_error_block(text: &str, _width: usize) -> Vec<Line<'static>> {
    text.lines()
        .enumerate()
        .map(|(index, line)| {
            let prefix = if index == 0 { "✗ " } else { "  " };
            Line::from(vec![
                Span::raw("  "),
                Span::styled(prefix.to_string() + line, Style::default().fg(ERROR_COLOR)),
            ])
        })
        .collect()
}

fn system_text_is_markdown(text: &str) -> bool {
    let trimmed = text.trim_start();
    trimmed.starts_with("# ") || trimmed.starts_with("## ") || contains_markdown_table(text)
}

fn contains_markdown_table(text: &str) -> bool {
    let mut saw_pipe_row = false;
    for line in text.lines().map(str::trim) {
        if line.starts_with('|') && line.ends_with('|') {
            if saw_pipe_row && line.chars().all(|c| matches!(c, '|' | '-' | ':' | ' ')) {
                return true;
            }
            saw_pipe_row = true;
        } else if !line.is_empty() {
            saw_pipe_row = false;
        }
    }
    false
}

// ── active block rendering (live viewport) ────────────────────────────────────
//
// Text and Thinking partial tails are intentionally NOT rendered here —
// they only land in scrollback once a block boundary arrives, fully
// formatted. The Working spinner is the user-facing "model is producing
// output" indicator. Tool calls still appear live so the user sees what
// is currently running.

pub(crate) fn active_block_to_lines(block: &TurnBlock, width: usize) -> Vec<Line<'static>> {
    sanitize_lines(match block {
        TurnBlock::Text { .. } => Vec::new(),
        TurnBlock::Thinking { .. } => {
            // Live indicator while the model reasons: a single status
            // row, not the streaming text. The reasoning content stays in
            // `active_block.text` and only renders into scrollback once
            // the block settles (via `flush_active` → compact
            // `◇ Thought for Xs` row).
            vec![Line::from(vec![
                Span::raw("  "),
                Span::styled("◇ ", Style::default().fg(PRIMARY)),
                Span::styled(
                    "Thinking…",
                    Style::default()
                        .fg(DIM_COLOR)
                        .add_modifier(Modifier::ITALIC),
                ),
            ])]
        }
        TurnBlock::ToolCall {
            name,
            args,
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
            render_tool_call_block(name, args, status, live_result, *elapsed_ms, width)
        }
        _ => Vec::new(),
    })
}

#[cfg(test)]
mod tests;
