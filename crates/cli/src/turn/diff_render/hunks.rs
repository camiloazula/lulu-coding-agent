use ratatui::{
    style::{Color, Style},
    text::{Line, Span},
};
use similar::{ChangeTag, TextDiff};

use super::{diff_body_width, ADD_BG, CONTEXT_LINES, DEL_BG, DEL_COLOR, HUNK_COLOR, LEFT_GUTTER};
use crate::theme::{ADD_COLOR, DIM_COLOR};

/// The byte-slice of `s` containing only its first `n` lines (all of `s` if
/// it has `n` or fewer, `""` if `n == 0`). Used to bound syntax highlighting
/// to just the lines that will actually be rendered.
pub(super) fn first_n_lines(s: &str, n: usize) -> &str {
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
pub(super) fn last_kept_line(
    rows: &[Row],
    keep: &[bool],
    idx_of: impl Fn(&Row) -> Option<usize>,
) -> usize {
    rows.iter()
        .zip(keep)
        .filter(|(_, &k)| k)
        .filter_map(|(r, _)| idx_of(r))
        .max()
        .unwrap_or(0)
}

// ── Hunk computation + rendering ──────────────────────────────────────

/// One row in the rendered diff. We materialise all rows first so we
/// can post-process: count totals, collapse long unchanged runs, and
/// compute consistent line-number column widths.
pub(super) struct Row {
    tag: ChangeTag,
    pub(super) old_idx: Option<usize>, // 1-based
    pub(super) new_idx: Option<usize>, // 1-based
    text: String,
}

pub(super) fn collect_rows<'a>(diff: &TextDiff<'a, 'a, str>) -> Vec<Row> {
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

pub(super) fn count_changes(rows: &[Row]) -> (usize, usize) {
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
pub(super) fn compute_keep(rows: &[Row]) -> Vec<bool> {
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
pub(super) fn render_hunks(
    rows: &[Row],
    keep: &[bool],
    before_hl: &[Vec<Span<'static>>],
    after_hl: &[Vec<Span<'static>>],
    width: usize,
) -> Vec<Line<'static>> {
    let body_width = diff_body_width(width);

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
                out.push(Line::from(vec![
                    Span::raw("  ┃ "),
                    Span::styled(
                        format!("…  ({dropped} unchanged lines)"),
                        Style::default().fg(HUNK_COLOR),
                    ),
                ]));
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

/// Render one line: `  [+- ] NNN  <syntax-highlighted text>`. The
/// gutter (sign + line number) carries the diff color; the body uses
/// the supplied syntax-highlighted spans when available, otherwise
/// the diff color as a fallback. A subtle row background tint
/// (`row_bg`) is applied only inside the shared turn margins for `+`/`-`
/// rows, so add/del rows stay visually distinct without painting the
/// outer gutter.
#[allow(clippy::too_many_arguments)] // cohesive render helper; a params struct would only add ceremony
pub(super) fn diff_line(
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

    // `body_width` excludes the shared outer margins. Inside it: 1-col sign
    // gutter + space + line number + 2-space gutter + content.
    let prefix_width = 1 + 1 + line_num_width + 2;
    let content_budget = body_width.saturating_sub(prefix_width).max(1);

    // Build the content spans: either syntax-highlighted (preferred)
    // or a plain colored fallback.
    let content_spans: Vec<Span<'static>> = match hl_spans {
        Some(spans) if !spans.is_empty() => truncate_spans(spans, content_budget),
        _ => vec![Span::styled(
            crate::turn::render::truncate_with_ellipsis(text, content_budget),
            Style::default().fg(fallback_color),
        )],
    };

    // Keep the outer left margin in its own unstyled span. The remaining spans
    // form the tinted diff body, beginning at the same content column as every
    // other turn component.
    let mut spans: Vec<Span<'static>> = Vec::with_capacity(5 + content_spans.len());
    spans.push(Span::raw(" ".repeat(LEFT_GUTTER as usize)));
    let body_start = spans.len();
    spans.push(Span::styled(
        sign.to_string(),
        Style::default().fg(fallback_color),
    ));
    spans.push(Span::raw(" "));
    spans.push(Span::styled(num_str, Style::default().fg(DIM_COLOR)));
    spans.push(Span::raw("  "));
    spans.extend(content_spans);

    // Pad the inner body so the tint ends at the shared right margin. The
    // unstyled left span above and the terminal cells after this body remain
    // untouched, producing symmetric outer margins.
    let used: usize = spans[body_start..]
        .iter()
        .map(|span| crate::ui_text::display_width(span.content.as_ref()))
        .sum();
    if let Some(bg) = row_bg {
        if used < body_width {
            let pad = " ".repeat(body_width - used);
            spans.push(Span::raw(pad));
        }
        // Apply the tint only inside the outer margins.
        for s in &mut spans[body_start..] {
            s.style = s.style.bg(bg);
        }
    }

    Line::from(spans)
}

/// Truncate a span list to at most `max` terminal cells total, appending
/// a `…` (styled with the last span's fg color) when truncation kicks
/// in. Preserves per-span styling — that's the point of doing this at
/// span level instead of stringifying the line.
fn truncate_spans(spans: &[Span<'static>], max: usize) -> Vec<Span<'static>> {
    let total: usize = spans
        .iter()
        .map(|span| crate::ui_text::display_width(span.content.as_ref()))
        .sum();
    if total <= max {
        return spans.to_vec();
    }
    let mut out: Vec<Span<'static>> = Vec::with_capacity(spans.len() + 1);
    let mut used = 0usize;
    let budget = max.saturating_sub(1); // leave room for the ellipsis
    let mut last_style = Style::default();
    for s in spans {
        let n = crate::ui_text::display_width(s.content.as_ref());
        if used + n <= budget {
            last_style = s.style;
            out.push(s.clone());
            used += n;
        } else {
            let remaining = budget - used;
            if remaining > 0 {
                let truncated = crate::ui_text::truncate_to_width(s.content.as_ref(), remaining);
                let truncated = truncated
                    .strip_suffix('…')
                    .unwrap_or(&truncated)
                    .to_string();
                last_style = s.style;
                if !truncated.is_empty() {
                    out.push(Span::styled(truncated, s.style));
                }
            }
            break;
        }
    }
    out.push(Span::styled("…".to_string(), last_style));
    out
}

pub(super) fn max_line_num_width(max_line: usize) -> usize {
    let s = max_line.to_string();
    s.len().max(1)
}
