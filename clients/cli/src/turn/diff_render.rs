//! The diff under an `edit` or `write` step (design spec §9.7).
//!
//! ```text
//!   ✓ Edit    sdk/providers/src/http.rs                   +2 −1 · 22ms
//!                ⋯ fn client · lines 38–43
//!         38     pub(crate) fn client(cfg: &Config) -> Result<Client> {
//!         39  −      let timeout = Duration::from_secs(30);
//!         39  +      let timeout = Duration::from_secs(cfg.timeout_secs);
//!         40         Client::builder()
//! ```
//!
//! A row is the line number (`hint`, right-aligned in 5 cells), the sign
//! cell (`+`/`−` bold in `sign_add`/`sign_del`, blank for context) and the
//! code in its syntax colours. Added rows sit on `diff_add`, removed rows on
//! `diff_del`; in a changed line pair the changed words get
//! `diff_add_word`/`diff_del_word`. A hunk that does not start at line 1 has
//! a header; the diff folds after 12 rows, a new file after 3.
//!
//! Only a successful edit or write whose result carries the file's text is
//! drawn this way; anything else (a failure, a capture the sandbox cut
//! short) is an ordinary step row.

use std::path::Path;

use agent::capabilities_core::ToolIdentity;
use agent::present::{self, FileChange};
use agent::turn::diff::{self as plan, first_n_lines, DiffPlan, Extent, Item, Sign};
use ratatui::{
    style::{Color, Modifier, Style},
    text::{Line, Span},
};

use crate::markdown::highlighter::highlight_per_line_for_path;
use crate::theme::theme;
use crate::turn::render::{LEFT_GUTTER, RIGHT_MARGIN};
use crate::turn::step::Verb;
use crate::turn::ToolStatus;

mod emphasis;

/// Cells between the gutter and the line number.
const INDENT: usize = 2;
/// The line number's cells, right-aligned (more for a longer number).
const NUMBER_CELLS: usize = 5;
/// The sign cell: a space, the sign, two spaces.
const SIGN_CELLS: usize = 4;
/// The removed sign: a minus, as wide as `+`.
const MINUS: &str = "−";

/// A step's diff: its counts for the step row's meta (§9.7) and the rows
/// under it.
#[derive(Clone, Debug)]
pub(crate) struct Diff {
    /// `Create` for a new file, `Edit` for a changed one.
    pub(crate) verb: Verb,
    pub(crate) added: usize,
    pub(crate) removed: usize,
    pub(crate) rows: Vec<Line<'static>>,
}

impl Diff {
    fn of(plan: &DiffPlan, rows: Vec<Line<'static>>) -> Self {
        Self {
            verb: if plan.created {
                Verb::Create
            } else {
                Verb::Edit
            },
            added: plan.added,
            removed: plan.removed,
            rows,
        }
    }
}

/// Whether a step is drawn as a diff (it is then a block of its own).
pub(crate) fn shows_diff(name: &str, status: ToolStatus, result: Option<&str>) -> bool {
    result.is_some_and(|result| capture(name, status, result).is_some())
}

/// The diff of a settled edit or write step, or `None` when the step is not
/// one or its result carries no text to compare.
pub(crate) fn diff(name: &str, status: ToolStatus, result: &str, width: usize) -> Option<Diff> {
    captured(name, status, result, width, Extent::Step)
}

/// The same step's diff whole, as the detail view shows it (§9.15): not
/// folded, with three rows of context each side.
pub(crate) fn whole(name: &str, status: ToolStatus, result: &str, width: usize) -> Option<Diff> {
    captured(name, status, result, width, Extent::Whole)
}

fn captured(
    name: &str,
    status: ToolStatus,
    result: &str,
    width: usize,
    extent: Extent,
) -> Option<Diff> {
    let capture = capture(name, status, result)?;
    let diff = match &capture.before {
        Some(before) => edit_diff(&capture.path, before, &capture.after, width, extent),
        None => new_file(&capture.path, &capture.after, width, extent),
    };
    Some(diff)
}

/// The diff an edit or write waiting on approval would make (the question
/// card's preview, §9.11): `before` is the file now (`None`: the call creates
/// it), `after` the file the call leaves. The same rows as a step's diff,
/// folded after `fold_after` rows.
pub(crate) fn preview(
    path: &str,
    before: Option<&str>,
    after: &str,
    width: usize,
    fold_after: usize,
) -> Diff {
    let extent = Extent::Preview(fold_after);
    match before {
        Some(before) => edit_diff(path, before, after, width, extent),
        None => new_file(path, after, width, extent),
    }
}

fn capture(name: &str, status: ToolStatus, result: &str) -> Option<FileChange> {
    if status != ToolStatus::Done {
        return None;
    }
    present::file_change(ToolIdentity::parse(name)?, result)
}

// ── The plan, drawn ────────────────────────────────────────────────────

/// A step's plan (`agent::turn::diff`) drawn in cells: the rows with their
/// syntax colours, the fold's row last.
fn draw(path: &str, before: Option<&str>, after: &str, width: usize, extent: Extent) -> Diff {
    let plan = plan::plan(before, after, extent);
    let p = Path::new(path);
    // Highlight only through the last line drawn.
    let before_hl = before
        .and_then(|before| highlight_per_line_for_path(first_n_lines(before, plan.old_end), p));
    let after_hl = highlight_per_line_for_path(first_n_lines(after, plan.new_end), p);
    let layout = Layout::new(width, plan.largest_number);
    let mut lines: Vec<Line<'static>> = plan
        .items
        .iter()
        .map(|item| match item {
            Item::Header(words) => layout.note(Span::styled(
                format!("⋯ {words}"),
                Style::default().fg(theme().hint),
            )),
            Item::Line(line) => {
                let (change, highlighted, number) = match line.sign {
                    Sign::Added => (Change::Added, &after_hl, line.new),
                    Sign::Removed => (Change::Removed, &before_hl, line.old),
                    Sign::Context => (Change::Context, &after_hl, line.new),
                };
                let code = highlighted
                    .as_ref()
                    .and_then(|lines| lines.get(number?.checked_sub(1)?))
                    .cloned();
                let code = code_spans(code, &line.text);
                layout.row(Some(line.number()), change, code, &line.words)
            }
        })
        .collect();
    if let Some(words) = plan.more_words() {
        lines.push(layout.more(words, extent));
    }
    Diff::of(&plan, lines)
}

fn edit_diff(path: &str, before: &str, after: &str, width: usize, extent: Extent) -> Diff {
    draw(path, Some(before), after, width, extent)
}

fn new_file(path: &str, after: &str, width: usize, extent: Extent) -> Diff {
    draw(path, None, after, width, extent)
}

// ── Rows ───────────────────────────────────────────────────────────────

#[derive(Clone, Copy, PartialEq, Eq)]
enum Change {
    Context,
    Added,
    Removed,
}

/// The code of one line: its syntax colours, or plain `text` for a language
/// the highlighter does not know.
fn code_spans(highlighted: Option<Vec<Span<'static>>>, text: &str) -> Vec<Span<'static>> {
    match highlighted {
        Some(spans) if !spans.is_empty() => spans,
        _ => vec![Span::styled(
            text.to_string(),
            Style::default().fg(theme().text),
        )],
    }
}

/// Where a diff's columns fall at one width.
struct Layout {
    number_cells: usize,
    /// The cell the tint ends before.
    edge: usize,
}

impl Layout {
    fn new(width: usize, largest_number: Option<usize>) -> Self {
        let digits = largest_number.unwrap_or(0).to_string().len();
        Self {
            number_cells: NUMBER_CELLS.max(digits),
            edge: width.saturating_sub(RIGHT_MARGIN as usize),
        }
    }

    /// The code column's first cell, counted after the gutter.
    const fn code_column(&self) -> usize {
        INDENT + self.number_cells + SIGN_CELLS
    }

    /// Cells left for the code.
    fn code_cells(&self) -> usize {
        self.edge
            .saturating_sub(LEFT_GUTTER as usize + self.code_column())
            .max(1)
    }

    fn row(
        &self,
        number: Option<usize>,
        change: Change,
        code: Vec<Span<'static>>,
        words: &[std::ops::Range<usize>],
    ) -> Line<'static> {
        let (sign, sign_colour, tint, word) = match change {
            Change::Context => (" ", theme().hint, None, None),
            Change::Added => (
                "+",
                theme().sign_add,
                Some(theme().diff_add),
                Some(theme().diff_add_word),
            ),
            Change::Removed => (
                MINUS,
                theme().sign_del,
                Some(theme().diff_del),
                Some(theme().diff_del_word),
            ),
        };
        let code = match word {
            Some(word) => emphasis::emphasize(code, words, word),
            None => code,
        };
        let number = number.map_or_else(String::new, |n| n.to_string());
        let mut spans = vec![
            Span::raw(" ".repeat(LEFT_GUTTER as usize)),
            Span::raw(" ".repeat(INDENT)),
            Span::styled(
                format!("{number:>width$}", width = self.number_cells),
                Style::default().fg(theme().hint),
            ),
            Span::raw(" "),
            Span::styled(
                sign,
                Style::default()
                    .fg(sign_colour)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::raw(" ".repeat(SIGN_CELLS - 2)),
        ];
        spans.extend(truncate_spans(&code, self.code_cells()));
        if let Some(tint) = tint.filter(|tint| *tint != Color::Reset) {
            let used: usize = spans
                .iter()
                .map(|span| crate::ui_text::display_width(span.content.as_ref()))
                .sum();
            if used < self.edge {
                spans.push(Span::raw(" ".repeat(self.edge - used)));
            }
            // The gutter stays unpainted; a changed word keeps its own.
            for span in &mut spans[1..] {
                if span.style.bg.is_none() {
                    span.style = span.style.bg(tint);
                }
            }
        }
        Line::from(spans)
    }

    /// A row with `note` in the code column (a hunk header).
    fn note(&self, note: Span<'static>) -> Line<'static> {
        Line::from(vec![
            Span::raw(" ".repeat(LEFT_GUTTER as usize + self.code_column())),
            note,
        ])
    }

    /// `… 21 more lines  ctrl+o expand`: what the fold hides, and under a
    /// step the hint of the detail view that shows them (§9.7), as a hint
    /// row draws it.
    fn more(&self, words: String, extent: Extent) -> Line<'static> {
        let mut row = self.note(Span::styled(words, Style::default().fg(theme().hint)));
        if extent == Extent::Step {
            row.spans.push(Span::raw("  "));
            row.spans
                .extend(crate::keymap::hint_spans(crate::keymap::DETAIL));
        }
        row
    }
}

/// `spans` cut to `max` cells, ending in `…` (in the last kept span's style)
/// when something was cut.
fn truncate_spans(spans: &[Span<'static>], max: usize) -> Vec<Span<'static>> {
    let width = |span: &Span<'_>| crate::ui_text::display_width(span.content.as_ref());
    if spans.iter().map(width).sum::<usize>() <= max {
        return spans.to_vec();
    }
    let budget = max.saturating_sub(1);
    let mut out: Vec<Span<'static>> = Vec::with_capacity(spans.len() + 1);
    let mut used = 0;
    let mut last_style = Style::default();
    for span in spans {
        let cells = width(span);
        if used + cells <= budget {
            last_style = span.style;
            out.push(span.clone());
            used += cells;
            continue;
        }
        let cut = crate::ui_text::truncate_to_width(span.content.as_ref(), budget - used);
        let cut = cut.strip_suffix('…').unwrap_or(&cut);
        if !cut.is_empty() {
            last_style = span.style;
            out.push(Span::styled(cut.to_string(), span.style));
        }
        break;
    }
    out.push(Span::styled("…", last_style));
    out
}

#[cfg(test)]
mod tests;
