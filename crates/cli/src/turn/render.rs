//! Per-block rendering for finalized scrollback rows and the in-flight active
//! block in the live viewport.
//!
//! Each block flushes to scrollback independently, so each renderer outputs
//! only the lines for its own kind. The "active block" renderer further down
//! is similar but renders an in-flight, possibly partial block for the live
//! viewport (it shows e.g. a spinner-prefixed Thinking label rather than the
//! finalized one).

use crate::markdown::render_markdown_block;
use crate::theme::{DIM_COLOR, PRIMARY};
use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::{Color, Modifier, Style},
    text::{Line, Span, Text},
    widgets::{Paragraph, Widget, Wrap},
};

mod tool;

use crate::turn::{ToolStatus, TurnBlock};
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
const LEFT_GUTTER: u16 = 2;
const RIGHT_MARGIN: u16 = 2;
const HORIZ_MARGIN: u16 = LEFT_GUTTER + RIGHT_MARGIN;

/// Truncate `s` to at most `max_chars` characters, replacing the overflow with
/// a trailing `…` (so the result is exactly `max_chars`). Char-based (the
/// codebase convention), so it never splits a multibyte char. Shared by the
/// TUI palette and the diff renderer.
pub(crate) fn truncate_with_ellipsis(s: &str, max_chars: usize) -> String {
    if max_chars == 0 {
        return String::new();
    }
    if s.chars().count() <= max_chars {
        return s.to_string();
    }
    let mut out: String = s.chars().take(max_chars - 1).collect();
    out.push('…');
    out
}

// ── build ratatui lines per finalized block ──────────────────────────────────

pub(crate) fn block_to_lines(block: &TurnBlock, width: usize) -> Vec<Line<'static>> {
    match block {
        TurnBlock::UserBar { text } => render_user_bar(text, width),
        TurnBlock::Thinking {
            text,
            elapsed_ms,
            expanded,
        } => render_thinking_block(text, *elapsed_ms, *expanded, width),
        TurnBlock::Text { text } => render_text_block(text, width),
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
        TurnBlock::System { text } => render_system_block(text),
    }
}

fn render_user_bar(text: &str, width: usize) -> Vec<Line<'static>> {
    // Single-row gray bar spanning the full viewport width.
    let prefix = "❯ ";
    let prefix_visual = prefix.chars().count();
    let max = width.saturating_sub(prefix_visual);
    let single = text.replace('\n', " ");
    let display: String = if single.chars().count() > max {
        format!(
            "{}…",
            single
                .chars()
                .take(max.saturating_sub(1))
                .collect::<String>()
        )
    } else {
        format!(
            "{}{}",
            single,
            " ".repeat(max.saturating_sub(single.chars().count()))
        )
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

    // Pre-wrap each source line at `width - RIGHT_MARGIN` (textwrap
    // counts the leading "  " inside its width budget), with "  " as
    // both initial and subsequent indent. Each emitted row gets its
    // own left gutter; the right margin falls out naturally because
    // every row caps short of the screen edge by `RIGHT_MARGIN` cols.
    let body_width = width.saturating_sub(RIGHT_MARGIN as usize).max(3);
    let opts = textwrap::Options::new(body_width)
        .initial_indent("  ")
        .subsequent_indent("  ");
    let body_style = Style::default()
        .fg(DIM_COLOR)
        .add_modifier(Modifier::ITALIC);

    let mut out = vec![header];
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
            out.push(Line::from(Span::styled(piece.to_string(), body_style)));
        }
    }
    out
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
    pre_wrap_with_gutter(logical, inner_w)
}

/// Wrap `lines` to `inner_w` via `Paragraph::wrap`, then prepend a
/// `"  "` left-gutter span to every physical row. The returned lines
/// already fit in `inner_w + 2 = width`, so the outer `emit_wrapped`
/// pass won't re-wrap them and the gutter survives.
///
/// Used only by `render_text_block` — other blocks (thinking, tools)
/// bake their gutter directly into their per-line output.
fn pre_wrap_with_gutter(lines: Vec<Line<'static>>, inner_w: u16) -> Vec<Line<'static>> {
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
    let mut rows = buffer_rows_to_lines(&buf);
    for row in &mut rows {
        row.spans.insert(0, Span::raw("  "));
    }
    rows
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

fn render_system_block(text: &str) -> Vec<Line<'static>> {
    // First row carries the `→ ` indicator in the accent color; every later
    // row gets a matching 2-col gutter so the body stays aligned with the
    // rest of the turn (tool calls, stats, thinking). The output body renders
    // in the normal text color (white) — only the leading indicator/echo row
    // is accented.
    text.lines()
        .enumerate()
        .map(|(i, line)| {
            let (pfx, color) = if i == 0 {
                ("→ ", PRIMARY)
            } else {
                ("  ", Color::White)
            };
            Line::from(Span::styled(
                pfx.to_string() + line,
                Style::default().fg(color),
            ))
        })
        .collect()
}

// ── active block rendering (live viewport) ────────────────────────────────────
//
// Text and Thinking partial tails are intentionally NOT rendered here —
// they only land in scrollback once a block boundary arrives, fully
// formatted. The Working spinner is the user-facing "model is producing
// output" indicator. Tool calls still appear live so the user sees what
// is currently running.

pub(crate) fn active_block_to_lines(block: &TurnBlock, width: usize) -> Vec<Line<'static>> {
    match block {
        TurnBlock::Text { .. } => Vec::new(),
        TurnBlock::Thinking { .. } => {
            // Live indicator while the model reasons. One row — Codex /
            // Claude-Code style. The reasoning content stays in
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
    }
}

#[cfg(test)]
mod tests;
