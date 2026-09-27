//! Polished diff rendering for the `edit` and `write` tools.
//!
//! When the sandbox returns an `EditData` or `WriteData` envelope with
//! `before`/`after` content, we render a Claude-style unified diff
//! inline in the scrollback:
//!
//! ```text
//!   ✓ Update(sdk/foo/src/lib.rs)
//!   ┃ Added 13 lines, removed 4 lines
//!     17     pub fn discover(cfg: &Config) -> Vec<LoadedCapability> {
//!     18 -      let mut caps = vec![Foo, Bar];
//!     18 +      let mut caps = vec![Foo, Bar, Baz];
//!     19 +      caps.extend(extra());
//!     20         caps
//!     21     }
//!     …  (12 unchanged lines)
//!     35     // tail
//! ```
//!
//! The frame is only produced on success; failed edits and oversized
//! captures (where the sandbox set `truncated: true`) fall back to the
//! caller's plain rendering.

use std::path::Path;

use agent::capabilities_core::ToolIdentity;
use ratatui::{
    style::{Color, Modifier, Style},
    text::{Line, Span},
};
use serde_json::Value;
use similar::TextDiff;

use crate::markdown::highlighter::highlight_per_line_for_path;
use crate::theme::{ADD_COLOR, DIM_COLOR, ERROR_COLOR};
use crate::turn::render::{LEFT_GUTTER, RIGHT_MARGIN};

mod hunks;

use crate::turn::ToolStatus;
use hunks::{
    collect_rows, compute_keep, count_changes, diff_line, first_n_lines, last_kept_line,
    max_line_num_width, render_hunks,
};

const CONTEXT_LINES: usize = 3;
/// Brand-new files (no "before") render their full content as
/// additions when at or below this many lines. Larger creations show
/// only the first preview block + a summary.
const FULL_CREATE_THRESHOLD: usize = 200;
/// How many lines of a large create we preview before saying
/// "… N more lines".
const CREATE_PREVIEW_LINES: usize = 20;

// Colors. Picked for legibility on the dark default theme we ship.
// `ADD_COLOR` is the shared token in `theme.rs`; the rest are diff-local.
const DEL_COLOR: Color = ERROR_COLOR;
const HUNK_COLOR: Color = Color::Rgb(140, 140, 200);
/// Subtle background tints for added/removed rows. With syntax
/// highlighting on the foreground, we can't rely on `fg` alone to
/// signal add/del; a dim bg tint keeps the rows visually distinct
/// without overpowering the syntax colors.
const ADD_BG: Color = Color::Rgb(20, 40, 25);
const DEL_BG: Color = Color::Rgb(45, 20, 22);

fn diff_body_width(width: usize) -> usize {
    width.saturating_sub((LEFT_GUTTER + RIGHT_MARGIN) as usize)
}

/// Try to render a polished diff for the tool call. Returns `None`
/// when this isn't an edit/write call, the result isn't success, or
/// the result lacks the diff-capture fields (sandbox set `truncated`,
/// or older sandbox without the fields). Caller falls back to the
/// plain `render_tool_call_block` envelope render in that case.
pub(crate) fn render_diff_block(
    name: &str,
    _args: &Value,
    status: &ToolStatus,
    result_json: &str,
    width: usize,
) -> Option<Vec<Line<'static>>> {
    let identity = ToolIdentity::parse(name);
    if !matches!(identity, Some(ToolIdentity::Edit | ToolIdentity::Write)) {
        return None;
    }
    if !matches!(status, ToolStatus::Done) {
        return None;
    }

    let parsed: Value = serde_json::from_str(result_json).ok()?;
    if parsed.get("code").and_then(|v| v.as_str()) != Some("ok") {
        return None;
    }
    let data = parsed.get("data")?;

    // `truncated` means the sandbox bailed on capture for size — we
    // don't try to render an inaccurate diff. Caller falls back.
    if data.get("truncated").and_then(Value::as_bool) == Some(true) {
        return None;
    }

    let path = data.get("path")?.as_str()?.to_string();

    if identity == Some(ToolIdentity::Write) {
        let after = data.get("after")?.as_str()?.to_string();
        let created = data
            .get("created")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let before = data
            .get("before")
            .and_then(|v| v.as_str())
            .map(ToString::to_string);
        Some(render_write_diff(
            &path,
            before.as_deref(),
            &after,
            created,
            width,
        ))
    } else {
        let before = data.get("before")?.as_str()?.to_string();
        let after = data.get("after")?.as_str()?.to_string();
        Some(render_edit_diff(&path, &before, &after, width))
    }
}

// ── Edit (Update) diff ─────────────────────────────────────────────────

fn render_edit_diff(path: &str, before: &str, after: &str, width: usize) -> Vec<Line<'static>> {
    let p = Path::new(path);

    let diff = TextDiff::from_lines(before, after);
    let rows = collect_rows(&diff);
    let keep = compute_keep(&rows);

    // Only syntax-highlight through the last line `render_hunks` will
    // actually render — everything past it collapses into a "… (N
    // unchanged lines)" marker and never reaches the screen. Highlighting
    // still has to walk sequentially from the start of the file, but for an
    // edit clustered away from a large file's tail this skips the highlighter's
    // per-line work for everything after the cutoff instead of running it over
    // the whole file just to discard most of the output.
    let before_cutoff = last_kept_line(&rows, &keep, |r| r.old_idx);
    let after_cutoff = last_kept_line(&rows, &keep, |r| r.new_idx);
    let before_hl =
        highlight_per_line_for_path(first_n_lines(before, before_cutoff), p).unwrap_or_default();
    let after_hl =
        highlight_per_line_for_path(first_n_lines(after, after_cutoff), p).unwrap_or_default();

    let (added, removed) = count_changes(&rows);
    let mut out = vec![header_line("Update", path), summary_line(added, removed)];
    out.extend(render_hunks(&rows, &keep, &before_hl, &after_hl, width));
    out
}

// ── Write diff ─────────────────────────────────────────────────────────

fn render_write_diff(
    path: &str,
    before: Option<&str>,
    after: &str,
    created: bool,
    width: usize,
) -> Vec<Line<'static>> {
    if created || before.is_none() {
        return render_create(path, after, width);
    }
    // Existing file overwritten — treat as an Update.
    render_edit_diff(path, before.unwrap_or(""), after, width)
}

fn render_create(path: &str, after: &str, width: usize) -> Vec<Line<'static>> {
    let total_lines = after.lines().count();
    let take = if total_lines <= FULL_CREATE_THRESHOLD {
        total_lines
    } else {
        CREATE_PREVIEW_LINES
    };
    // Only highlight the `take` lines actually rendered below — for a large
    // file capped to CREATE_PREVIEW_LINES, that's a small prefix instead of
    // running the highlighter over the whole file just to show 20 lines of it.
    let after_hl = highlight_per_line_for_path(first_n_lines(after, take), Path::new(path))
        .unwrap_or_default();

    let mut out = vec![header_line("Create", path)];
    out.push(summary_line(total_lines, 0));

    let body_width = diff_body_width(width);
    let max_line_num_width = max_line_num_width(total_lines);

    for (i, line) in after.lines().take(take).enumerate() {
        let hl = after_hl.get(i).cloned();
        out.push(diff_line(
            "+",
            Some(i + 1),
            line,
            hl.as_deref(),
            ADD_COLOR,
            Some(ADD_BG),
            body_width,
            max_line_num_width,
        ));
    }

    if total_lines > FULL_CREATE_THRESHOLD {
        let remaining = total_lines.saturating_sub(CREATE_PREVIEW_LINES);
        out.push(Line::from(vec![
            Span::raw("  ┃ "),
            Span::styled(
                format!("…  ({remaining} more lines)"),
                Style::default().fg(HUNK_COLOR),
            ),
        ]));
    }
    out
}

// ── Header / summary ──────────────────────────────────────────────────

fn header_line(verb: &str, path: &str) -> Line<'static> {
    Line::from(vec![
        Span::raw("  "),
        Span::styled("✓ ", Style::default().fg(ADD_COLOR)),
        Span::styled(
            format!("{verb}("),
            Style::default().fg(ADD_COLOR).add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            path.to_string(),
            Style::default().fg(ADD_COLOR).add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            ")",
            Style::default().fg(ADD_COLOR).add_modifier(Modifier::BOLD),
        ),
    ])
}

fn summary_line(added: usize, removed: usize) -> Line<'static> {
    let txt = match (added, removed) {
        (0, 0) => "no changes".to_string(),
        (a, 0) => format!("Added {a} lines"),
        (0, r) => format!("Removed {r} lines"),
        (a, r) => format!("Added {a} lines, removed {r} lines"),
    };
    Line::from(vec![
        Span::raw("  ┃ "),
        Span::styled(txt, Style::default().fg(DIM_COLOR)),
    ])
}

#[cfg(test)]
mod tests;
