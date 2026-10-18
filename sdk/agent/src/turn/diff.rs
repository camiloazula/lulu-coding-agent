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
use hunks::Row;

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
pub struct Line {
    pub sign: Sign,
    /// 1-based numbers in the old and in the new text.
    pub old: Option<usize>,
    pub new: Option<usize>,
    pub text: String,
    /// The bytes of `text` that changed against the line it was paired with.
    pub words: Vec<Range<usize>>,
}

impl Line {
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
    Line(Line),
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

/// One slot of the plan before it is filled in.
enum Slot {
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
            slots.push(Slot::Header(hunk.clone()));
        }
        slots.extend(hunk.clone().map(Slot::Code));
    }
    let hidden = hidden_lines(&mut slots, extent.fold_after());
    let drawn: HashSet<usize> = slots
        .iter()
        .filter_map(|slot| match slot {
            Slot::Code(at) => Some(*at),
            Slot::Header(_) => None,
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
            Slot::Header(hunk) => Item::Header(header(&rows, hunk.clone(), &after_lines)),
            Slot::Code(at) => {
                let row = &rows[*at];
                Item::Line(Line {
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
        largest_number: rows.iter().filter_map(Row::number).max(),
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
fn hidden_lines(slots: &mut Vec<Slot>, fold_after: usize) -> usize {
    if slots.len() <= fold_after {
        return 0;
    }
    let cut = slots.split_off(fold_after);
    while matches!(slots.last(), Some(Slot::Header(_))) {
        slots.pop();
    }
    cut.iter()
        .filter(|slot| matches!(slot, Slot::Code(_)))
        .count()
}

/// The first and last line of a hunk, in the new text (the old text's for a
/// hunk that is all removals).
fn hunk_lines(rows: &[Row], hunk: Range<usize>) -> (usize, usize) {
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
fn header(rows: &[Row], hunk: Range<usize>, after_lines: &[&str]) -> String {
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
            Item::Line(Line {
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
mod tests {
    use super::*;

    fn numbered(n: usize) -> String {
        (1..=n).fold(String::new(), |all, at| all + &format!("line {at}\n"))
    }

    fn lines(plan: &DiffPlan) -> Vec<(Sign, usize, &str)> {
        plan.items
            .iter()
            .filter_map(|item| match item {
                Item::Line(line) => Some((line.sign, line.number(), line.text.as_str())),
                Item::Header(_) => None,
            })
            .collect()
    }

    #[test]
    fn a_change_keeps_one_row_of_context_and_a_hunk_at_the_top_has_no_header() {
        let before = numbered(10);
        let after = before.replace("line 2\n", "line two\n");
        let plan = plan(Some(&before), &after, Extent::Step);
        assert_eq!((plan.added, plan.removed, plan.created), (1, 1, false));
        assert_eq!(
            lines(&plan),
            [
                (Sign::Context, 1, "line 1"),
                (Sign::Removed, 2, "line 2"),
                (Sign::Added, 2, "line two"),
                (Sign::Context, 3, "line 3"),
            ]
        );
        assert!(!plan
            .items
            .iter()
            .any(|item| matches!(item, Item::Header(_))));
    }

    #[test]
    fn a_later_hunk_is_headed_by_the_definition_it_sits_in_and_its_lines() {
        let before = "fn one() {\n    a();\n}\n\nfn two() {\n    b();\n    c();\n}\n";
        let after = before.replace("b();", "bee();");
        let plan = plan(Some(before), &after, Extent::Step);
        assert_eq!(
            plan.items[0],
            Item::Header("fn two · lines 5–7".to_string())
        );
        assert_eq!(plan.old_end, 7);
        assert_eq!(plan.new_end, 7);
    }

    #[test]
    fn the_words_that_changed_come_with_the_pair() {
        let plan = plan(
            Some("let a = f(30);\n"),
            "let a = f(cfg.n);\n",
            Extent::Step,
        );
        let words: Vec<Vec<Range<usize>>> = plan
            .items
            .iter()
            .filter_map(|item| match item {
                Item::Line(line) if line.sign != Sign::Context => Some(line.words.clone()),
                _ => None,
            })
            .collect();
        let spans: Vec<(usize, usize)> = words
            .iter()
            .map(|ranges| (ranges[0].start, ranges[0].end))
            .collect();
        assert_eq!(spans, [(10, 12), (10, 15)]);
    }

    #[test]
    fn a_long_diff_folds_after_twelve_rows_and_the_count_is_code_rows() {
        let before = numbered(60);
        let mut after = before.clone();
        for at in [5, 30, 55] {
            after = after.replace(&format!("line {at}\n"), &format!("changed {at}\n"));
        }
        let folded = plan(Some(&before), &after, Extent::Step);
        assert_eq!(folded.items.len(), 12);
        assert!(
            !matches!(folded.items.last(), Some(Item::Header(_))),
            "a fold never ends on a header"
        );
        let all = plan(Some(&before), &after, Extent::Preview(usize::MAX));
        let code = |plan: &DiffPlan| {
            plan.items
                .iter()
                .filter(|item| matches!(item, Item::Line(_)))
                .count()
        };
        assert_eq!(
            code(&folded) + folded.hidden,
            code(&all),
            "what is drawn and what is hidden are every code row"
        );
        assert_eq!(all.hidden, 0);
    }

    #[test]
    fn a_new_file_shows_three_rows_and_no_header() {
        let plan = plan(None, &numbered(30), Extent::Step);
        assert!(plan.created);
        assert_eq!((plan.added, plan.removed), (30, 0));
        assert_eq!(plan.items.len(), 3);
        assert_eq!(plan.hidden, 27);
        assert!(plan.items.iter().all(|item| matches!(item, Item::Line(_))));
        let whole = self::plan(None, &numbered(30), Extent::Whole);
        assert_eq!((whole.items.len(), whole.hidden), (30, 0));
    }
}
