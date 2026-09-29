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
use ratatui::{
    style::{Color, Modifier, Style},
    text::{Line, Span},
};
use serde_json::Value;
use similar::ChangeTag;

use crate::format;
use crate::markdown::highlighter::highlight_per_line_for_path;
use crate::theme::theme;
use crate::turn::render::{LEFT_GUTTER, RIGHT_MARGIN};
use crate::turn::step::Verb;
use crate::turn::ToolStatus;

mod hunks;
mod scope;
mod words;

use hunks::{first_n_lines, Row};

/// Unchanged rows kept on each side of a change (the diffs mockup's one).
const CONTEXT_LINES: usize = 1;
/// … and in the detail view's whole diff (a unified diff's three).
const WHOLE_CONTEXT_LINES: usize = 3;
/// A diff shows at most this many rows (hunk headers included) …
const FOLD_AFTER: usize = 12;
/// … and a new file its first this many.
const NEW_FILE_ROWS: usize = 3;
/// Cells between the gutter and the line number.
const INDENT: usize = 2;
/// The line number's cells, right-aligned (more for a longer number).
const NUMBER_CELLS: usize = 5;
/// The sign cell: a space, the sign, two spaces.
const SIGN_CELLS: usize = 4;
/// The removed sign: a minus, as wide as `+`.
const MINUS: &str = "−";

/// A step's diff: what the step row says, and the rows under it.
#[derive(Clone, Debug)]
pub(crate) struct Diff {
    /// `Create` for a new file, `Edit` for a changed one.
    pub(crate) verb: Verb,
    pub(crate) path: String,
    pub(crate) added: usize,
    pub(crate) removed: usize,
    pub(crate) rows: Vec<Line<'static>>,
}

/// What an edit or write result says about the file.
struct Capture {
    path: String,
    /// `None` for a file the step created.
    before: Option<String>,
    after: String,
}

/// Whether a step is drawn as a diff (it is then a block of its own).
pub(crate) fn shows_diff(name: &str, status: &ToolStatus, result: Option<&str>) -> bool {
    result.is_some_and(|result| capture(name, status, result).is_some())
}

/// How much of a diff is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Extent {
    /// Under its step (§9.7): folded after 12 rows, a new file after 3; the
    /// fold row names `ctrl+o`, which shows the rest.
    Step,
    /// The question card's preview (§9.11): folded after this many rows,
    /// with no key (the card has the keyboard).
    Preview(usize),
    /// The detail view (§9.15): every row, with more context.
    Whole,
}

impl Extent {
    const fn context(self) -> usize {
        match self {
            Self::Step | Self::Preview(_) => CONTEXT_LINES,
            Self::Whole => WHOLE_CONTEXT_LINES,
        }
    }

    const fn fold_after(self) -> usize {
        match self {
            Self::Step => FOLD_AFTER,
            Self::Preview(rows) => rows,
            Self::Whole => usize::MAX,
        }
    }

    const fn new_file_rows(self) -> usize {
        match self {
            Self::Step | Self::Preview(_) => NEW_FILE_ROWS,
            Self::Whole => usize::MAX,
        }
    }
}

/// The diff of a settled edit or write step, or `None` when the step is not
/// one or its result carries no text to compare.
pub(crate) fn diff(name: &str, status: &ToolStatus, result: &str, width: usize) -> Option<Diff> {
    captured(name, status, result, width, Extent::Step)
}

/// The same step's diff whole, as the detail view shows it (§9.15): not
/// folded, with three rows of context each side.
pub(crate) fn whole(name: &str, status: &ToolStatus, result: &str, width: usize) -> Option<Diff> {
    captured(name, status, result, width, Extent::Whole)
}

fn captured(
    name: &str,
    status: &ToolStatus,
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

fn capture(name: &str, status: &ToolStatus, result: &str) -> Option<Capture> {
    let identity = ToolIdentity::parse(name)?;
    if !matches!(identity, ToolIdentity::Edit | ToolIdentity::Write) || *status != ToolStatus::Done
    {
        return None;
    }
    let parsed: Value = serde_json::from_str(result).ok()?;
    if parsed.get("code").and_then(Value::as_str) != Some("ok") {
        return None;
    }
    let data = parsed.get("data")?;
    // The sandbox gave up capturing a large file: no diff rather than a
    // wrong one.
    if data.get("truncated").and_then(Value::as_bool) == Some(true) {
        return None;
    }
    let text = |key: &str| data.get(key).and_then(Value::as_str).map(str::to_string);
    let created = data.get("created").and_then(Value::as_bool) == Some(true);
    let before = match identity {
        ToolIdentity::Edit => Some(text("before")?),
        _ if created => None,
        _ => text("before"),
    };
    Some(Capture {
        path: text("path")?,
        before,
        after: text("after")?,
    })
}

// ── A changed file ─────────────────────────────────────────────────────

/// One row the diff draws.
enum Item {
    Header(std::ops::Range<usize>),
    Code(usize),
}

fn edit_diff(path: &str, before: &str, after: &str, width: usize, extent: Extent) -> Diff {
    let rows = hunks::rows(before, after);
    let (added, removed) = hunks::counts(&rows);
    let hunks = hunks::hunks(&rows, extent.context());

    let mut plan = Vec::new();
    for hunk in &hunks {
        if hunk_lines(&rows, hunk.clone()).0 != 1 {
            plan.push(Item::Header(hunk.clone()));
        }
        plan.extend(hunk.clone().map(Item::Code));
    }
    let hidden = hidden_lines(&mut plan, extent.fold_after());

    let drawn: std::collections::HashSet<usize> = plan
        .iter()
        .filter_map(|item| match item {
            Item::Code(at) => Some(*at),
            Item::Header(_) => None,
        })
        .collect();

    // Highlight only through the last line drawn.
    let before_end = drawn.iter().filter_map(|at| rows[*at].old).max();
    let after_end = drawn.iter().filter_map(|at| rows[*at].new).max();
    let p = Path::new(path);
    let before_hl = highlight_per_line_for_path(first_n_lines(before, before_end.unwrap_or(0)), p);
    let after_hl = highlight_per_line_for_path(first_n_lines(after, after_end.unwrap_or(0)), p);

    // Word emphasis for the changed pairs drawn.
    let mut emphasis = std::collections::HashMap::new();
    for hunk in &hunks {
        let pairs = hunks::pairs(&rows, hunk.clone());
        for (old, new) in pairs
            .into_iter()
            .filter(|(old, new)| drawn.contains(old) || drawn.contains(new))
        {
            let (removed, added) = words::changed(&rows[old].text, &rows[new].text);
            emphasis.insert(old, removed);
            emphasis.insert(new, added);
        }
    }

    let layout = Layout::new(width, rows.iter().filter_map(Row::number).max());
    let after_lines: Vec<&str> = after.lines().collect();
    let mut lines: Vec<Line<'static>> = plan
        .iter()
        .map(|item| match item {
            Item::Header(hunk) => header(&rows, hunk.clone(), &after_lines, &layout),
            Item::Code(at) => {
                let row = &rows[*at];
                let (change, highlighted, line) = match row.tag {
                    ChangeTag::Insert => (Change::Added, &after_hl, row.new),
                    ChangeTag::Delete => (Change::Removed, &before_hl, row.old),
                    ChangeTag::Equal => (Change::Context, &after_hl, row.new),
                };
                let code = highlighted
                    .as_ref()
                    .and_then(|lines| lines.get(line?.checked_sub(1)?))
                    .cloned();
                let code = code_spans(code, &row.text);
                let words = emphasis.get(at).map_or(&[][..], Vec::as_slice);
                layout.row(row.number(), change, code, words)
            }
        })
        .collect();
    if hidden > 0 {
        lines.push(layout.more(hidden, extent));
    }
    Diff {
        verb: Verb::Edit,
        path: path.to_string(),
        added,
        removed,
        rows: lines,
    }
}

/// Cut `plan` to `fold_after` rows, never ending on a header with none of
/// its rows under it; the code rows cut off.
fn hidden_lines(plan: &mut Vec<Item>, fold_after: usize) -> usize {
    if plan.len() <= fold_after {
        return 0;
    }
    let cut = plan.split_off(fold_after);
    while matches!(plan.last(), Some(Item::Header(_))) {
        plan.pop();
    }
    cut.iter()
        .filter(|item| matches!(item, Item::Code(_)))
        .count()
}

/// The first and last line of a hunk, in the new text (the old text's for a
/// hunk that is all removals).
fn hunk_lines(rows: &[Row], hunk: std::ops::Range<usize>) -> (usize, usize) {
    let rows = &rows[hunk];
    let numbers: Vec<usize> = if rows.iter().any(|row| row.new.is_some()) {
        rows.iter().filter_map(|row| row.new).collect()
    } else {
        rows.iter().filter_map(|row| row.old).collect()
    };
    (
        numbers.first().copied().unwrap_or(1),
        numbers.last().copied().unwrap_or(1),
    )
}

/// `⋯ fn client · lines 38–43`, in the code column.
fn header(
    rows: &[Row],
    hunk: std::ops::Range<usize>,
    after_lines: &[&str],
    layout: &Layout,
) -> Line<'static> {
    let (first, last) = hunk_lines(rows, hunk.clone());
    let at = rows[hunk]
        .iter()
        .find_map(|row| row.new)
        .map(|line| line - 1);
    let mut facts = Vec::new();
    facts.extend(at.and_then(|at| scope::enclosing(after_lines, at)));
    facts.push(if first == last {
        format!("line {first}")
    } else {
        format!("lines {first}–{last}")
    });
    let text = format!("⋯ {}", facts.join(format::FACT_SEPARATOR));
    layout.note(Span::styled(text, Style::default().fg(theme().hint)))
}

// ── A new file ─────────────────────────────────────────────────────────

fn new_file(path: &str, after: &str, width: usize, extent: Extent) -> Diff {
    let total = after.lines().count();
    let shown = total.min(extent.new_file_rows());
    let highlighted = highlight_per_line_for_path(first_n_lines(after, shown), Path::new(path))
        .unwrap_or_default();
    let layout = Layout::new(width, Some(shown));
    let mut rows: Vec<Line<'static>> = after
        .lines()
        .take(shown)
        .enumerate()
        .map(|(at, text)| {
            let code = code_spans(highlighted.get(at).cloned(), text);
            layout.row(Some(at + 1), Change::Added, code, &[])
        })
        .collect();
    if total > shown {
        rows.push(layout.more(total - shown, extent));
    }
    Diff {
        verb: Verb::Create,
        path: path.to_string(),
        added: total,
        removed: 0,
        rows,
    }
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
            Some(word) => words::emphasize(code, words, word),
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

    /// `… 21 more lines  ctrl+o`: what the fold hides, and under a step the
    /// key of the detail view that shows them (§9.7).
    fn more(&self, lines: usize, extent: Extent) -> Line<'static> {
        let noun = if lines == 1 { "line" } else { "lines" };
        let mut row = self.note(Span::styled(
            format!("… {lines} more {noun}"),
            Style::default().fg(theme().hint),
        ));
        if extent == Extent::Step {
            row.spans.push(Span::raw("  "));
            row.spans.push(Span::styled(
                crate::keymap::DETAIL.label(),
                Style::default()
                    .fg(theme().text)
                    .add_modifier(Modifier::BOLD),
            ));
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
