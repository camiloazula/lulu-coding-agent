//! Polished diff rendering for the `edit` and `write` tools.
//!
//! When the sandbox returns an `EditData` or `WriteData` envelope with
//! `before`/`after` content, we render a Claude-style unified diff
//! inline in the scrollback:
//!
//! ```text
//!   ● Update(crates/foo/src/lib.rs)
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

use ratatui::{
    style::{Color, Modifier, Style},
    text::{Line, Span},
};
use serde_json::Value;
use similar::{ChangeTag, TextDiff};

use crate::markdown::highlighter::highlight_per_line_for_path;
use crate::theme::{ADD_COLOR, DIM_COLOR, PRIMARY};
use crate::turn::ToolStatus;

const RIGHT_MARGIN: usize = 2;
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
const DEL_COLOR: Color = Color::Rgb(220, 110, 110);
const HUNK_COLOR: Color = Color::Rgb(140, 140, 200);
/// Subtle background tints for added/removed rows. With syntax
/// highlighting on the foreground, we can't rely on `fg` alone to
/// signal add/del; a dim bg tint keeps the rows visually distinct
/// without overpowering the syntax colors.
const ADD_BG: Color = Color::Rgb(20, 40, 25);
const DEL_BG: Color = Color::Rgb(45, 20, 22);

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
    if !matches!(name, "edit" | "write") {
        return None;
    }
    if matches!(status, ToolStatus::Error) {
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

    if name == "write" {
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

/// The byte-slice of `s` containing only its first `n` lines (all of `s` if
/// it has `n` or fewer, `""` if `n == 0`). Used to bound syntax highlighting
/// to just the lines that will actually be rendered.
fn first_n_lines(s: &str, n: usize) -> &str {
    if n == 0 {
        return "";
    }
    let mut seen = 0;
    for (i, _) in s.match_indices('\n') {
        seen += 1;
        if seen == n {
            return &s[..=i];
        }
    }
    s
}

/// Highest 1-based line number among rows `keep` marks true, on whichever
/// side `idx_of` reads (`old_idx` for the before-text, `new_idx` for the
/// after-text). `0` if nothing on that side is kept.
fn last_kept_line(rows: &[Row], keep: &[bool], idx_of: impl Fn(&Row) -> Option<usize>) -> usize {
    rows.iter()
        .zip(keep)
        .filter(|(_, &k)| k)
        .filter_map(|(r, _)| idx_of(r))
        .max()
        .unwrap_or(0)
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

    let body_width = width.saturating_sub(RIGHT_MARGIN).max(20);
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
        out.push(Line::from(Span::styled(
            format!("    …  ({remaining} more lines)"),
            Style::default().fg(HUNK_COLOR),
        )));
    }
    out
}

// ── Header / summary ──────────────────────────────────────────────────

fn header_line(verb: &str, path: &str) -> Line<'static> {
    Line::from(vec![
        Span::raw("  "),
        Span::styled("● ", Style::default().fg(PRIMARY)),
        Span::styled(
            format!("{verb}("),
            Style::default().fg(PRIMARY).add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            path.to_string(),
            Style::default().fg(PRIMARY).add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            ")",
            Style::default().fg(PRIMARY).add_modifier(Modifier::BOLD),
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

// ── Hunk computation + rendering ──────────────────────────────────────

/// One row in the rendered diff. We materialise all rows first so we
/// can post-process: count totals, collapse long unchanged runs, and
/// compute consistent line-number column widths.
struct Row {
    tag: ChangeTag,
    old_idx: Option<usize>, // 1-based
    new_idx: Option<usize>, // 1-based
    text: String,
}

fn collect_rows<'a>(diff: &TextDiff<'a, 'a, str>) -> Vec<Row> {
    let mut rows: Vec<Row> = Vec::new();
    for change in diff.iter_all_changes() {
        let mut text = change.value().to_string();
        // Strip trailing newline — TextDiff::from_lines preserves it.
        while text.ends_with('\n') || text.ends_with('\r') {
            text.pop();
        }
        rows.push(Row {
            tag: change.tag(),
            old_idx: change.old_index().map(|i| i + 1),
            new_idx: change.new_index().map(|i| i + 1),
            text,
        });
    }
    rows
}

fn count_changes(rows: &[Row]) -> (usize, usize) {
    let mut added = 0usize;
    let mut removed = 0usize;
    for r in rows {
        match r.tag {
            ChangeTag::Insert => added += 1,
            ChangeTag::Delete => removed += 1,
            _ => {}
        }
    }
    (added, removed)
}

/// Decide which rows to keep: `CONTEXT_LINES` of `Equal` immediately before
/// and after any run of `Insert`/`Delete`, plus the changed rows themselves.
/// Longer unchanged runs collapse to a single `…  (N unchanged lines)` gap
/// marker in [`render_hunks`]. Split out from `render_hunks` so the caller
/// can compute it BEFORE syntax-highlighting — bounding highlighting to just
/// the lines this will keep, instead of the whole file.
fn compute_keep(rows: &[Row]) -> Vec<bool> {
    let n = rows.len();
    let mut keep: Vec<bool> = vec![false; n];
    for (i, r) in rows.iter().enumerate() {
        if matches!(r.tag, ChangeTag::Insert | ChangeTag::Delete) {
            // Mark this row and CONTEXT_LINES of Equal context on
            // each side as "keep".
            keep[i] = true;
            // Look back.
            let mut k = 0usize;
            let mut j = i;
            while k < CONTEXT_LINES && j > 0 {
                j -= 1;
                if rows[j].tag == ChangeTag::Equal {
                    keep[j] = true;
                    k += 1;
                } else {
                    break;
                }
            }
            // Look forward.
            let mut k = 0usize;
            let mut j = i;
            while k < CONTEXT_LINES && j + 1 < n {
                j += 1;
                if rows[j].tag == ChangeTag::Equal {
                    keep[j] = true;
                    k += 1;
                } else {
                    break;
                }
            }
        }
    }
    keep
}

/// Render `rows`, keeping only what `keep` (from [`compute_keep`]) marks
/// true and collapsing the rest into `…  (N unchanged lines)` gap markers.
///
/// `before_hl` / `after_hl` are syntax-highlighted span arrays — one
/// `Vec<Span>` per source line — used to colour the body text. Empty
/// vectors mean the highlighter didn't recognise the language; the renderer
/// falls back to flat foreground in that case.
fn render_hunks(
    rows: &[Row],
    keep: &[bool],
    before_hl: &[Vec<Span<'static>>],
    after_hl: &[Vec<Span<'static>>],
    width: usize,
) -> Vec<Line<'static>> {
    let body_width = width.saturating_sub(RIGHT_MARGIN).max(20);

    // Max line-number width across both sides, computed across all
    // rows so the gutter is uniform.
    let max_line_num = rows
        .iter()
        .map(|r| r.new_idx.or(r.old_idx).unwrap_or(0))
        .max()
        .unwrap_or(0);
    let line_num_width = max_line_num_width(max_line_num);
    let n = rows.len();

    let mut out: Vec<Line<'static>> = Vec::new();
    let mut i = 0usize;
    while i < n {
        if keep[i] {
            out.push(row_to_line(
                &rows[i],
                before_hl,
                after_hl,
                body_width,
                line_num_width,
            ));
            i += 1;
        } else {
            // Collapse a run of dropped Equal rows.
            let start = i;
            while i < n && !keep[i] {
                i += 1;
            }
            let dropped = i - start;
            if dropped > 0 {
                out.push(Line::from(Span::styled(
                    format!("    …  ({dropped} unchanged lines)"),
                    Style::default().fg(HUNK_COLOR),
                )));
            }
        }
    }

    out
}

fn row_to_line(
    row: &Row,
    before_hl: &[Vec<Span<'static>>],
    after_hl: &[Vec<Span<'static>>],
    body_width: usize,
    line_num_width: usize,
) -> Line<'static> {
    let (sign, color, bg, num_for_display, hl_spans) = match row.tag {
        ChangeTag::Equal => {
            // Equal rows: content is the same on both sides; prefer
            // the after-side highlight (it's the freshest copy).
            let hl = row
                .new_idx
                .and_then(|i| after_hl.get(i - 1))
                .or_else(|| row.old_idx.and_then(|i| before_hl.get(i - 1)))
                .cloned();
            (" ", DIM_COLOR, None, row.new_idx.or(row.old_idx), hl)
        }
        ChangeTag::Insert => (
            "+",
            ADD_COLOR,
            Some(ADD_BG),
            row.new_idx,
            row.new_idx.and_then(|i| after_hl.get(i - 1)).cloned(),
        ),
        ChangeTag::Delete => (
            "-",
            DEL_COLOR,
            Some(DEL_BG),
            row.old_idx,
            row.old_idx.and_then(|i| before_hl.get(i - 1)).cloned(),
        ),
    };
    diff_line(
        sign,
        num_for_display,
        &row.text,
        hl_spans.as_deref(),
        color,
        bg,
        body_width,
        line_num_width,
    )
}

// ── Per-line render ───────────────────────────────────────────────────

/// Render one line: `  NNN  [+- ] <syntax-highlighted text>`. The
/// gutter (sign + line number) carries the diff color; the body uses
/// the supplied syntax-highlighted spans when available, otherwise
/// the diff color as a fallback. A subtle row background tint
/// (`row_bg`) is applied across all spans for `+`/`-` rows so add/del
/// rows stay visually distinct even when the syntax highlighter is
/// painting bright greens and reds.
#[allow(clippy::too_many_arguments)] // cohesive render helper; a params struct would only add ceremony
fn diff_line(
    sign: &str,
    line_num: Option<usize>,
    text: &str,
    hl_spans: Option<&[Span<'static>]>,
    fallback_color: Color,
    row_bg: Option<Color>,
    body_width: usize,
    line_num_width: usize,
) -> Line<'static> {
    let num_str = match line_num {
        Some(n) => format!("{n:>line_num_width$}"),
        None => " ".repeat(line_num_width),
    };

    // Layout: 2 cols left margin + 1-col sign gutter + space + line
    // number + 2-space gutter + content.
    let prefix_width = 2 + 1 + 1 + line_num_width + 2;
    let content_budget = body_width.saturating_sub(prefix_width).max(8);

    // Build the content spans: either syntax-highlighted (preferred)
    // or a plain colored fallback.
    let content_spans: Vec<Span<'static>> = match hl_spans {
        Some(spans) if !spans.is_empty() => truncate_spans(spans, content_budget),
        _ => vec![Span::styled(
            super::render::truncate_with_ellipsis(text, content_budget),
            Style::default().fg(fallback_color),
        )],
    };

    // Gutter (left margin + sign + space + line number + double space).
    let mut spans: Vec<Span<'static>> = Vec::with_capacity(5 + content_spans.len());
    spans.push(Span::raw("  "));
    spans.push(Span::styled(
        sign.to_string(),
        Style::default().fg(fallback_color),
    ));
    spans.push(Span::raw(" "));
    spans.push(Span::styled(num_str, Style::default().fg(DIM_COLOR)));
    spans.push(Span::raw("  "));
    spans.extend(content_spans);

    // Pad the row with spaces so the bg tint extends to the right edge
    // even on short lines. Without this, only the actual text glyphs
    // get the tint and the row looks ragged.
    let used: usize = spans.iter().map(|s| s.content.chars().count()).sum();
    if let Some(bg) = row_bg {
        if used < body_width {
            let pad = " ".repeat(body_width - used);
            spans.push(Span::raw(pad));
        }
        // Apply bg tint to every span on the row.
        for s in &mut spans {
            s.style = s.style.bg(bg);
        }
    }

    Line::from(spans)
}

/// Truncate a span list to at most `max` characters total, appending
/// a `…` (styled with the last span's fg color) when truncation kicks
/// in. Preserves per-span styling — that's the point of doing this at
/// span level instead of stringifying the line.
fn truncate_spans(spans: &[Span<'static>], max: usize) -> Vec<Span<'static>> {
    let total: usize = spans.iter().map(|s| s.content.chars().count()).sum();
    if total <= max {
        return spans.to_vec();
    }
    let mut out: Vec<Span<'static>> = Vec::with_capacity(spans.len() + 1);
    let mut used = 0usize;
    let budget = max.saturating_sub(1); // leave room for the ellipsis
    let mut last_style = Style::default();
    for s in spans {
        let n = s.content.chars().count();
        if used + n <= budget {
            last_style = s.style;
            out.push(s.clone());
            used += n;
        } else {
            let remaining = budget - used;
            if remaining > 0 {
                let truncated: String = s.content.chars().take(remaining).collect();
                last_style = s.style;
                out.push(Span::styled(truncated, s.style));
            }
            break;
        }
    }
    out.push(Span::styled("…".to_string(), last_style));
    out
}

fn max_line_num_width(max_line: usize) -> usize {
    let s = max_line.to_string();
    s.len().max(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines_to_strings(lines: &[Line<'static>]) -> Vec<String> {
        lines
            .iter()
            .map(|l| {
                l.spans
                    .iter()
                    .map(|s| s.content.as_ref())
                    .collect::<String>()
            })
            .collect()
    }

    /// End-to-end smoke test: build a JSON envelope of the exact shape
    /// `capability-io` emits today for a successful `write`, then
    /// feed it to `render_diff_block`. If the renderer falls through
    /// (returns None), the wiring is broken — either the field names
    /// here drifted from the actual sandbox or the `code` matching
    /// changed. Catches the failure mode where a running lulu shows
    /// the envelope render despite our changes.
    #[test]
    fn renders_write_envelope_matching_actual_sandbox_shape() {
        // This mirrors `capability_io::response::ToolResponse::ok`
        // serialising a `WriteData` with all the new diff-capture fields.
        let result_json = serde_json::json!({
            "code": "ok",
            "summary": "CREATED tmp/diff_test.rs (3 lines, 36 bytes)",
            "data": {
                "path": "tmp/diff_test.rs",
                "sha256": "0123abc",
                "bytes": 36,
                "line_count": 3,
                "created": true,
                "after": "fn main() {\n    println!(\"hello\");\n}\n",
                // `before` is None for a new file — serde skips it.
                // `truncated` is false — serde skips it.
            }
        })
        .to_string();
        let out = render_diff_block(
            "write",
            &serde_json::json!({}),
            &ToolStatus::Done,
            &result_json,
            80,
        );
        assert!(
            out.is_some(),
            "renderer must produce a diff frame for the actual sandbox shape; \
             returning None means the live binary falls back to envelope render"
        );
        let lines = out.unwrap();
        let joined = lines_to_strings(&lines).join("\n");
        assert!(joined.contains("Create(tmp/diff_test.rs)"));
        assert!(joined.contains("fn main()"));
        assert!(joined.contains("println!(\"hello\")"));
    }

    #[test]
    fn renders_edit_envelope_matching_actual_sandbox_shape() {
        let result_json = serde_json::json!({
            "code": "ok",
            "summary": "EDITED tmp/diff_test.rs: replaced 1-line block with 1-line block",
            "data": {
                "path": "tmp/diff_test.rs",
                "sha256": "9876def",
                "bytes": 43,
                "old_lines": 1,
                "new_lines": 1,
                "before": "fn main() {\n    println!(\"hello\");\n}\n",
                "after": "fn main() {\n    println!(\"hello, world\");\n}\n",
            }
        })
        .to_string();
        let out = render_diff_block(
            "edit",
            &serde_json::json!({}),
            &ToolStatus::Done,
            &result_json,
            80,
        );
        assert!(out.is_some(), "renderer must produce a diff frame for edit");
        let joined = lines_to_strings(&out.unwrap()).join("\n");
        assert!(joined.contains("Update(tmp/diff_test.rs)"));
        assert!(joined.contains("hello, world"));
    }

    #[test]
    fn returns_none_for_non_edit_write_tools() {
        let out = render_diff_block(
            "bash",
            &serde_json::json!({}),
            &ToolStatus::Done,
            r#"{"code":"ok","data":{}}"#,
            80,
        );
        assert!(out.is_none());
    }

    #[test]
    fn returns_none_for_error_status() {
        let out = render_diff_block(
            "edit",
            &serde_json::json!({}),
            &ToolStatus::Error,
            r#"{"code":"ok","data":{"path":"x","before":"a","after":"b"}}"#,
            80,
        );
        assert!(out.is_none());
    }

    #[test]
    fn returns_none_for_truncated_capture() {
        let out = render_diff_block(
            "edit",
            &serde_json::json!({}),
            &ToolStatus::Done,
            r#"{"code":"ok","data":{"path":"x","before":"a","after":"b","truncated":true}}"#,
            80,
        );
        assert!(out.is_none());
    }

    #[test]
    fn renders_simple_edit_with_header_and_summary() {
        let result_json = serde_json::to_string(&serde_json::json!({
            "code": "ok",
            "data": {
                "path": "src/foo.rs",
                "before": "fn main() {\n    println!(\"hi\");\n}\n",
                "after": "fn main() {\n    println!(\"hello\");\n}\n",
            }
        }))
        .unwrap();
        let out = render_diff_block(
            "edit",
            &serde_json::json!({}),
            &ToolStatus::Done,
            &result_json,
            80,
        )
        .expect("should render");
        let text = lines_to_strings(&out).join("\n");
        assert!(text.contains("Update(src/foo.rs)"));
        assert!(text.contains("Added 1 lines, removed 1 lines"));
        assert!(text.contains("println!(\"hi\")"), "deletion text shows");
        assert!(text.contains("println!(\"hello\")"), "addition text shows");
    }

    #[test]
    fn renders_create_with_full_body_for_small_file() {
        let content = "line 1\nline 2\nline 3\n";
        let result_json = serde_json::to_string(&serde_json::json!({
            "code": "ok",
            "data": {
                "path": "new.rs",
                "after": content,
                "created": true,
            }
        }))
        .unwrap();
        let out = render_diff_block(
            "write",
            &serde_json::json!({}),
            &ToolStatus::Done,
            &result_json,
            80,
        )
        .expect("should render");
        let text = lines_to_strings(&out).join("\n");
        assert!(text.contains("Create(new.rs)"));
        assert!(text.contains("Added 3 lines"));
        assert!(text.contains("line 1"));
        assert!(text.contains("line 2"));
        assert!(text.contains("line 3"));
    }

    #[test]
    #[allow(clippy::format_collect)] // test fixture data, perf irrelevant
    fn renders_create_summary_for_large_file() {
        let content: String = (0..500).map(|i| format!("line {i}\n")).collect();
        let result_json = serde_json::to_string(&serde_json::json!({
            "code": "ok",
            "data": {
                "path": "big.rs",
                "after": content,
                "created": true,
            }
        }))
        .unwrap();
        let out = render_diff_block(
            "write",
            &serde_json::json!({}),
            &ToolStatus::Done,
            &result_json,
            80,
        )
        .expect("should render");
        let text = lines_to_strings(&out).join("\n");
        assert!(text.contains("Create(big.rs)"));
        assert!(text.contains("Added 500 lines"));
        assert!(text.contains("line 0"));
        // Preview + summary marker
        assert!(text.contains(&format!("({} more lines)", 500 - CREATE_PREVIEW_LINES)));
        // Late lines absent from preview
        assert!(!text.contains("line 499"));
    }

    #[test]
    fn long_lines_get_truncated_with_ellipsis() {
        let huge_line: String = "x".repeat(500);
        let before = format!("a\n{huge_line}\nc\n");
        let after = format!("a\n{huge_line}-EDITED\nc\n");
        let result_json = serde_json::to_string(&serde_json::json!({
            "code": "ok",
            "data": {
                "path": "wide.rs",
                "before": before,
                "after": after,
            }
        }))
        .unwrap();
        let out = render_diff_block(
            "edit",
            &serde_json::json!({}),
            &ToolStatus::Done,
            &result_json,
            80,
        )
        .expect("should render");
        // Some rendered line ends with the ellipsis (truncation marker).
        let any_truncated = out.iter().any(|l| {
            let s: String = l.spans.iter().map(|s| s.content.as_ref()).collect();
            s.ends_with('…')
        });
        assert!(any_truncated, "long line should be truncated with …");
    }

    #[test]
    #[allow(clippy::format_push_string)] // test fixture data, perf irrelevant
    fn context_collapse_between_distant_hunks() {
        let mut before = String::new();
        let mut after = String::new();
        for i in 0..40 {
            before.push_str(&format!("line {i}\n"));
            after.push_str(&format!("line {i}\n"));
        }
        // Edit at top.
        before = before.replace("line 2", "line TWO_OLD");
        after = after.replace("line 2", "line TWO_NEW");
        // Edit at bottom.
        before = before.replace("line 38", "line THIRTY_EIGHT_OLD");
        after = after.replace("line 38", "line THIRTY_EIGHT_NEW");

        let result_json = serde_json::to_string(&serde_json::json!({
            "code": "ok",
            "data": {
                "path": "two-hunks.rs",
                "before": before,
                "after": after,
            }
        }))
        .unwrap();
        let out = render_diff_block(
            "edit",
            &serde_json::json!({}),
            &ToolStatus::Done,
            &result_json,
            80,
        )
        .expect("should render");
        let text = lines_to_strings(&out).join("\n");
        assert!(text.contains("unchanged lines"), "should emit gap marker");
        assert!(text.contains("TWO_NEW"));
        assert!(text.contains("THIRTY_EIGHT_NEW"));
        // The vast majority of context (lines 5..36) collapses; we
        // shouldn't see "line 20" in the rendered output.
        assert!(!text.contains("line 20"), "middle context should collapse");
    }
}
