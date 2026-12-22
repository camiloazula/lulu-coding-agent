//! A saved turn read back into the reducer when the session is opened
//! ([`Transcript::replay_recorded`]): its blocks and its trace as they were
//! when it ended, its node ids moved past the conversation's, and the
//! turns read back so far ([`ReplayedTurns`]), so a later turn's record that
//! refers to one finds it. What the record holds is `record_body.rs`'s;
//! what writes it is the writer's (`saved.rs`).

use std::collections::HashMap;
use std::time::{Duration, Instant, SystemTime};

use super::record::TraceLog;
use super::record_body::{
    call_block, joined, thought_in, AfterBody, BlockRec, BodyTail, LineCount, NotKept, Recorded,
    Restored, RunRef, TurnBody, RECORD_SCHEMA,
};
use super::sent_ledger::SentLedger;
use super::sent_store::Kept;
use super::{steps_of, CallRef, NodeId, StepRef};
use crate::conversation::sent::Version;
use crate::turn::transcript::LineCounts;
use crate::turn::turns::TurnMark;
use crate::turn::{Block, Tally, Transcript, UserMessage};

impl Transcript {
    /// Put one turn of a saved session into the conversation from its
    /// record (`record`, the turn of run `run`): its blocks and its trace as
    /// they were when it ended, with real times of day, your message and the
    /// answer (`answer`, for a turn that answered) from the transcript.
    /// `false`, and nothing put, when the record holds no readable turn of
    /// `run`: the caller replays it as your message and the answer
    /// ([`Self::replay_saved`]).
    pub fn replay_recorded(
        &mut self,
        message: String,
        answer: String,
        run: &str,
        record: &Recorded,
    ) -> bool {
        let Some((refs, body)) = read_turn(record, run) else {
            return false;
        };
        let mut log = body.log;
        let foreign = entries_after(&mut log, record, run);
        let old_base = body.runs[0].base;
        let Some((new_base, node_ids)) =
            new_ids(&log, old_base, &foreign, &self.replayed, self.book.node_ids)
        else {
            return false;
        };
        self.book.node_ids = node_ids;
        let turn = self.marks.len();
        self.replayed.insert(
            run.to_string(),
            Restored {
                turn,
                old_base,
                new_base,
            },
        );
        renumber(&mut log, &self.replayed, &body.runs, old_base, new_base);
        take_foreign(&mut log, foreign, &mut self.book.node_ids);
        // Its times, from now on the reducer's clock.
        let began = self.clock.now();
        let log = log.timed(|at| began + Duration::from_millis(at));
        keep_sent(&mut self.sent, refs, record);
        // Its blocks, your message and the answer the transcript's.
        let start = self.stream_len();
        let (blocks, cut, calls) = blocks_of(body.blocks, message, answer, record);
        let not_kept = not_kept_of(turn, cut, calls, &blocks);
        keep_line_counts(&self.line_counts, turn, body.counts);
        let message = blocks.iter().find_map(|block| match block {
            Block::UserBar { text, .. } => Some(text.clone()),
            _ => None,
        });
        let mark = TurnMark {
            start,
            message: message.filter(|_| body.message),
            began,
            ended: Some(began + Duration::from_millis(body.elapsed_ms)),
            closed_at: None,
            saved: false,
            wall: SystemTime::UNIX_EPOCH + Duration::from_millis(body.wall_ms),
            log,
            not_kept,
        };
        let first = self.push_replayed(turn, mark, blocks, body.body);
        self.foot_replayed(turn, first);
        true
    }

    /// Put turn `turn` read back after the stream: `blocks`, of which the
    /// first `own` are the turn's own (`None`: all), and `mark`, closed
    /// where its own blocks end. What came before the conversation's first
    /// turn is its. Where the blocks begin among those waiting.
    fn push_replayed(
        &mut self,
        turn: usize,
        mut mark: TurnMark,
        blocks: Vec<Block>,
        own: Option<usize>,
    ) -> usize {
        self.active_block = None;
        self.book.active_part = None;
        if turn == 0 {
            if let Some(early) = self.early.take() {
                mark.log.take_early(early);
            }
        }
        let after_end = own.map_or(0, |own| blocks.len().saturating_sub(own));
        let first = self.pending_blocks.len();
        self.pending_blocks.extend(blocks);
        mark.closed_at = Some(self.stream_len().saturating_sub(after_end));
        self.marks.push(mark);
        self.live.streaming = false;
        first
    }

    /// Fill the footer of turn `turn` read back, among the blocks waiting
    /// from `first`.
    fn foot_replayed(&mut self, turn: usize, first: usize) {
        // Its footer says what its work came to, as the turn's own blocks
        // count it (the record does not keep it twice).
        let work = self.turn_view(turn).map(|view| Tally {
            steps: view.steps,
            added: view.added,
            removed: view.removed,
        });
        if let Some(Block::Stats { work: footer, .. }) = self.pending_blocks[first..]
            .iter_mut()
            .find(|block| matches!(block, Block::Stats { .. }))
        {
            *footer = work.unwrap_or_default();
        }
    }

    /// Put one turn of a saved session into the conversation, as every
    /// frontend reads one back: from its record (`record`, under the run its
    /// messages carry, `run`) where it has one ([`Self::replay_recorded`]),
    /// else your message and the answer alone ([`Self::replay_saved`]).
    /// `true` when the record told it. The `!cmd` runs saved into the
    /// message are the frontend's to show first: each shows a step its own
    /// way.
    pub fn replay_turn(
        &mut self,
        message: String,
        answer: String,
        run: Option<&str>,
        record: &Recorded,
    ) -> bool {
        let read = run
            .is_some_and(|run| self.replay_recorded(message.clone(), answer.clone(), run, record));
        if !read {
            self.replay_saved(message, answer);
        }
        read
    }

    /// What the record of a turn read back did not keep of `step`, for its
    /// page; `None` for a step whole, or of a turn that ran here.
    #[must_use]
    pub fn not_kept(&self, step: &StepRef) -> Option<&NotKept> {
        let turn = match step {
            StepRef::Call(call) => call.turn,
            StepRef::Block { turn, .. } => *turn,
        };
        self.marks.get(turn)?.not_kept.get(step)
    }

    /// Begin turn `message` for a record that keeps no text of it (the
    /// session layer's: the transcript holds your words).
    pub(crate) fn begin_recorded(&mut self, message: bool, at: Instant) {
        self.begin_at(
            message.then(|| UserMessage {
                text: String::new(),
                verb_len: None,
            }),
            at,
        );
    }
}

/// The body of run `run`'s turn in `record`, with the versions it refers
/// to; `None` when it does not read or is not that run's.
fn read_turn<'r>(record: &'r Recorded, run: &str) -> Option<(&'r Vec<String>, TurnBody)> {
    let (refs, body) = record.turns.get(run)?;
    let Ok(body) = serde_json::from_value::<TurnBody>(body.clone()) else {
        tracing::warn!(%run, "a turn of the trace record does not read; shown as saved");
        return None;
    };
    if body.schema != RECORD_SCHEMA || body.runs.first().is_none_or(|first| first.run != run) {
        return None;
    }
    Some((refs, body))
}

/// Add to `log` what `record` says happened after run `run`'s turn; what
/// came before a resumed session's first turn (another launch's) is given
/// back to be placed after it.
fn entries_after(log: &mut TraceLog<u64>, record: &Recorded, run: &str) -> Vec<AfterBody> {
    let mut foreign = Vec::new();
    for after in record.after.get(run).into_iter().flatten() {
        let Ok(after) = serde_json::from_value::<AfterBody>(after.clone()) else {
            continue;
        };
        if after.schema != RECORD_SCHEMA {
            continue;
        }
        if after.foreign {
            foreign.push(after);
            continue;
        }
        log.changes.extend(after.changes);
        log.asides.extend(after.asides);
        for (what, count) in after.unplaced {
            log.unplaced.insert(what, count);
        }
    }
    foreign
}

/// Where `log`'s ids, whose lowest was `old_base`, begin now (`new_base`),
/// and the last id given out once they and the `foreign` entries' are
/// (`node_ids` is the last before); `None` when they do not hold together.
fn new_ids(
    log: &TraceLog<u64>,
    old_base: u64,
    foreign: &[AfterBody],
    replayed: &ReplayedTurns,
    node_ids: u64,
) -> Option<(u64, u64)> {
    // Its node ids: as many as it gave out, after every id given now. A
    // record whose ids do not hold together (a corrupted file) is a turn
    // with no record.
    let own = log.own_ids();
    let max = own.iter().map(|id| id.0).max()?;
    // A turn gives out a few ids an event; one that would need more than
    // this many is not one a turn wrote.
    const SPAN: u64 = 1 << 24;
    if own.iter().any(|id| id.0 < old_base) || max - old_base > SPAN {
        return None;
    }
    // The gaps between turns' ids stay as they were, so a session read
    // back in order gives its nodes the ids they had.
    let shift = replayed
        .last()
        .map(|last| i128::from(last.new_base) - i128::from(last.old_base));
    let fresh = node_ids.checked_add(1);
    let new_base = shift
        .and_then(|shift| u64::try_from(i128::from(old_base) + shift).ok())
        .filter(|base| *base > node_ids)
        .or(fresh);
    let foreign_ids = foreign
        .iter()
        .map(|after| after.changes.len() + after.asides.len())
        .sum::<usize>();
    let top = new_base
        .and_then(|base| base.checked_add(max - old_base))
        .and_then(|top| top.checked_add(u64::try_from(foreign_ids).ok()?))?;
    let new_base = top - (max - old_base) - u64::try_from(foreign_ids).unwrap_or(0);
    Some((new_base, top - u64::try_from(foreign_ids).unwrap_or(0)))
}

/// `log`'s ids moved from `old_base` to `new_base`, and the turns its
/// requests' origins name (`runs`) to where they were read back.
fn renumber(
    log: &mut TraceLog<u64>,
    replayed: &ReplayedTurns,
    runs: &[RunRef],
    old_base: u64,
    new_base: u64,
) {
    let moved = |at: Option<usize>| -> Option<Restored> { replayed.of_run(&runs.get(at?)?.run) };
    let turn_of = |at: Option<usize>| moved(at).map(|to| to.turn);
    let sent_node = |at: Option<usize>, id: NodeId| {
        let to = moved(at)?;
        let base = runs.get(at?)?.base;
        Some(NodeId(to.new_base.checked_add(id.0.checked_sub(base)?)?))
    };
    let own_node = |id: NodeId| NodeId(new_base + (id.0 - old_base));
    log.renumber(&own_node, &sent_node, &turn_of);
}

/// Add the `foreign` entries to `log` with new ids, after `node_ids`.
fn take_foreign(log: &mut TraceLog<u64>, foreign: Vec<AfterBody>, node_ids: &mut u64) {
    // What happened before a resumed session's first turn, placed after
    // this one: its ids were another launch's, so it takes new ones.
    for after in foreign {
        for mut change in after.changes {
            *node_ids += 1;
            change.id = NodeId(*node_ids);
            log.changes.push(change);
        }
        for mut aside in after.asides {
            *node_ids += 1;
            aside.id = NodeId(*node_ids);
            aside.on = None;
            log.asides.push(aside);
        }
    }
}

/// Keep in `sent` the versions `refs` names that `record` holds.
fn keep_sent(sent: &mut SentLedger, refs: &[String], record: &Recorded) {
    // What its requests were sent, for their pages.
    for key in refs {
        let (Some(version), Some(body)) = (Version::parse(key), record.versions.get(key)) else {
            continue;
        };
        if let Ok(kept) = serde_json::from_value::<Kept>(body.clone()) {
            sent.keep(version, kept);
        }
    }
    sent.start_over();
}

/// The blocks `recs` keep, with your `message` and the `answer`, and the
/// thoughts `record` keeps whole; with the texts that were cut, by place,
/// and what each call did not keep.
fn blocks_of(
    recs: Vec<BlockRec>,
    message: String,
    answer: String,
    record: &Recorded,
) -> (Vec<Block>, Vec<(usize, NotKept)>, Vec<NotKept>) {
    let mut blocks = Vec::new();
    let mut cut: Vec<(usize, NotKept)> = Vec::new();
    let mut calls: Vec<NotKept> = Vec::new();
    let mut answer = Some(answer);
    let text = |text: String,
                tail: Option<BodyTail>,
                was_cut: bool,
                at: usize,
                cut: &mut Vec<(usize, NotKept)>| {
        if was_cut {
            cut.push((
                at,
                NotKept {
                    text: true,
                    ..NotKept::default()
                },
            ));
        }
        joined(text, tail)
    };
    let mut message = Some(message);
    for rec in recs {
        let at = blocks.len();
        let block = match rec {
            BlockRec::You { verb_len } => Block::UserBar {
                text: message.take().unwrap_or_default(),
                verb_len,
            },
            BlockRec::Answer => Block::Text {
                text: answer.take().unwrap_or_default(),
            },
            BlockRec::Text {
                text: block_text,
                cut: block_cut,
                tail,
            } => Block::Text {
                text: text(block_text, tail, block_cut, at, &mut cut),
            },
            BlockRec::Thinking {
                text: block_text,
                cut: block_cut,
                tail,
                whole,
                whole_of,
                elapsed_ms,
            } => {
                let thought = whole
                    .as_deref()
                    .and_then(|key| record.versions.get(key))
                    .and_then(thought_in);
                let text = match thought {
                    // The thought itself, with a line for what its first
                    // bytes left out.
                    Some(thought) => {
                        let left = whole_of.map_or(0, |bytes| bytes.saturating_sub(thought.len()));
                        if left == 0 {
                            thought.to_string()
                        } else {
                            let kept = format!(
                                "{}\n\n{}",
                                thought.trim_end(),
                                crate::present::text_elided(left)
                            );
                            text(kept, None, true, at, &mut cut)
                        }
                    }
                    None => text(block_text, tail, block_cut, at, &mut cut),
                };
                Block::Thinking { text, elapsed_ms }
            }
            BlockRec::Draft {
                text: block_text,
                cut: block_cut,
                tail,
                capability,
                reason,
                continues,
            } => Block::RejectedDraft {
                text: text(block_text, tail, block_cut, at, &mut cut),
                capability,
                reason,
                continues,
            },
            BlockRec::Call(rec) => {
                let (block, not_kept) = call_block(*rec);
                calls.push(not_kept);
                block
            }
            BlockRec::Steps { steps } => Block::Steps {
                steps: steps
                    .into_iter()
                    .map(|rec| {
                        let (block, not_kept) = call_block(rec);
                        calls.push(not_kept);
                        block
                    })
                    .collect(),
            },
            BlockRec::Stats {
                in_tok,
                out_tok,
                elapsed_ms,
            } => Block::Stats {
                in_tok,
                out_tok,
                elapsed_ms,
                work: Tally::default(),
            },
            BlockRec::Cancelled { elapsed_ms } => Block::Cancelled { elapsed_ms },
            BlockRec::Incomplete { ending } => Block::Incomplete { ending },
            BlockRec::Failed { failure, message } => Block::Failed { failure, message },
            BlockRec::AgentGone => Block::AgentGone,
            BlockRec::System { text } => Block::System { text },
            BlockRec::Error { text } => Block::Error { text },
        };
        blocks.push(block);
    }
    (blocks, cut, calls)
}

/// What a page of turn `turn` says was not kept, by the step it opens:
/// the texts `cut`, and the `calls` in the order `blocks` has them.
fn not_kept_of(
    turn: usize,
    cut: Vec<(usize, NotKept)>,
    calls: Vec<NotKept>,
    blocks: &[Block],
) -> HashMap<StepRef, NotKept> {
    // What a page says was not kept, by the step it opens.
    let mut not_kept: HashMap<StepRef, NotKept> = cut
        .into_iter()
        .map(|(at, kept)| (StepRef::Block { turn, at }, kept))
        .collect();
    let mut calls = calls.into_iter();
    for (_, step, _) in steps_of(turn, blocks) {
        if let StepRef::Call(_) = step {
            if let Some(kept) = calls.next().filter(|kept| *kept != NotKept::default()) {
                not_kept.insert(step, kept);
            }
        }
    }
    not_kept
}

/// Keep turn `turn`'s line counts as read back (`counts_read`).
fn keep_line_counts(line_counts: &LineCounts, turn: usize, counts_read: Vec<LineCount>) {
    if let Ok(mut counts) = line_counts.lock() {
        for count in counts_read {
            counts.insert(
                CallRef {
                    turn,
                    id: count.call,
                    nth: count.nth,
                },
                count.lines,
            );
        }
    }
}

/// The turns read back from a saved record, by their run: where each is
/// and how its node ids moved, so a later turn's record that refers to one
/// finds it.
#[derive(Debug, Default)]
pub(in crate::turn) struct ReplayedTurns {
    by_run: HashMap<String, Restored>,
}

impl ReplayedTurns {
    /// The turn read back last.
    fn last(&self) -> Option<&Restored> {
        self.by_run.values().max_by_key(|restored| restored.turn)
    }

    /// Where the turn of run `run` was read back to.
    fn of_run(&self, run: &str) -> Option<Restored> {
        self.by_run.get(run).copied()
    }

    /// The turn of run `run` was read back to `restored`.
    fn insert(&mut self, run: String, restored: Restored) {
        self.by_run.insert(run, restored);
    }

    /// Forget every turn read back.
    pub(in crate::turn) fn clear(&mut self) {
        self.by_run.clear();
    }

    /// Each turn read back, by its run, in no order.
    #[cfg(test)]
    pub(in crate::turn) fn entries(&self) -> impl Iterator<Item = (&String, &Restored)> {
        self.by_run.iter()
    }
}
