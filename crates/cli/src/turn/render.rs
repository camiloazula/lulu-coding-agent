//! Per-block rendering for finalized scrollback rows and the in-flight active
//! block in the live viewport.
//!
//! Each block flushes to scrollback independently, so each renderer outputs
//! only the lines for its own kind. The "active block" renderer further down
//! is similar but renders an in-flight, possibly partial block for the live
//! viewport (it shows e.g. a spinner-prefixed Thinking label rather than the
//! finalized one).

use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::{Color, Modifier, Style},
    text::{Line, Span, Text},
    widgets::{Paragraph, Widget, Wrap},
};
use serde_json::Value;

use crate::markdown::render_markdown_block;
use crate::theme::{ADD_COLOR, DIM_COLOR, PRIMARY};
use crate::turn::{ToolStatus, TurnBlock};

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

// ── tool arg summary ──────────────────────────────────────────────────────────

/// One-line argument summary that fills the parens in the tool header.
/// Unquoted so the tool call reads as a natural function-call expression
/// — `bash(ls -R)`, `read(Cargo.toml)` — matching Claude Code / Codex
/// style rather than the JSON-y `bash("ls -R")` shape.
fn tool_summary(name: &str, args: &Value) -> String {
    match name {
        "bash" => {
            let cmd = args["command"].as_str().unwrap_or("");
            let t: String = cmd.chars().take(80).collect();
            t.lines().next().unwrap_or("").to_string()
        }
        "read" | "write" | "edit" | "watch" => args["path"].as_str().unwrap_or("").to_string(),
        _ => {
            if let Some(p) = args["path"].as_str() {
                return p.to_string();
            }
            if let Value::Object(m) = args {
                if let Some((k, v)) = m.iter().next() {
                    let vs = match v {
                        Value::String(s) => s.chars().take(40).collect::<String>(),
                        other => other.to_string(),
                    };
                    return format!("{k}={vs}");
                }
            }
            String::new()
        }
    }
}

/// Pull a human-readable line out of a tool result.
///
/// lulu tools wrap their output in a small envelope:
/// `{"code": "ok"|"error"|"truncated", "summary": "…", "data": {…}, "error": "…"?}`.
/// The renderer wants ONLY the summary (for ok/truncated) or the error
/// message (for error). Rendering the raw JSON — which was the prior
/// behavior — leaks model-facing structure into the user's view.
///
/// Falls back to a truncated `first_line` of the raw string when the
/// payload isn't JSON (external tools / legacy responses) so we never
/// silently swallow output.
fn tool_result_summary(json_str: &str, status: &ToolStatus) -> String {
    if let Ok(v) = serde_json::from_str::<Value>(json_str) {
        if matches!(status, ToolStatus::Error) {
            if let Some(e) = v.get("error").and_then(Value::as_str) {
                return e.to_string();
            }
        }
        if let Some(s) = v.get("summary").and_then(Value::as_str) {
            return s.to_string();
        }
    }
    first_line(json_str, 200)
}

fn first_line(s: &str, max: usize) -> String {
    let flat = s.replace('\n', "↵ ");
    let t: String = flat.chars().take(max).collect();
    if t.len() < flat.len() {
        format!("{t}…")
    } else {
        t
    }
}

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

/// Color used for the error icon + error result text. Picked to read
/// as "failure" against the dark background without being so harsh it
/// pulls focus from the conversation — a slightly muted red.
const ERROR_COLOR: Color = Color::Rgb(220, 95, 95);

/// Render a tool-call block in the Claude Code / Codex / pi style:
///
/// ```text
///   ◆ bash(ls -R)
///     ⎿ exit=0: Cargo.lock + 41 more entries
/// ```
///
/// Header: 2-space gutter, status icon, bold tool name, dim args in
/// parens. Body (when a result is available): a child row prefixed by
/// `⎿` that quotes the tool's own `summary` (or `error`) field — NOT
/// the raw JSON envelope, which is model-facing plumbing the user
/// shouldn't see. Errors switch the icon AND the body color to red so
/// failures are visible at a glance.
///
/// Long summaries are pre-wrapped with `subsequent_indent` aligned
/// under the text (past the `⎿`), so continuation rows read as a
/// single attached thought, not a new event.
fn render_tool_call_block(
    name: &str,
    args: &Value,
    status: &ToolStatus,
    result: Option<&str>,
    elapsed_ms: Option<u64>,
    width: usize,
) -> Vec<Line<'static>> {
    // Polished diff rendering for edit/write tools. Falls back to the
    // generic envelope render below when the call failed, the sandbox
    // returned a `truncated` capture, or this isn't an edit/write
    // tool.
    if let Some(result_json) = result {
        if let Some(lines) =
            crate::turn::diff_render::render_diff_block(name, args, status, result_json, width)
        {
            return lines;
        }
    }

    let summary = tool_summary(name, args);
    // Per-status glyph: a completed read shows ✓, a live call shows ●, a
    // failure shows ✗ (icon + body both red). The match is exhaustive over
    // `ToolStatus`, so there is no generic fallback marker.
    let (icon, icon_color, body_color) = match status {
        ToolStatus::Done => ("✓", ADD_COLOR, DIM_COLOR),
        ToolStatus::Running => ("●", PRIMARY, DIM_COLOR),
        ToolStatus::Error => ("✗", ERROR_COLOR, ERROR_COLOR),
    };

    // Header shape: `◆ name (args)` — bold name, dim args wrapped in
    // dim parens. Single space between name and the opening paren.
    // No-arg tools (empty `summary`) emit just `◆ name`.
    let mut header_spans = vec![
        Span::raw("  "),
        Span::styled(format!("{icon} "), Style::default().fg(icon_color)),
        Span::styled(
            name.to_string(),
            Style::default().add_modifier(Modifier::BOLD),
        ),
    ];
    if !summary.is_empty() {
        header_spans.push(Span::styled(" (", Style::default().fg(DIM_COLOR)));
        header_spans.push(Span::styled(summary, Style::default().fg(DIM_COLOR)));
        header_spans.push(Span::styled(")", Style::default().fg(DIM_COLOR)));
    }
    // Right-aligned dim elapsed (e.g. `40ms`, `4.1s`): pad so the duration's
    // last cell lands at `width - RIGHT_MARGIN`. Omitted while the call is
    // still running (`None`) — the live Working bar carries elapsed then.
    // When the header already fills the row (a long path/command), the
    // duration is dropped rather than forced past the margin or wrapped onto
    // a second line: it's supplementary, and a clean header wins.
    if let Some(ms) = elapsed_ms {
        let meta = format_tool_elapsed(ms);
        let used: usize = header_spans.iter().map(|s| s.content.chars().count()).sum();
        let target = width.saturating_sub(RIGHT_MARGIN as usize);
        // Require room for the duration plus at least one separating space
        // within the target column; otherwise omit it (no overflow, no wrap).
        if let Some(pad) = target.checked_sub(used + meta.chars().count()) {
            if pad >= 1 {
                header_spans.push(Span::raw(" ".repeat(pad)));
                header_spans.push(Span::styled(meta, Style::default().fg(DIM_COLOR)));
            }
        }
    }
    let mut out = vec![Line::from(header_spans)];

    if let Some(raw) = result {
        let body = tool_result_summary(raw, status);
        // Indent layout for the child row:
        //   "    ⎿ "  →  2-col gutter + 2-col tool indent + glyph + space
        //   "      "  →  same 6-col offset for wrap continuations so the
        //                text stays in a single visual column.
        let body_width = width.saturating_sub(RIGHT_MARGIN as usize).max(8);
        let opts = textwrap::Options::new(body_width)
            .initial_indent("    ⎿ ")
            .subsequent_indent("      ");
        let body_style = Style::default().fg(body_color);
        for piece in textwrap::wrap(&body, &opts) {
            out.push(Line::from(Span::styled(piece.to_string(), body_style)));
        }
    }
    out
}

/// Format a tool call's wall-clock duration for the right-aligned header
/// meta: sub-second in `ms`, seconds with one decimal (`4.1s`), a minute or
/// more as `1m5s`. Kept separate from `render_stats_block`'s formatter so the
/// settled stats line and thinking header (both "keep as-is") never drift.
fn format_tool_elapsed(ms: u64) -> String {
    if ms < 1000 {
        format!("{ms}ms")
    } else {
        let secs = ms / 1000;
        if secs < 60 {
            format!("{:.1}s", ms as f64 / 1000.0)
        } else {
            format!("{}m{}s", secs / 60, secs % 60)
        }
    }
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
mod tests {
    use super::*;

    #[test]
    fn tool_elapsed_formats_ms_seconds_and_minutes() {
        assert_eq!(format_tool_elapsed(0), "0ms");
        assert_eq!(format_tool_elapsed(40), "40ms");
        assert_eq!(format_tool_elapsed(999), "999ms");
        assert_eq!(format_tool_elapsed(1000), "1.0s");
        assert_eq!(format_tool_elapsed(4100), "4.1s");
        assert_eq!(format_tool_elapsed(60_000), "1m0s");
        assert_eq!(format_tool_elapsed(65_000), "1m5s");
    }

    #[test]
    fn status_glyphs_are_distinct_per_tool_state() {
        let args = serde_json::json!({ "path": "lib.rs" });
        // The status glyph is the second header span (after the 2-col gutter).
        let glyph = |status, elapsed| {
            render_tool_call_block("read", &args, &status, None, elapsed, 80)[0].spans[1]
                .content
                .to_string()
        };
        assert_eq!(glyph(ToolStatus::Done, Some(40)), "✓ ");
        assert_eq!(glyph(ToolStatus::Running, None), "● ");
        assert_eq!(glyph(ToolStatus::Error, Some(12)), "✗ ");
    }

    #[test]
    fn done_row_ends_with_right_aligned_elapsed() {
        let args = serde_json::json!({ "path": "lib.rs" });
        let width = 80;
        let line = render_tool_call_block("read", &args, &ToolStatus::Done, None, Some(40), width)
            .remove(0);
        let last = line.spans.last().expect("header has spans");
        assert_eq!(last.content, "40ms");
        // The elapsed's last cell lands at `width - RIGHT_MARGIN`.
        let visual: usize = line.spans.iter().map(|s| s.content.chars().count()).sum();
        assert_eq!(visual, width - RIGHT_MARGIN as usize);
    }

    #[test]
    fn long_header_drops_elapsed_instead_of_overflowing() {
        // A path long enough that the header alone reaches the right margin —
        // there is no room to right-align a duration within the target column.
        // (The header itself may exceed `width`; scrollback wraps it. The fix
        // is that we don't *add* a forced-padding duration on top of that.)
        let path = "a/very/deeply/nested/path/that/eats/the/whole/row/module.rs";
        let args = serde_json::json!({ "path": path });
        let line =
            render_tool_call_block("read", &args, &ToolStatus::Done, None, Some(40), 40).remove(0);
        // The duration is dropped: the header still ends at its own closing
        // paren, with no padding + `ms` span pushed past the margin.
        assert_eq!(
            line.spans.last().unwrap().content,
            ")",
            "with no room, the header is left intact and the duration is omitted"
        );
    }

    #[test]
    fn running_row_omits_elapsed() {
        let args = serde_json::json!({ "command": "cargo test" });
        let line =
            render_tool_call_block("bash", &args, &ToolStatus::Running, None, None, 80).remove(0);
        assert!(
            !line.spans.last().unwrap().content.ends_with("ms"),
            "a still-running row shows no duration"
        );
    }
}
