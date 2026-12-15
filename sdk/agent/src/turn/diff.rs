//! What a step's diff shows (design spec §9.7), with no colour, glyph, width
//! or key in it: the rows of an edit or a new file, which hunks get a header
//! (and the definition it names), where the fold falls and how many code rows
//! it hides, and the words that changed in a pair of lines. A frontend draws
//! the plan in its own cells or pixels and colours the code its own way.

mod hunks;
mod scope;
mod words;

use std::collections::{HashMap, HashSet};
use std::ops::Range;

use similar::ChangeTag;

pub use hunks::first_n_lines;
use hunks::HunkRow;

use crate::present::FACT_SEPARATOR;

/// Unchanged rows kept on each side of a change (the diffs mockup's one).
pub const CONTEXT_LINES: usize = 1;
/// … and in the detail view's whole diff (a unified diff's three).
pub const WHOLE_CONTEXT_LINES: usize = 3;
/// A diff shows at most this many rows (hunk headers included) …
pub const FOLD_AFTER: usize = 12;
/// … and a new file its first this many.
pub const NEW_FILE_ROWS: usize = 3;

/// How much of a diff is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Extent {
    /// Under its step (§9.7): folded after 12 rows, a new file after 3.
    Step,
    /// The question card's preview (§9.11): folded after this many rows.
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

/// What a row does to the file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sign {
    Context,
    Added,
    Removed,
}

/// One line of code in the plan.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiffLine {
    pub sign: Sign,
    /// 1-based numbers in the old and in the new text.
    pub old: Option<usize>,
    pub new: Option<usize>,
    pub text: String,
    /// The bytes of `text` that changed against the line it was paired with.
    pub words: Vec<Range<usize>>,
}

impl DiffLine {
    /// The number the row shows: the new text's, or the old one's for a
    /// removed row.
    #[must_use]
    pub fn number(&self) -> usize {
        self.new.or(self.old).unwrap_or_default()
    }
}

/// One row of the plan.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Item {
    /// The words of a hunk header, without the `⋯` a frontend puts before
    /// them: `fn client · lines 38–43`.
    Header(String),
    Line(DiffLine),
}

/// A diff, ready to draw.
#[derive(Clone, Debug)]
pub struct DiffPlan {
    /// The call created the file.
    pub created: bool,
    pub added: usize,
    pub removed: usize,
    /// The rows to draw, the fold applied.
    pub items: Vec<Item>,
    /// The code rows the fold left out (never counting a header).
    pub hidden: usize,
    /// The largest line number in the whole diff, drawn or not: what a
    /// number column has to fit.
    pub largest_number: Option<usize>,
    /// The last line of the old and of the new text that is drawn, so a
    /// highlighter need not read past them.
    pub old_end: usize,
    pub new_end: usize,
}

impl DiffPlan {
    /// What the fold says it left out, `… 21 more lines`; `None` when
    /// nothing was folded.
    #[must_use]
    pub fn more_words(&self) -> Option<String> {
        (self.hidden > 0).then(|| {
            let noun = if self.hidden == 1 { "line" } else { "lines" };
            format!("… {} more {noun}", self.hidden)
        })
    }
}

/// The plan of the diff from `before` (`None`: the call created the file) to
/// `after`.
#[must_use]
pub fn plan(before: Option<&str>, after: &str, extent: Extent) -> DiffPlan {
    match before {
        Some(before) => edit(before, after, extent),
        None => new_file(after, extent),
    }
}

/// One row of the plan before it is filled in.
enum PendingRow {
    Header(Range<usize>),
    Code(usize),
}

fn edit(before: &str, after: &str, extent: Extent) -> DiffPlan {
    let rows = hunks::rows(before, after);
    let (added, removed) = hunks::counts(&rows);
    let hunks = hunks::hunks(&rows, extent.context());

    let mut slots = Vec::new();
    for hunk in &hunks {
        if hunk_lines(&rows, hunk.clone()).0 != 1 {
            slots.push(PendingRow::Header(hunk.clone()));
        }
        slots.extend(hunk.clone().map(PendingRow::Code));
    }
    let hidden = hidden_lines(&mut slots, extent.fold_after());
    let drawn: HashSet<usize> = slots
        .iter()
        .filter_map(|slot| match slot {
            PendingRow::Code(at) => Some(*at),
            PendingRow::Header(_) => None,
        })
        .collect();

    let mut emphasis: HashMap<usize, Vec<Range<usize>>> = HashMap::new();
    for hunk in &hunks {
        for (old, new) in hunks::pairs(&rows, hunk.clone())
            .into_iter()
            .filter(|(old, new)| drawn.contains(old) || drawn.contains(new))
        {
            let (removed, added) = words::changed(&rows[old].text, &rows[new].text);
            emphasis.insert(old, removed);
            emphasis.insert(new, added);
        }
    }

    let after_lines: Vec<&str> = after.lines().collect();
    let items = slots
        .iter()
        .map(|slot| match slot {
            PendingRow::Header(hunk) => Item::Header(header(&rows, hunk.clone(), &after_lines)),
            PendingRow::Code(at) => {
                let row = &rows[*at];
                Item::Line(DiffLine {
                    sign: match row.tag {
                        ChangeTag::Insert => Sign::Added,
                        ChangeTag::Delete => Sign::Removed,
                        ChangeTag::Equal => Sign::Context,
                    },
                    old: row.old,
                    new: row.new,
                    text: row.text.clone(),
                    words: emphasis.remove(at).unwrap_or_default(),
                })
            }
        })
        .collect();
    DiffPlan {
        created: false,
        added,
        removed,
        items,
        hidden,
        largest_number: rows.iter().filter_map(HunkRow::number).max(),
        old_end: drawn
            .iter()
            .filter_map(|at| rows[*at].old)
            .max()
            .unwrap_or(0),
        new_end: drawn
            .iter()
            .filter_map(|at| rows[*at].new)
            .max()
            .unwrap_or(0),
    }
}

/// Cut `slots` to `fold_after` rows, never ending on a header with none of
/// its rows under it; the code rows cut off.
fn hidden_lines(slots: &mut Vec<PendingRow>, fold_after: usize) -> usize {
    if slots.len() <= fold_after {
        return 0;
    }
    let cut = slots.split_off(fold_after);
    while matches!(slots.last(), Some(PendingRow::Header(_))) {
        slots.pop();
    }
    cut.iter()
        .filter(|slot| matches!(slot, PendingRow::Code(_)))
        .count()
}

/// The first and last line of a hunk, in the new text (the old text's for a
/// hunk that is all removals).
fn hunk_lines(rows: &[HunkRow], hunk: Range<usize>) -> (usize, usize) {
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

/// `fn client · lines 38–43`.
fn header(rows: &[HunkRow], hunk: Range<usize>, after_lines: &[&str]) -> String {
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
    facts.join(FACT_SEPARATOR)
}

fn new_file(after: &str, extent: Extent) -> DiffPlan {
    let total = after.lines().count();
    let shown = total.min(extent.new_file_rows());
    let items = after
        .lines()
        .take(shown)
        .enumerate()
        .map(|(at, text)| {
            Item::Line(DiffLine {
                sign: Sign::Added,
                old: None,
                new: Some(at + 1),
                text: text.to_string(),
                words: Vec::new(),
            })
        })
        .collect();
    DiffPlan {
        created: true,
        added: total,
        removed: 0,
        items,
        hidden: total - shown,
        largest_number: Some(shown),
        old_end: 0,
        new_end: shown,
    }
}

#[cfg(test)]
mod tests;
