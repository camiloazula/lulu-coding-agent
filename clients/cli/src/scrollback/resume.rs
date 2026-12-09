//! A loaded session's turns, printed (design spec §9.4, Resume): on
//! `/resume` and `lulu --session`, the last [`RESUME_TURNS`] turns are
//! printed as finished turns, each already folded the way every frontend
//! folds one (`agent::turn::folds_work`): your message, its work as one row
//! in the words of `agent::present::WorkFacts`, the answer, the footer. The
//! turns before them are one line, `… N earlier turns`.
//!
//! The turns are read back into the reducer as the app reads them (from
//! their record where it has one, else your words and the answer), so
//! `/copy`, `/copy N` and `ctrl+o` reach them, and taken as cells at once.
//! What is printed differs from the cells in two ways only, kept here by
//! cell id so the reflow on resize prints the same rows: cells that are not
//! printed (a folded work, the earlier turns), and rows printed before a
//! cell that are no block of the reducer's (the work row, the earlier
//! turns' line, the notice over turns saved without a record). Nothing is
//! ever folded after it was printed.

use std::collections::{HashMap, HashSet};

use agent::capabilities_core::SessionMemory;
use agent::model::Message;
use agent::present::WorkFacts;
use agent::turn::trace::Recorded;
use agent::turn::{folds_work, saved, work_end, work_start, Tally};
use ratatui::style::Style;
use ratatui::text::{Line, Span};

use crate::app::App;
use crate::theme::theme;
use crate::turn::render::{block_to_lines, work_row};
use crate::turn::{BlockKind, TurnBlock};

/// How many of a loaded session's last turns are printed; those before are
/// one line, `… N earlier turns`. The default (`tui.md` §9.4): the
/// terminal's scrollback holds the rest of a long session poorly, and the
/// agent, `↑` and `ctrl+o` have every turn.
pub(crate) const RESUME_TURNS: usize = 10;

/// A saved session as a load reads it from the memory capability: its
/// messages and the record of what its turns did.
#[derive(Debug, Default)]
pub(crate) struct Saved {
    pub(crate) messages: Vec<Message>,
    pub(crate) recorded: Recorded,
}

impl Saved {
    /// Session `id` as `memory` keeps it: no messages when it cannot be
    /// read (the load says why), no record when it has none.
    pub(crate) async fn read(memory: &dyn SessionMemory, id: &str) -> Self {
        Self {
            messages: memory.load_transcript(id).await.unwrap_or_default(),
            recorded: Recorded::read(&memory.load_trace(id).await),
        }
    }
}

/// What the scrollback prints of a loaded session in place of its cells.
#[derive(Debug, Default)]
pub(crate) struct Folds {
    /// Cells never printed: a folded turn's work, and the turns before the
    /// last [`RESUME_TURNS`].
    hidden: HashSet<u64>,
    /// Rows printed before a cell, by its id.
    before: HashMap<u64, Vec<FoldRow>>,
    /// The first cell taken but not printed yet: the next flush prints it
    /// and every cell after it, then what is pending.
    unprinted: Option<u64>,
}

/// A row printed in a loaded session that is no block of the reducer's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum FoldRow {
    /// `… 12 earlier turns`, in `muted`.
    Earlier(usize),
    /// `→ Saved without a record of the steps: …`, over a run of turns saved
    /// with your words and the answer alone (`present::UNRECORDED`).
    Unrecorded,
    /// A finished turn's work as one row: `▸ 6 steps · +3 −3 · 24.8s`.
    Work(WorkFacts),
}

impl FoldRow {
    /// The block kind the row joins as, for the blank rows around it (§7):
    /// a work row stands with steps, the others with notices.
    pub(crate) fn kind(&self) -> BlockKind {
        match self {
            Self::Earlier(_) | Self::Unrecorded => BlockKind::System,
            Self::Work(_) => BlockKind::Steps,
        }
    }

    /// Its rows at `width`.
    pub(crate) fn lines(&self, width: usize) -> Vec<Line<'static>> {
        match self {
            Self::Earlier(n) => vec![Line::from(vec![
                Span::raw("  "),
                Span::styled(
                    agent::present::earlier_turns(*n),
                    Style::default().fg(theme().muted),
                ),
            ])],
            Self::Unrecorded => block_to_lines(
                &TurnBlock::System {
                    text: agent::present::UNRECORDED.to_string(),
                },
                width,
            ),
            Self::Work(facts) => vec![work_row(facts)],
        }
    }
}

impl Folds {
    /// Whether cell `id` is not printed.
    pub(crate) fn hides(&self, id: u64) -> bool {
        self.hidden.contains(&id)
    }

    /// The rows printed before cell `id`.
    pub(crate) fn before(&self, id: u64) -> &[FoldRow] {
        self.before.get(&id).map_or(&[], Vec::as_slice)
    }

    /// The first cell not printed yet, taken: the flush prints from it.
    pub(crate) fn take_unprinted(&mut self) -> Option<u64> {
        self.unprinted.take()
    }

    fn hide(&mut self, ids: impl IntoIterator<Item = u64>) {
        self.hidden.extend(ids);
    }

    fn put_before(&mut self, id: u64, row: FoldRow) {
        self.before.entry(id).or_default().push(row);
    }
}

/// Take `block` as a cell of the reducer's, and give its id.
fn take(app: &mut App, block: TurnBlock) -> u64 {
    let transcript = &mut app.conversation.transcript;
    transcript.mark_taken(block);
    transcript.transcript_cells.last().map_or(0, |cell| cell.id)
}

/// Whether `block` prints no row (`block_to_lines` gives it none): a work
/// row stands for rows, so these are not counted.
fn prints_nothing(block: &TurnBlock) -> bool {
    match block {
        TurnBlock::Text { text } | TurnBlock::Thinking { text, .. } => text.trim().is_empty(),
        _ => false,
    }
}

/// Put `saved`'s turns into the conversation and have the next flush print
/// them, after what waits to be printed (the load's notices): the last
/// [`RESUME_TURNS`] each folded by the rule every frontend keeps, the ones
/// before as `… N earlier turns`. A session with no turns prints nothing.
pub(crate) fn print_saved(app: &mut App, saved: &Saved) {
    let turns = saved::turns(&saved.messages);
    if turns.is_empty() {
        return;
    }
    // What waits goes first, as cells, so the turns print after it and a
    // reflow prints them in the same order.
    let mut first = None;
    let pending = app.conversation.transcript.take_pending();
    for block in pending {
        first = first.or(Some(take(app, block)));
    }
    let count = turns.len();
    let shown_from = count.saturating_sub(RESUME_TURNS);
    let mut last_saved = false;
    for (at, turn) in turns.into_iter().enumerate() {
        let shown = at >= shown_from;
        // The `!cmd` runs saved into the message ran before it, after the
        // turn before: each the step it ended as, as it printed live.
        let mut lead = Vec::new();
        for run in &turn.runs {
            lead.push(take(app, run.block()));
        }
        let transcript = &mut app.conversation.transcript;
        let read = turn.run.as_deref().is_some_and(|run| {
            transcript.replay_recorded(turn.said.clone(), turn.answer.clone(), run, &saved.recorded)
        });
        if !read {
            transcript.replay_saved(turn.said, turn.answer);
        }
        // Reads fold as they did live (§9.6), before the next turn begins.
        let pending = transcript.take_pending();
        let blocks = transcript.fold_settle(pending);
        let ids: Vec<u64> = blocks.into_iter().map(|block| take(app, block)).collect();
        first = first.or(lead.first().copied()).or(ids.first().copied());
        let folds = &mut app.conversation.folds;
        if !shown {
            folds.hide(lead);
            folds.hide(ids);
            continue;
        }
        let head = lead.first().or(ids.first()).copied();
        if at == shown_from && at > 0 {
            if let Some(head) = head {
                folds.put_before(head, FoldRow::Earlier(at));
            }
        }
        fold_turn(app, &ids, at + 1 == count, &mut last_saved);
    }
    let folds = &mut app.conversation.folds;
    folds.unprinted = match (folds.unprinted, first) {
        (Some(was), Some(now)) => Some(was.min(now)),
        (was, now) => was.or(now),
    };
}

/// Fold the turn read back last, whose cells are `ids`: its work is one row
/// when the rule folds it, and its footer then leaves the work's facts to
/// that row. Over a run of turns saved without a record, the notice that
/// says so.
fn fold_turn(app: &mut App, ids: &[u64], last: bool, last_saved: &mut bool) {
    let transcript = &app.conversation.transcript;
    let Some(view) = transcript
        .turn_count()
        .checked_sub(1)
        .and_then(|turn| transcript.turn_view(turn))
    else {
        return;
    };
    // The turn's cells are its view's blocks, one for one; anything else
    // (a turn past the reducer's cap) prints as it is.
    if view.blocks.len() != ids.len() {
        return;
    }
    let saved = view.saved;
    let unrecorded = saved && !*last_saved;
    *last_saved = saved;
    let end = work_end(&view.blocks[..view.body.min(view.blocks.len())]);
    let start = work_start(&view.blocks).min(end);
    let rows = view.blocks[start..end]
        .iter()
        .filter(|block| !prints_nothing(block))
        .count();
    let fold = folds_work(view.done, view.problem.is_some(), last, rows);
    let facts = view.work_facts();
    let footer = view
        .blocks
        .iter()
        .position(|block| matches!(block, TurnBlock::Stats { .. }));
    let folds = &mut app.conversation.folds;
    if unrecorded {
        if let Some(head) = ids.first() {
            folds.put_before(*head, FoldRow::Unrecorded);
        }
    }
    if !fold {
        return;
    }
    folds.put_before(ids[start], FoldRow::Work(facts));
    folds.hide(ids[start..end].iter().copied());
    // The work row says the steps and lines; the footer keeps to its time
    // and tokens, as the app's does under its work row.
    if let Some(cell) = footer.and_then(|at| {
        app.conversation
            .transcript
            .transcript_cells
            .iter_mut()
            .rev()
            .find(|cell| cell.id == ids[at])
    }) {
        if let TurnBlock::Stats { work, .. } = &mut cell.block {
            *work = Tally::default();
        }
    }
}

#[cfg(test)]
mod tests;
