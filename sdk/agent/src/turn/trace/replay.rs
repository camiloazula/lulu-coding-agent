//! A saved turn read back into the reducer when the session is opened
//! ([`Transcript::replay_recorded`]): its blocks and its trace as they were
//! when it ended, its node ids moved past the conversation's, and the
//! turns read back so far ([`ReplayedTurns`]), so a later turn's record that
//! refers to one finds it. What the record holds is `record_body.rs`'s;
//! what writes it is the writer's (`saved.rs`).

use std::collections::HashMap;
use std::time::{Duration, Instant, SystemTime};

use super::record_body::{
    call_block, joined, AfterBody, BlockRec, BodyTail, NotKept, Recorded, Restored, TurnBody,
    RECORD_SCHEMA,
};
use super::sent_store::Kept;
use super::{steps_of, CallRef, NodeId, StepRef};
use crate::conversation::sent::Version;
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
    #[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
    pub fn replay_recorded(
        &mut self,
        message: String,
        answer: String,
        run: &str,
        record: &Recorded,
    ) -> bool {
        let Some((refs, body)) = record.turns.get(run) else {
            return false;
        };
        let Ok(body) = serde_json::from_value::<TurnBody>(body.clone()) else {
            tracing::warn!(%run, "a turn of the trace record does not read; shown as saved");
            return false;
        };
        if body.schema != RECORD_SCHEMA || body.runs.first().is_none_or(|first| first.run != run) {
            return false;
        }
        let mut log = body.log;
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
        // Its node ids: as many as it gave out, after every id given now. A
        // record whose ids do not hold together (a corrupted file) is a turn
        // with no record.
        let own = log.own_ids();
        let old_base = body.runs[0].base;
        let Some(max) = own.iter().map(|id| id.0).max() else {
            return false;
        };
        // A turn gives out a few ids an event; one that would need more than
        // this many is not one a turn wrote.
        const SPAN: u64 = 1 << 24;
        if own.iter().any(|id| id.0 < old_base) || max - old_base > SPAN {
            return false;
        }
        // The gaps between turns' ids stay as they were, so a session read
        // back in order gives its nodes the ids they had.
        let shift = self
            .replayed
            .last()
            .map(|last| i128::from(last.new_base) - i128::from(last.old_base));
        let fresh = self.book.node_ids.checked_add(1);
        let new_base = shift
            .and_then(|shift| u64::try_from(i128::from(old_base) + shift).ok())
            .filter(|base| *base > self.book.node_ids)
            .or(fresh);
        let foreign_ids = foreign
            .iter()
            .map(|after| after.changes.len() + after.asides.len())
            .sum::<usize>();
        let Some(top) = new_base
            .and_then(|base| base.checked_add(max - old_base))
            .and_then(|top| top.checked_add(u64::try_from(foreign_ids).ok()?))
        else {
            return false;
        };
        let new_base = top - (max - old_base) - u64::try_from(foreign_ids).unwrap_or(0);
        self.book.node_ids = top - u64::try_from(foreign_ids).unwrap_or(0);
        let turn = self.marks.len();
        self.replayed.insert(
            run.to_string(),
            Restored {
                turn,
                old_base,
                new_base,
            },
        );
        let replayed = &self.replayed;
        let runs = &body.runs;
        let moved =
            |at: Option<usize>| -> Option<Restored> { replayed.of_run(&runs.get(at?)?.run) };
        let turn_of = |at: Option<usize>| moved(at).map(|to| to.turn);
        let sent_node = |at: Option<usize>, id: NodeId| {
            let to = moved(at)?;
            let base = runs.get(at?)?.base;
            Some(NodeId(to.new_base.checked_add(id.0.checked_sub(base)?)?))
        };
        let own_node = |id: NodeId| NodeId(new_base + (id.0 - old_base));
        log.renumber(&own_node, &sent_node, &turn_of);
        // What happened before a resumed session's first turn, placed after
        // this one: its ids were another launch's, so it takes new ones.
        for after in foreign {
            for mut change in after.changes {
                self.book.node_ids += 1;
                change.id = NodeId(self.book.node_ids);
                log.changes.push(change);
            }
            for mut aside in after.asides {
                self.book.node_ids += 1;
                aside.id = NodeId(self.book.node_ids);
                aside.on = None;
                log.asides.push(aside);
            }
        }
        // Its times, from now on the reducer's clock.
        let began = self.clock.now();
        let log = log.timed(|at| began + Duration::from_millis(at));
        // What its requests were sent, for their pages.
        for key in refs {
            let (Some(version), Some(body)) = (Version::parse(key), record.versions.get(key))
            else {
                continue;
            };
            if let Ok(kept) = serde_json::from_value::<Kept>(body.clone()) {
                self.sent.keep(version, kept);
            }
        }
        self.sent.start_over();
        // Its blocks, your message and the answer the transcript's.
        let start = self.stream_len();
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
        for rec in body.blocks {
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
                    elapsed_ms,
                } => Block::Thinking {
                    text: text(block_text, tail, block_cut, at, &mut cut),
                    elapsed_ms,
                },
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
        // What a page says was not kept, by the step it opens.
        let mut not_kept: HashMap<StepRef, NotKept> = cut
            .into_iter()
            .map(|(at, kept)| (StepRef::Block { turn, at }, kept))
            .collect();
        let mut calls = calls.into_iter();
        for (_, step, _) in steps_of(turn, &blocks) {
            if let StepRef::Call(_) = step {
                if let Some(kept) = calls.next().filter(|kept| *kept != NotKept::default()) {
                    not_kept.insert(step, kept);
                }
            }
        }
        if let Ok(mut counts) = self.line_counts.lock() {
            for count in body.counts {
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
        self.active_block = None;
        self.book.active_part = None;
        let mut log = log;
        if turn == 0 {
            if let Some(early) = self.early.take() {
                log.take_early(early);
            }
        }
        let message = blocks.iter().find_map(|block| match block {
            Block::UserBar { text, .. } => Some(text.clone()),
            _ => None,
        });
        let after_end = body.body.map_or(0, |own| blocks.len().saturating_sub(own));
        let first = self.pending_blocks.len();
        self.pending_blocks.extend(blocks);
        let closed_at = Some(self.stream_len().saturating_sub(after_end));
        self.marks.push(TurnMark {
            start,
            message: message.filter(|_| body.message),
            began,
            ended: Some(began + Duration::from_millis(body.elapsed_ms)),
            closed_at,
            saved: false,
            wall: SystemTime::UNIX_EPOCH + Duration::from_millis(body.wall_ms),
            log,
            not_kept,
        });
        self.live.streaming = false;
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
        true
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
