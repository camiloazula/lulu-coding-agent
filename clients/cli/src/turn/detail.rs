//! What the detail view shows of a step (design spec §9.15): its row, and
//! its whole content under it: a diff unfolded, what a command printed, what
//! a read returned, the reasoning, a rejected draft.
//!
//! A step is a tool call, a settled thought or a rejected draft; a folded
//! run of reads (`✓ Read    3 files  ▸`) is each of its reads.

use agent::turn::detail::{self as shared, Content, PieceTone};
use agent::turn::job::JobLink;
use ratatui::{
    style::{Modifier, Style},
    text::{Line, Span},
};

use crate::sanitize::sanitize_lines;
use crate::theme::theme;
use crate::turn::diff_render;
use crate::turn::render::{
    block_to_lines, rejected_draft_row, render_text_block, thinking_row, LEFT_GUTTER, RIGHT_MARGIN,
};
use crate::turn::TurnBlock;

/// Cells a tab stands for in a step's output.
const TAB: &str = "    ";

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
/// starts in the content column and ends before the right margin. A step tied
/// to a background job (`job`: a `wait` or a `stop`) opens on the command of
/// its job; the terminal draws no link to the step that started it.
pub(crate) fn body(step: &TurnBlock, width: usize, job: Option<&JobLink>) -> Vec<Line<'static>> {
    let mut lines = sanitize_lines(match shared::content_in(step, job) {
        Content::Diff(change) => diff_render::whole(&change, width).rows,
        Content::Markdown(text) => render_text_block(&text, width),
        Content::Draft { reason, text } => {
            let mut out = wrapped(&reason, width, Style::default().fg(theme().muted));
            out.push(Line::default());
            out.extend(render_text_block(&text, width));
            out
        }
        Content::Pieces(pieces) => pieces
            .iter()
            .flat_map(|piece| wrapped(&piece.text, width, style(piece.tone)))
            .collect(),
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

/// How a tone reads.
fn style(tone: PieceTone) -> Style {
    let theme = theme();
    match tone {
        PieceTone::Text => Style::default().fg(theme.text),
        PieceTone::Muted => Style::default().fg(theme.muted),
        PieceTone::Hint => Style::default().fg(theme.hint),
        PieceTone::Err => Style::default().fg(theme.err),
        PieceTone::Strong => Style::default().fg(theme.text).add_modifier(Modifier::BOLD),
    }
}

/// A row with nothing to see: spaces only, on no background.
fn blank(line: &Line<'_>) -> bool {
    line.spans
        .iter()
        .all(|span| span.content.trim().is_empty() && span.style.bg.is_none())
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
