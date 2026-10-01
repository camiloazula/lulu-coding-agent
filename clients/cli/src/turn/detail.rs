//! What the detail view shows of a step (design spec §9.15): its row, and
//! its whole content under it: a diff unfolded, what a command printed, what
//! a read returned, the reasoning, a rejected draft.
//!
//! A step is a tool call, a settled thought or a rejected draft; a folded
//! run of reads (`✓ Read    3 files  ▸`) is each of its reads.

use agent::capabilities_core::ToolIdentity;
use ratatui::{
    style::{Modifier, Style},
    text::{Line, Span},
};
use serde_json::Value;

use crate::sanitize::sanitize_lines;
use crate::theme::theme;
use crate::turn::diff_render;
use crate::turn::render::{
    block_to_lines, rejected_draft_row, render_text_block, thinking_row, LEFT_GUTTER, RIGHT_MARGIN,
};
use crate::turn::step::{Verb, LOCAL_RUN};
use crate::turn::{ToolStatus, TurnBlock};

/// Cells a tab stands for in a step's output.
const TAB: &str = "    ";

/// The steps among `blocks`, in order, a folded run as each of its steps.
pub(crate) fn steps<'a>(blocks: impl IntoIterator<Item = &'a TurnBlock>) -> Vec<&'a TurnBlock> {
    let mut out = Vec::new();
    for block in blocks {
        match block {
            TurnBlock::Steps { steps: folded } => out.extend(folded.iter()),
            block if is_step(block) => out.push(block),
            _ => {}
        }
    }
    out
}

/// Whether `block` is a step or holds one: what the detail view opens on.
pub(crate) fn has_step(block: &TurnBlock) -> bool {
    match block {
        TurnBlock::Steps { steps: folded } => !folded.is_empty(),
        block => is_step(block),
    }
}

/// A step of its own: a tool call, a rejected draft, a thought with words.
fn is_step(block: &TurnBlock) -> bool {
    match block {
        TurnBlock::ToolCall { .. } | TurnBlock::RejectedDraft { .. } => true,
        TurnBlock::Thinking { text, .. } => !text.trim().is_empty(),
        _ => false,
    }
}

/// The step's row, as scrollback shows it, at `width`: a thought or a draft
/// with `▾`, as its content is under it here.
pub(crate) fn row(step: &TurnBlock, width: usize) -> Line<'static> {
    let line = match step {
        TurnBlock::Thinking { elapsed_ms, .. } => thinking_row(*elapsed_ms, true),
        TurnBlock::RejectedDraft {
            capability, reason, ..
        } => rejected_draft_row(capability, reason, true, width),
        other => block_to_lines(other, width)
            .into_iter()
            .next()
            .unwrap_or_default(),
    };
    sanitize_lines(vec![line])
        .into_iter()
        .next()
        .unwrap_or_default()
}

/// The step's whole content at `width`, one screen row per line: every row
/// starts in the content column and ends before the right margin.
pub(crate) fn body(step: &TurnBlock, width: usize) -> Vec<Line<'static>> {
    let mut lines = sanitize_lines(match step {
        TurnBlock::Thinking { text, .. } => render_text_block(text, width),
        TurnBlock::RejectedDraft { text, reason, .. } => {
            let mut out = wrapped(reason.trim(), width, Style::default().fg(theme().muted));
            out.push(Line::default());
            out.extend(render_text_block(text, width));
            out
        }
        TurnBlock::ToolCall {
            name,
            args,
            status,
            result,
            ..
        } => tool_body(name, args, status, result.as_deref(), width),
        _ => Vec::new(),
    });
    // A blank row is empty (markdown's keep their gutter), and the content
    // ends on its last word.
    for line in &mut lines {
        if blank(line) {
            *line = Line::default();
        }
    }
    while lines.last().is_some_and(blank) {
        lines.pop();
    }
    lines
}

/// A row with nothing to see: spaces only, on no background.
fn blank(line: &Line<'_>) -> bool {
    line.spans
        .iter()
        .all(|span| span.content.trim().is_empty() && span.style.bg.is_none())
}

/// A tool call's content: an edit's or a write's whole diff, else the
/// command it ran (in full) and what it returned.
fn tool_body(
    name: &str,
    args: &Value,
    status: &ToolStatus,
    result: Option<&str>,
    width: usize,
) -> Vec<Line<'static>> {
    if let Some(diff) = result.and_then(|result| diff_render::whole(name, status, result, width)) {
        return diff.rows;
    }
    let mut out = Vec::new();
    let command = args
        .get("command")
        .or_else(|| args.get("value"))
        .and_then(Value::as_str)
        .filter(|_| Verb::of(name) == Some(Verb::Run));
    if let Some(command) = command {
        let bold = Style::default()
            .fg(theme().text)
            .add_modifier(Modifier::BOLD);
        out.extend(wrapped(&format!("$ {command}"), width, bold));
        out.push(Line::default());
    }
    for (text, style) in returned(name, status, result) {
        out.extend(wrapped(&text, width, style));
    }
    out
}

/// What a step returned, each piece in its style: its summary, then its
/// output (a command's, a read's excerpt, or the result's data), or its
/// error.
fn returned(name: &str, status: &ToolStatus, result: Option<&str>) -> Vec<(String, Style)> {
    let text = Style::default().fg(theme().text);
    let muted = Style::default().fg(theme().muted);
    let hint = Style::default().fg(theme().hint);
    let err = Style::default().fg(theme().err);
    let Some(raw) = result.filter(|_| *status != ToolStatus::Running) else {
        return vec![("No output yet".to_string(), hint)];
    };
    let Ok(parsed) = serde_json::from_str::<Value>(raw) else {
        return vec![(raw.to_string(), text)];
    };
    let field = |key: &str| {
        parsed
            .get(key)
            .and_then(Value::as_str)
            .filter(|value| !value.trim().is_empty())
            .map(str::to_string)
    };
    let data = parsed.get("data").filter(|data| !data.is_null());
    // An edit's or a write's data is the file before and after: its diff, or
    // (cut short, failed) nothing to show.
    let writes = matches!(
        ToolIdentity::parse(name),
        Some(ToolIdentity::Edit | ToolIdentity::Write)
    );
    let output = data.and_then(|data| {
        ["output", "excerpt"]
            .into_iter()
            .find_map(|key| data.get(key).and_then(Value::as_str))
            .map(str::to_string)
            .or_else(|| (!writes).then(|| serde_json::to_string_pretty(data).unwrap_or_default()))
    });
    let mut out = Vec::new();
    // The user's own `!cmd` keeps what it printed as its summary.
    let summary_style = if output.is_some() || name != LOCAL_RUN {
        muted
    } else {
        text
    };
    if *status == ToolStatus::Error {
        let error = field("error").or_else(|| field("summary"));
        out.extend(error.map(|error| (error, err)));
    } else {
        out.extend(field("summary").map(|summary| (summary, summary_style)));
    }
    if let Some(output) = output.filter(|output| !output.trim().is_empty()) {
        if !out.is_empty() {
            out.push((String::new(), text));
        }
        out.push((output, text));
    }
    if out.is_empty() {
        out.push(("No output".to_string(), hint));
    }
    out
}

/// `text` wrapped into rows in the content column, in `style`; blank lines
/// kept, tabs as spaces.
fn wrapped(text: &str, width: usize, style: Style) -> Vec<Line<'static>> {
    let columns = width
        .saturating_sub(usize::from(LEFT_GUTTER + RIGHT_MARGIN))
        .max(1);
    let gutter = " ".repeat(usize::from(LEFT_GUTTER));
    if text.is_empty() {
        return vec![Line::default()];
    }
    let mut out = Vec::new();
    for line in text.replace('\t', TAB).lines() {
        if line.trim().is_empty() {
            out.push(Line::default());
            continue;
        }
        for piece in textwrap::wrap(line, columns) {
            out.push(Line::from(vec![
                Span::raw(gutter.clone()),
                Span::styled(piece.into_owned(), style),
            ]));
        }
    }
    out
}

/// The content as `y` copies it: each row's text, without the gutter or
/// trailing spaces.
pub(crate) fn plain(body: &[Line<'_>]) -> String {
    let gutter = " ".repeat(usize::from(LEFT_GUTTER));
    body.iter()
        .map(|line| {
            let text: String = line
                .spans
                .iter()
                .map(|span| span.content.as_ref())
                .collect();
            let text = text.trim_end();
            text.strip_prefix(gutter.as_str())
                .unwrap_or(text)
                .to_string()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Where `query` occurs in `body`, ignoring case: `(row, first char)` of
/// each occurrence, in reading order. An empty query occurs nowhere.
pub(crate) fn occurrences(body: &[Line<'_>], query: &str) -> Vec<(usize, usize)> {
    let needle: Vec<char> = query.chars().map(fold_case).collect();
    if needle.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    for (at, line) in body.iter().enumerate() {
        let hay: Vec<char> = line
            .spans
            .iter()
            .flat_map(|span| span.content.chars())
            .map(fold_case)
            .collect();
        let mut start = 0;
        while start + needle.len() <= hay.len() {
            if hay[start..start + needle.len()] == needle[..] {
                out.push((at, start));
                start += needle.len();
            } else {
                start += 1;
            }
        }
    }
    out
}

/// `ch` as the search compares it: its first lowercase form.
fn fold_case(ch: char) -> char {
    ch.to_lowercase().next().unwrap_or(ch)
}

/// `line` with the chars `from..from + len` of each range painted as a match:
/// on `accent_soft`, and bold for the current one.
pub(crate) fn highlight(line: Line<'static>, ranges: &[(usize, usize, bool)]) -> Line<'static> {
    if ranges.is_empty() {
        return line;
    }
    let style_at = |at: usize| {
        ranges
            .iter()
            .find(|(from, len, _)| (*from..from + len).contains(&at))
            .map(|(_, _, current)| *current)
    };
    let mut spans: Vec<Span<'static>> = Vec::new();
    let mut at = 0;
    for span in line.spans {
        let mut piece = String::new();
        let mut piece_mark = None;
        for ch in span.content.chars() {
            let mark = style_at(at);
            if mark != piece_mark && !piece.is_empty() {
                spans.push(Span::styled(
                    std::mem::take(&mut piece),
                    marked(span.style, piece_mark),
                ));
            }
            piece_mark = mark;
            piece.push(ch);
            at += 1;
        }
        if !piece.is_empty() {
            spans.push(Span::styled(piece, marked(span.style, piece_mark)));
        }
    }
    Line::from(spans)
}

fn marked(style: Style, mark: Option<bool>) -> Style {
    match mark {
        None => style,
        Some(false) => style.bg(theme().accent_soft),
        Some(true) => style.bg(theme().accent_soft).add_modifier(Modifier::BOLD),
    }
}

#[cfg(test)]
mod tests;
