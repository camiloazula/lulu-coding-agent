//! What the list shows, row by row (`app.md` §9.4, §15): a turn is your
//! message, its work, its answer and its footer, each a row of its own (a
//! step is one too), so that a session of two thousand steps is two thousand
//! cheap rows and the list draws the few in view. The work of a finished turn
//! is one row until the person opens it; the last turn's only once it ended
//! without a problem, so what went wrong stays in view.
//!
//! Nothing here draws. A [`PlanRow`] names a place in the [`TranscriptFrame`] and carries
//! a stamp of what it shows, so the list can tell which rows to measure
//! again after an event, and the spacing that goes above it.

use std::collections::{HashMap, HashSet};
use std::ops::Range;

use agent::turn::trace::CallRef;
use agent::turn::{folds_work, Block, Standing};

use super::frame::TranscriptFrame;

/// What the person has opened, against the default of a transcript that
/// shows the least that is still honest.
#[derive(Debug, Default, Clone)]
pub(super) struct Opened {
    /// Finished turns whose work is shown in place: opened by a click on the
    /// work row, and kept so until the session is cleared, the last turn's
    /// too once another begins.
    pub turns: HashSet<usize>,
    /// Folds of three or more reads, as `(turn, block)`.
    pub folds: HashSet<(usize, usize)>,
    /// Edits whose diff is shown, by their call.
    pub diffs: HashSet<CallRef>,
    /// Diffs shown past their fold, by their call.
    pub whole_diffs: HashSet<CallRef>,
    /// Long messages shown whole, by turn.
    pub messages: HashSet<usize>,
}

impl Opened {
    /// Open the work of turn `at` for a reveal, if it folds: a turn whose work
    /// does not fold now (one still running or that ended in a problem while
    /// it is the last, or one with too little work) is not remembered as
    /// opened, or it would come back open once it became one that folds.
    pub(super) fn reveal(&mut self, frame: &TranscriptFrame, at: usize) {
        if foldable_work(frame, at).is_some() {
            self.turns.insert(at);
        }
    }
}

/// Which row of the transcript's list a row is: a notice, the saved line, a
/// turn's folded work, a block, or a step of an unfolded run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum RowId {
    /// One of the start's notices, above the conversation.
    Notice(usize),
    /// What a saved session keeps, said once above its first replayed turn.
    Saved,
    /// The one row a finished turn's work folds to: `▸ 5 steps · …`.
    Work(usize),
    /// A block of a turn: `(turn, block)`.
    Block(usize, usize),
    /// A step inside an unfolded run of reads: `(turn, block, step)`.
    Member(usize, usize, usize),
}

/// One row of the list.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct PlanRow {
    pub place: RowId,
    /// Of what it shows (the block's stamp, with what is open in it): the
    /// row is the same only if the stamp is.
    pub stamp: u64,
    /// The space above it, in pixels.
    pub gap: f32,
    /// It is part of a finished turn's work, opened in place: drawn behind a
    /// 1 px rule (§15).
    pub inside: bool,
}

/// The space between two turns, and above a turn's first row.
const BETWEEN_TURNS: f32 = 28.;
/// Between one step and the next.
const BETWEEN_STEPS: f32 = 6.;
/// Between anything else in a turn.
const BETWEEN: f32 = 12.;
/// The blocks of turn `at`'s work, if it folds by the rule every frontend
/// keeps (`agent::turn::folds_work`): the turn is done, its work is
/// `WORK_FOLDS_AT` rows or more (a row is a block the list draws), and it is
/// not the last turn while that ended in a problem. A turn that ended in a
/// problem folds like any other once another begins, and keeps its problem
/// block.
pub(super) fn foldable_work(frame: &TranscriptFrame, at: usize) -> Option<Range<usize>> {
    let turn = frame.turns.get(at)?;
    let rows = turn.blocks[turn.work.clone()]
        .iter()
        .filter(|entry| !hidden(&entry.block))
        .count();
    let last = at + 1 >= frame.turns.len();
    folds_work(
        Standing {
            done: turn.done,
            problem: turn.problem,
            last,
        },
        rows,
    )
    .then(|| turn.work.clone())
}

/// The blocks of turn `at` that are not drawn: its work, while it is folded
/// and the person has not opened it.
pub(super) fn folded_work(
    frame: &TranscriptFrame,
    at: usize,
    opened: &Opened,
) -> Option<Range<usize>> {
    if opened.turns.contains(&at) {
        return None;
    }
    foldable_work(frame, at)
}

/// The rows of the list, top to bottom.
pub(super) fn plan(frame: &TranscriptFrame, notices: usize, opened: &Opened) -> Vec<PlanRow> {
    let mut rows: Vec<PlanRow> = Vec::new();
    let push = |rows: &mut Vec<PlanRow>,
                place: RowId,
                stamp: u64,
                class: Class,
                inside: bool,
                previous: &mut Option<Class>| {
        let gap = previous.map_or(0., |previous| gap_between(previous, class));
        rows.push(PlanRow {
            place,
            stamp,
            gap,
            inside,
        });
        *previous = Some(class);
    };
    let mut previous = None;
    for at in 0..notices {
        push(
            &mut rows,
            RowId::Notice(at),
            at as u64,
            Class::Notice,
            false,
            &mut previous,
        );
    }
    for (at, turn) in frame.turns.iter().enumerate() {
        // Over each run of saved turns with no record of their steps.
        if turn.saved && (at == 0 || !frame.turns[at - 1].saved) {
            push(
                &mut rows,
                RowId::Saved,
                0,
                Class::Notice,
                false,
                &mut previous,
            );
        }
        let work = foldable_work(frame, at);
        let open = opened.turns.contains(&at);
        for (index, entry) in turn.blocks.iter().enumerate() {
            let block = &*entry.block;
            // The work's one row stands where its first block would.
            if work.as_ref().is_some_and(|work| work.start == index) {
                push(
                    &mut rows,
                    RowId::Work(at),
                    u64::from(open),
                    Class::Work,
                    false,
                    &mut previous,
                );
            }
            if hidden(block) {
                continue;
            }
            let inside = work.as_ref().is_some_and(|work| work.contains(&index));
            if inside && !open {
                continue;
            }
            let class = class_of(index, block);
            let stamp = entry.stamp ^ openness(at, index, entry.calls.first(), opened);
            push(
                &mut rows,
                RowId::Block(at, index),
                stamp,
                class,
                inside,
                &mut previous,
            );
            if let Block::Steps { steps } = block {
                if opened.folds.contains(&(at, index)) {
                    for (member, step) in steps.iter().enumerate() {
                        let stamp = super::frame::stamp(step)
                            ^ openness(at, index, entry.calls.get(member), opened);
                        push(
                            &mut rows,
                            RowId::Member(at, index, member),
                            stamp,
                            Class::Step,
                            inside,
                            &mut previous,
                        );
                    }
                }
            }
        }
    }
    rows
}

/// What the list does not draw: an answer with nothing in it.
fn hidden(block: &Block) -> bool {
    matches!(block, Block::Text { text } if text.trim().is_empty())
        || matches!(block, Block::Thinking { text, elapsed_ms: Some(_) } if text.trim().is_empty())
}

/// What the person has opened in a row, folded into its stamp.
fn openness(turn: usize, block: usize, call: Option<&CallRef>, opened: &Opened) -> u64 {
    let mut bits = 0u64;
    if block == 0 && opened.messages.contains(&turn) {
        bits |= 1;
    }
    if opened.folds.contains(&(turn, block)) {
        bits |= 2;
    }
    if let Some(call) = call {
        if opened.diffs.contains(call) {
            bits |= 8;
        }
        if opened.whole_diffs.contains(call) {
            bits |= 16;
        }
    }
    bits.wrapping_mul(0x9e37_79b9_7f4a_7c15)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Class {
    Notice,
    /// The person's message that opens a turn.
    Turn,
    /// A finished turn's work, folded to its one row or opened.
    Work,
    Step,
    Other,
}

fn class_of(index: usize, block: &Block) -> Class {
    match block {
        Block::UserBar { .. } if index == 0 => Class::Turn,
        Block::ToolCall { .. } | Block::Steps { .. } | Block::Thinking { .. } => Class::Step,
        Block::System { .. } | Block::RejectedDraft { .. } => Class::Notice,
        _ => Class::Other,
    }
}

fn gap_between(above: Class, row: Class) -> f32 {
    match (above, row) {
        (_, Class::Turn) => BETWEEN_TURNS,
        (Class::Step | Class::Work, Class::Step) | (Class::Notice, Class::Notice) => BETWEEN_STEPS,
        _ => BETWEEN,
    }
}

/// How the rows of a list that held `old` become `new`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Change {
    /// Runs of rows of the old list taken out, each with how many rows
    /// replace it: in the old list's order and apart, so they are made last
    /// first.
    pub splices: Vec<(Range<usize>, usize)>,
    /// Rows that stay but show something else now, by where they are in the
    /// new list: measure them again once the splices are made.
    pub remeasure: Vec<usize>,
}

/// The least that turns `old` into `new`: rows alike at both ends stay; in
/// the middle, a row whose place is in both lists, in the same order, stays
/// too and is measured again where it differs (a fold's row whose chevron
/// turned, an answer that grew), and the runs between such rows are replaced.
/// A row measured again keeps the reader's place in it; a row replaced does
/// not, so the answer of a turn that finishes, its work folding above it and
/// its footer coming in below it in the same frame, is kept.
pub(super) fn change(old: &[PlanRow], new: &[PlanRow]) -> Change {
    let prefix = old
        .iter()
        .zip(new)
        .take_while(|(old_row, new_row)| old_row == new_row)
        .count();
    let suffix = old[prefix..]
        .iter()
        .rev()
        .zip(new[prefix..].iter().rev())
        .take_while(|(old_row, new_row)| old_row == new_row)
        .count();
    let (old_end, new_end) = (old.len() - suffix, new.len() - suffix);
    // Where each place of the new middle is; the saved-session notice can
    // stand more than once, so it is never one to hold on to.
    let in_new: HashMap<RowId, usize> = (prefix..new_end)
        .filter(|at| new[*at].place != RowId::Saved)
        .map(|at| (new[at].place, at))
        .collect();
    let mut splices = Vec::new();
    let mut remeasure = Vec::new();
    let (mut from_old, mut from_new) = (prefix, prefix);
    for (at, row) in old.iter().enumerate().take(old_end).skip(prefix) {
        let Some(&to) = in_new.get(&row.place) else {
            continue;
        };
        if to < from_new {
            continue;
        }
        if from_old < at || from_new < to {
            splices.push((from_old..at, to - from_new));
        }
        if *row != new[to] {
            remeasure.push(to);
        }
        (from_old, from_new) = (at + 1, to + 1);
    }
    if from_old < old_end || from_new < new_end {
        splices.push((from_old..old_end, new_end - from_new));
    }
    Change { splices, remeasure }
}

#[cfg(test)]
mod tests;
