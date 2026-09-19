//! Turn a [`Layout`] into styled `Vec<Line<'static>>` box-art. Every line is
//! built to be no wider than the working width (the caller re-checks); every
//! span owns its `String` so the lines are `'static`.

use ratatui::style::Style;
use ratatui::text::{Line, Span};
use unicode_width::UnicodeWidthStr;

use super::layout::{Layout, Placed, RankRow};
use crate::theme::{DIM_COLOR, PRIMARY, SECONDARY, THIRD};

struct Glyphs {
    tl: char,
    tr: char,
    bl: char,
    br: char,
}

const SQUARE: Glyphs = Glyphs {
    tl: '┌',
    tr: '┐',
    bl: '└',
    br: '┘',
};
const ROUND: Glyphs = Glyphs {
    tl: '╭',
    tr: '╮',
    bl: '╰',
    br: '╯',
};

fn dim() -> Style {
    Style::default().fg(DIM_COLOR)
}

pub(super) fn render(l: &Layout) -> Vec<Line<'static>> {
    let mut out: Vec<Line<'static>> = Vec::new();

    for (ri, row) in l.rows.iter().enumerate() {
        // Subgraph section rules.
        for title in &row.headers {
            out.push(section_rule(title, l.working));
        }
        if row.boxes.is_empty() {
            continue;
        }
        // Connector row above this rank (skip the first rank / when nothing flows in).
        if ri > 0 {
            if let Some(line) = connector_row(&row.boxes, l.working) {
                out.push(line);
            }
        }
        out.extend(box_rows(row));
    }

    if !l.legend.is_empty() {
        out.push(Line::from(Span::styled("  edges".to_string(), dim())));
        for e in &l.legend {
            out.push(legend_line(e, l.working));
        }
    }

    out
}

/// A dim `── Title ───────` rule, like the code-block frame's labelled rule.
fn section_rule(title: &str, working: usize) -> Line<'static> {
    let label = format!(" {title} ");
    let lw = UnicodeWidthStr::width(label.as_str());
    let lead = 2usize;
    let tail = working.saturating_sub(lead + lw);
    Line::from(vec![
        Span::styled("─".repeat(lead), dim()),
        Span::styled(label, Style::default().fg(SECONDARY)),
        Span::styled("─".repeat(tail), dim()),
    ])
}

/// One row marking each box that receives flow from the rank above.
fn connector_row(boxes: &[Placed], working: usize) -> Option<Line<'static>> {
    let mut cells = vec![' '; working];
    let mut any = false;
    for b in boxes {
        if b.has_incoming && b.center < working {
            cells[b.center] = if b.incoming_directed { '▼' } else { '│' };
            any = true;
        }
    }
    if !any {
        return None;
    }
    let s: String = cells.into_iter().collect();
    Some(Line::from(Span::styled(
        s.trim_end().to_string(),
        Style::default().fg(THIRD),
    )))
}

/// The (top, label rows…, bottom) lines for a whole rank of boxes.
fn box_rows(row: &RankRow) -> Vec<Line<'static>> {
    let max_rows = row
        .boxes
        .iter()
        .map(|b| b.label_rows.len())
        .max()
        .unwrap_or(1)
        .max(1);
    let total_lines = max_rows + 2; // top border + labels + bottom border
    let mut lines: Vec<Line<'static>> = Vec::with_capacity(total_lines);

    for li in 0..total_lines {
        let mut spans: Vec<Span<'static>> = Vec::new();
        let mut col = 0usize;
        for b in &row.boxes {
            // Padding from current column to this box's left edge.
            if b.x > col {
                spans.push(Span::raw(" ".repeat(b.x - col)));
            }
            let content_w = b.box_w.saturating_sub(4);
            let g = if b.rounded { &ROUND } else { &SQUARE };
            if li == 0 {
                spans.push(Span::styled(
                    format!("{}{}{}", g.tl, "─".repeat(content_w + 2), g.tr),
                    dim(),
                ));
            } else if li == total_lines - 1 {
                spans.push(Span::styled(
                    format!("{}{}{}", g.bl, "─".repeat(content_w + 2), g.br),
                    dim(),
                ));
            } else {
                let label_idx = li - 1;
                let text = b.label_rows.get(label_idx).cloned().unwrap_or_default();
                let padded = pad_to(&text, content_w);
                spans.push(Span::styled("│".to_string(), dim()));
                spans.push(Span::raw(" ".to_string()));
                spans.push(Span::styled(padded, Style::default().fg(PRIMARY)));
                spans.push(Span::raw(" ".to_string()));
                spans.push(Span::styled("│".to_string(), dim()));
            }
            col = b.x + b.box_w;
        }
        lines.push(Line::from(spans));
    }
    lines
}

fn legend_line(e: &super::layout::LegendEdge, working: usize) -> Line<'static> {
    let arrow = if e.directed { " ─▶ " } else { " ── " };
    let mut spans = vec![
        Span::raw("  ".to_string()),
        Span::styled(e.from.clone(), Style::default().fg(SECONDARY)),
        Span::styled(arrow.to_string(), dim()),
        Span::styled(e.to.clone(), Style::default().fg(SECONDARY)),
    ];
    if let Some(label) = &e.label {
        // Truncate the label so the whole line stays within `working`.
        let used: usize = spans
            .iter()
            .map(|s| UnicodeWidthStr::width(s.content.as_ref()))
            .sum();
        let budget = working.saturating_sub(used + 4);
        let shown = truncate(label, budget);
        spans.push(Span::styled(format!("  ({shown})"), dim()));
    }
    Line::from(spans)
}

fn pad_to(s: &str, w: usize) -> String {
    let dw = UnicodeWidthStr::width(s);
    if dw >= w {
        return s.to_string();
    }
    let mut out = s.to_string();
    out.push_str(&" ".repeat(w - dw));
    out
}

fn truncate(s: &str, cap: usize) -> String {
    if UnicodeWidthStr::width(s) <= cap {
        return s.to_string();
    }
    if cap == 0 {
        return String::new();
    }
    let mut out = String::new();
    let mut w = 0;
    for ch in s.chars() {
        let cw = UnicodeWidthStr::width(ch.to_string().as_str());
        if w + cw > cap.saturating_sub(1) {
            break;
        }
        out.push(ch);
        w += cw;
    }
    out.push('…');
    out
}
