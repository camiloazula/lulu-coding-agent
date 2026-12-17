//! A turn's trace kept on disk (`docs/design/sessions.md`, "What a turn did
//! is kept beside the transcript"): what [`Transcript::trace`] needs to draw
//! a turn again as it ran, written as one line of the session's trace record
//! when the turn ends ([`RecordWriter`]), and read back into the
//! reducer when the session is opened ([`Transcript::replay_recorded`]).
//!
//! The record is the reducer's own state at the turn's end, not the events
//! that led to it: the blocks (bounded) and the trace's log, times in
//! milliseconds from the turn's start. Read back, it is the state a live
//! turn ends in, so every reader (the turns, the trace, the walk, a step's
//! page) is the live one. What the record does not keep by design is
//! marked, and a page says `not kept` there ([`NotKept`]):
//!
//! - your message and the answer of a turn that answered are the
//!   transcript's, never written twice;
//! - text, a thought and a rejected draft keep their first lines; those a
//!   request whose stream broke during a call wrote keep their last too
//!   ([`BodyTail`]), since the end of what it wrote is what says whether it was
//!   whole;
//! - a call's arguments are kept up to [`ARGS_BYTES`](super::ARGS_BYTES),
//!   its result as its envelope with each text cut to its first lines (its
//!   size, status and exit code read the same) and an edit's file before and
//!   after dropped (its line counts are kept), with the path of its spill
//!   when it has one;
//! - what a request was sent is kept by version, each text once a record
//!   ([`TraceEntry::Version`]), a piece past [`PIECE_BYTES`] not kept.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::{Duration, Instant, SystemTime};

use capabilities_core::{TraceEntry, TraceLine};
use serde_json::Value;

use super::record::{AsideLog, ChangeLog, PartKind, PartLog, Placed, TraceLog};
use super::record_body::{
    call_block, call_rec, ends, head, joined, ms, AfterBody, BlockRec, BodyTail, LineCount,
    NotKept, Recorded, Restored, RunRef, StatsRec, TurnBody, PIECE_BYTES, RECORD_SCHEMA,
    SHRINK_STAGES, TURN_MAX_BYTES,
};
use super::sent_store::Kept;
use super::{steps_of, CallRef, NodeId, StepRef};
use crate::conversation::sent::Version;
use crate::turn::turns::TurnMark;
use crate::turn::{Block, Tally, Transcript, TurnView, UserMessage};

/// The blocks (by place in `blocks`) that a request whose stream broke
/// during a call wrote: a text, a thought or a rejected draft the log's
/// parts of that request pair with, kind by kind, as
/// [`Transcript::request_text`] pairs them. Where the parts and the blocks
/// do not count the same, none: a record keeps less, never the wrong block's
/// tail.
fn broken_blocks(blocks: &[&Block], log: &TraceLog) -> HashSet<usize> {
    let broken: HashSet<u32> = log
        .requests
        .iter()
        .filter(|request| request.broke.is_some())
        .map(|request| request.n)
        .collect();
    let mut found = HashSet::new();
    if broken.is_empty() {
        return found;
    }
    for kind in 0..3 {
        let of_kind = |part: &PartLog| {
            matches!(
                (kind, &part.kind),
                (0, PartKind::Text) | (1, PartKind::Thinking) | (2, PartKind::Draft { .. })
            )
        };
        let mut groups: Vec<Vec<&PartLog>> = Vec::new();
        for part in log.parts.iter().filter(|part| of_kind(part)) {
            match groups.last_mut() {
                Some(group) if part.continues => group.push(part),
                _ => groups.push(vec![part]),
            }
        }
        groups.retain(|group| group.iter().any(|part| part.shown));
        let places: Vec<usize> = blocks
            .iter()
            .enumerate()
            .filter(|(_, block)| match (kind, block) {
                (0, Block::Text { text })
                | (1, Block::Thinking { text, .. })
                | (2, Block::RejectedDraft { text, .. }) => !text.trim().is_empty(),
                _ => false,
            })
            .map(|(at, _)| at)
            .collect();
        if groups.len() != places.len() {
            continue;
        }
        for (group, at) in groups.iter().zip(places) {
            if group
                .iter()
                .any(|part| part.request.is_some_and(|n| broken.contains(&n)))
            {
                found.insert(at);
            }
        }
    }
    found
}

/// The path a spilled result names, when it does: a word of it the session
/// layout says is one of its spills (`is_spill`).
pub(super) fn spill_of(result: &str, is_spill: &dyn Fn(&str) -> bool) -> Option<String> {
    result
        .split(|ch: char| ch.is_whitespace() || matches!(ch, '"' | '\'' | '`' | '(' | ')' | ','))
        .map(|token| token.trim_end_matches(['.', ';', ':']))
        .find(|token| is_spill(token))
        .map(str::to_string)
}

/// `head`, the first lines the reducer kept of a text, redacted; cut at the
/// reducer's bound (512 bytes), its last word goes too, since the cut may
/// have split a secret the redaction could not see whole.
fn scrub_head(head: &mut String) {
    const REDUCERS_CUT: usize = 500;
    redaction::scrub_text(head);
    if head.len() >= REDUCERS_CUT {
        let end = head.trim_end().rfind(char::is_whitespace).unwrap_or(0);
        head.truncate(end);
    }
}

fn ms_since_epoch(wall: SystemTime) -> u64 {
    wall.duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |since| {
            u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
        })
}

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

/// What a session's trace record is told, turn by turn: the lines of each
/// turn that ends and of what happens after it. The one writer the session
/// layer's recorder and a scripted session ([`Recorded::of`]) share. Every
/// version a turn refers to is offered with it; the record writes each once
/// (memory leaves out one it holds, so one a trim let go comes back).
#[derive(Debug, Default)]
pub struct RecordWriter {
    /// Each turn's run and lowest node id, once it is written.
    runs: Vec<Option<(String, u64)>>,
    /// The last turn written, and how many of the changes and asides placed
    /// after it the record holds.
    told: Option<(usize, (usize, usize))>,
    /// The last turn the record held before this launch wrote any: what
    /// happens before this launch's first turn is placed after it.
    before: Option<(String, u64, u64)>,
    known: bool,
    /// Where the session's spills are, to name a result's.
    layout: Option<capabilities_core::SessionLayout>,
}

impl RecordWriter {
    /// A writer for a session whose spills are laid out as `layout`.
    #[must_use]
    pub fn new(layout: Option<capabilities_core::SessionLayout>) -> Self {
        Self {
            layout,
            ..Self::default()
        }
    }

    /// Whether it was told what the record already holds ([`Self::know`]).
    #[must_use]
    pub fn knows(&self) -> bool {
        self.known
    }

    /// What the record already holds: its last turn.
    pub fn know(&mut self, read: &Recorded) {
        self.before = read.last_turn();
        self.known = true;
    }

    /// Whether a turn has been written, so what happens now is after it.
    #[must_use]
    pub fn has_written(&self) -> bool {
        self.told.is_some()
    }

    /// The lines for turn `turn` of `transcript`, which ended, as run `run`:
    /// what came before it in this launch (placed after the record's last
    /// turn), what came after the turn before, the versions it refers to,
    /// and the turn.
    pub fn turn_lines(
        &mut self,
        transcript: &Transcript,
        turn: usize,
        run: &str,
    ) -> Vec<TraceLine> {
        let mut lines = Vec::new();
        let before = self.before.take();
        let moved = before
            .as_ref()
            .and_then(|last| record_before(transcript, turn, last));
        let before_moved = moved.is_some();
        lines.extend(moved);
        lines.extend(self.after_lines(transcript));
        let runs = self.runs.clone();
        let layout = self.layout.clone();
        let is_spill = |word: &str| {
            layout
                .as_ref()
                .is_some_and(|layout| layout.is_spill_path(word))
        };
        let Some((line, refs, base)) = record_turn(
            transcript,
            turn,
            run,
            &|at| runs.get(at).cloned().flatten(),
            &is_spill,
            before_moved,
        ) else {
            return lines;
        };
        lines.extend(
            refs.into_iter()
                .map(|version| version_line(transcript, version)),
        );
        lines.push(line);
        if self.runs.len() <= turn {
            self.runs.resize(turn + 1, None);
        }
        self.runs[turn] = Some((run.to_string(), base));
        self.told = Some((turn, (0, 0)));
        lines
    }

    /// What happened after the last turn written that the record was not
    /// told yet, as its line; nothing when nothing did.
    pub fn after_lines(&mut self, transcript: &Transcript) -> Vec<TraceLine> {
        let Some((last, told)) = self.told else {
            return Vec::new();
        };
        let Some((run, _)) = self.runs.get(last).cloned().flatten() else {
            return Vec::new();
        };
        match record_after(transcript, last, &run, told) {
            Some((line, now)) => {
                self.told = Some((last, now));
                vec![line]
            }
            None => Vec::new(),
        }
    }
}

/// The record of turn `turn` (from 0), which ended, as the line a
/// session's trace record keeps for run `run`, and the versions it
/// refers to. `runs` names the turns of this conversation already
/// recorded (their run and lowest node id), which a request's origins
/// may point at; `is_spill` says which word of a result is the path of
/// its spill (the session layout's). `None` for a turn that has not
/// ended. A turn whose line would be past [`TURN_MAX_BYTES`] keeps less
/// ([`TurnBody::shrink`]), and its pages say what was not kept.
fn record_turn(
    transcript: &Transcript,
    turn: usize,
    run: &str,
    runs: &impl Fn(usize) -> Option<(String, u64)>,
    is_spill: &dyn Fn(&str) -> bool,
    before_moved: bool,
) -> Option<(TraceLine, Vec<Version>, u64)> {
    let mark = transcript.marks.get(turn)?;
    let ended = mark.ended?;
    let view = transcript.turn_view(turn)?;
    let base = mark.log.own_ids().into_iter().map(|id| id.0).min()?;
    let blocks = block_recs(&view, &mark.log, is_spill);
    let (mut log, runs_named) = saved_log(mark, turn, run, base, runs, before_moved);
    let counts = line_counts_of(transcript, turn);
    let elapsed_ms = ms(mark.began, ended);
    let stats = unfooted_stats(&blocks, &mark.log, elapsed_ms);
    if log.totals.is_none() {
        log.totals = Some(mark.log.tokens());
    }
    let body = TurnBody {
        schema: RECORD_SCHEMA,
        wall_ms: ms_since_epoch(mark.wall),
        elapsed_ms,
        message: mark.message.is_some(),
        runs: runs_named,
        blocks,
        body: Some(view.body).filter(|body| *body < view.blocks.len()),
        log,
        counts,
        stats,
    };
    let (line, refs) = turn_line(body, run)?;
    Some((line, refs, base))
}

/// The blocks of `view` as the record keeps them: the answer by reference
/// when it is the one text after the work, the rest bounded, a block `log`
/// says a broken stream wrote with its last lines too.
fn block_recs(
    view: &TurnView<'_>,
    log: &TraceLog,
    is_spill: &dyn Fn(&str) -> bool,
) -> Vec<BlockRec> {
    let answered = view.done && view.problem.is_none();
    // Where the answer begins: the one rule of the turn's work.
    let last_step = view.blocks.len() - view.after_work().len();
    let answer_texts = view.blocks[last_step..]
        .iter()
        .filter(|block| matches!(block, Block::Text { .. }))
        .count();
    let by_reference = answered && answer_texts == 1;
    let tailed = broken_blocks(&view.blocks, log);
    view.blocks
        .iter()
        .enumerate()
        .map(|(at, block)| match block {
            Block::UserBar { verb_len, .. } => BlockRec::You {
                verb_len: *verb_len,
            },
            Block::Text { .. } if by_reference && at >= last_step => BlockRec::Answer,
            Block::Text { text } => {
                let (text, cut, tail) = ends(text, tailed.contains(&at));
                BlockRec::Text { text, cut, tail }
            }
            Block::Thinking { text, elapsed_ms } => {
                let (text, cut, tail) = ends(text, tailed.contains(&at));
                BlockRec::Thinking {
                    text,
                    cut,
                    tail,
                    elapsed_ms: *elapsed_ms,
                }
            }
            Block::RejectedDraft {
                text,
                capability,
                reason,
                continues,
            } => {
                let (text, cut, tail) = ends(text, tailed.contains(&at));
                BlockRec::Draft {
                    text,
                    cut,
                    tail,
                    capability: capability.clone(),
                    reason: head(reason).0,
                    continues: *continues,
                }
            }
            Block::ToolCall { .. } => call_rec(block, is_spill)
                .map_or(BlockRec::AgentGone, |call| BlockRec::Call(Box::new(call))),
            Block::Steps { steps } => BlockRec::Steps {
                steps: steps
                    .iter()
                    .filter_map(|step| call_rec(step, is_spill))
                    .collect(),
            },
            // What the work came to is read again from the turn's own
            // blocks when it is read back.
            Block::Stats {
                in_tok,
                out_tok,
                elapsed_ms,
                ..
            } => BlockRec::Stats {
                in_tok: *in_tok,
                out_tok: *out_tok,
                elapsed_ms: *elapsed_ms,
            },
            Block::Cancelled { elapsed_ms } => BlockRec::Cancelled {
                elapsed_ms: *elapsed_ms,
            },
            Block::Incomplete { ending } => BlockRec::Incomplete {
                ending: ending.clone(),
            },
            Block::Failed { failure, message } => BlockRec::Failed {
                failure: *failure,
                message: head(message).0,
            },
            Block::AgentGone => BlockRec::AgentGone,
            Block::System { text } => BlockRec::System { text: head(text).0 },
            Block::Error { text } => BlockRec::Error { text: head(text).0 },
        })
        .collect()
}

/// `mark`'s log in milliseconds from the turn's start, its requests'
/// origins named by run (turn `turn` is run `run`, whose lowest id is
/// `base`; `runs` names the others), what came before it left out when it
/// was `before_moved`, and its heads scrubbed; with the runs it names.
fn saved_log(
    mark: &TurnMark,
    turn: usize,
    run: &str,
    base: u64,
    runs: &impl Fn(usize) -> Option<(String, u64)>,
    before_moved: bool,
) -> (TraceLog<u64>, Vec<RunRef>) {
    // What a request was sent, and where it was first sent as it is:
    // a turn by its place among the turns the record names.
    let table = RefCell::new(vec![RunRef {
        run: run.to_string(),
        base,
    }]);
    let index_of = |at: Option<usize>| -> Option<usize> {
        let at = at?;
        let (run, base) = if at == turn {
            (table.borrow()[0].run.clone(), base)
        } else {
            runs(at)?
        };
        let mut table = table.borrow_mut();
        Some(
            table
                .iter()
                .position(|known| known.run == run)
                .unwrap_or_else(|| {
                    table.push(RunRef { run, base });
                    table.len() - 1
                }),
        )
    };
    let mut log = mark.log.timed(|at| ms(mark.began, at));
    log.renumber(&|id| id, &|_, id| Some(id), &index_of);
    // What happened before it, written as the last saved turn's.
    if before_moved {
        log.changes.retain(|change| change.placed != Placed::Before);
        log.asides.retain(|aside| aside.placed != Placed::Before);
    }
    // The first lines the reducer kept of a reply or a part, redacted;
    // one it cut at its bound loses its last word, which the cut may have
    // split.
    for head in log
        .requests
        .iter_mut()
        .map(|request| &mut request.head)
        .chain(log.parts.iter_mut().map(|part| &mut part.head))
    {
        scrub_head(head);
    }
    (log, table.into_inner())
}

/// The line counts of turn `turn`'s calls, by call and by nth.
fn line_counts_of(transcript: &Transcript, turn: usize) -> Vec<LineCount> {
    let mut counts: Vec<LineCount> = transcript
        .line_counts
        .lock()
        .map(|counts| {
            counts
                .iter()
                .filter(|(call, _)| call.turn == turn)
                .map(|(call, lines)| LineCount {
                    call: call.id.clone(),
                    nth: call.nth,
                    lines: *lines,
                })
                .collect()
        })
        .unwrap_or_default();
    counts.sort_by(|first, second| (&first.call, first.nth).cmp(&(&second.call, second.nth)));
    counts
}

/// What the turn spent, for a turn whose `blocks` have no footer.
fn unfooted_stats(blocks: &[BlockRec], log: &TraceLog, elapsed_ms: u64) -> Option<StatsRec> {
    // A turn that failed, was cancelled or ended incomplete has no `Done`,
    // so no footer and no totals: its requests' tokens are what it spent,
    // and the record says so (a failed turn can be the one that spent
    // millions).
    let footed = blocks
        .iter()
        .any(|block| matches!(block, BlockRec::Stats { .. }));
    (!footed).then(|| {
        let (in_tok, out_tok) = log.tokens();
        StatsRec {
            in_tok,
            out_tok,
            unreported: log.unreported(),
            elapsed_ms,
        }
    })
}

/// `body` as the line of run `run`, shrunk until it fits, and the versions
/// it refers to.
fn turn_line(mut body: TurnBody, run: &str) -> Option<(TraceLine, Vec<Version>)> {
    let mut value = serde_json::to_value(&body).ok()?;
    for stage in 0..SHRINK_STAGES {
        if value.to_string().len() <= TURN_MAX_BYTES {
            break;
        }
        body.shrink(stage);
        value = serde_json::to_value(&body).ok()?;
    }
    let refs = body.refs();
    let line = TraceLine::new(TraceEntry::Turn {
        run: run.to_string(),
        refs: refs.iter().map(ToString::to_string).collect(),
        body: value,
    });
    Some((line, refs))
}

/// What happened after turn `turn` ended that the record has not been
/// told (beyond the first `changes` changes and `asides` asides placed
/// after it), as a line of run `run`; with how many of each it has been
/// told now. `None` when nothing new happened.
fn record_after(
    transcript: &Transcript,
    turn: usize,
    run: &str,
    told: (usize, usize),
) -> Option<(TraceLine, (usize, usize))> {
    let mark = transcript.marks.get(turn)?;
    let log = mark.log.timed(|at| ms(mark.began, at));
    let changes: Vec<_> = log
        .changes
        .into_iter()
        .filter(|change| change.placed == Placed::After)
        .collect();
    let asides: Vec<_> = log
        .asides
        .into_iter()
        .filter(|aside| aside.placed == Placed::After)
        .collect();
    let now = (changes.len(), asides.len());
    if now.0 <= told.0 && now.1 <= told.1 {
        return None;
    }
    let body = AfterBody {
        schema: RECORD_SCHEMA,
        foreign: false,
        changes: changes.into_iter().skip(told.0).collect(),
        asides: asides.into_iter().skip(told.1).collect(),
        unplaced: log.unplaced,
    };
    let line = TraceLine::new(TraceEntry::After {
        run: run.to_string(),
        body: serde_json::to_value(&body).ok()?,
    });
    Some((line, now))
}

/// What happened before turn `turn` began that belongs after the turn
/// a record already holds (`last`: its run, when it began by the wall
/// clock and how long it ran), as a line of that run, its ids marked as
/// another launch's; the turn's own line then leaves it out
/// ([`record_turn`]'s `before_moved`): a session read back takes
/// no turn before this one, so what happened before it is placed after
/// the last turn it saved.
fn record_before(
    transcript: &Transcript,
    turn: usize,
    last: &(String, u64, u64),
) -> Option<TraceLine> {
    let origin = transcript.clock.wall_at(transcript.marks.get(turn)?.began);
    let mark = transcript.marks.get(turn)?;
    let began = mark.began;
    let (run, wall_ms, elapsed_ms) = last;
    // When something happened, from the start of the turn it follows.
    let since = |at: Instant| {
        let wall = origin
            .checked_sub(began.saturating_duration_since(at))
            .unwrap_or(origin);
        ms_since_epoch(wall)
            .saturating_sub(*wall_ms)
            .max(*elapsed_ms)
    };
    let before = |placed: Placed| placed == Placed::Before;
    let changes: Vec<ChangeLog<u64>> = mark
        .log
        .changes
        .iter()
        .filter(|change| before(change.placed))
        .map(|change| ChangeLog {
            id: change.id,
            change: change.change.clone(),
            at: since(change.at),
            placed: Placed::After,
        })
        .collect();
    let asides: Vec<AsideLog<u64>> = mark
        .log
        .asides
        .iter()
        .filter(|aside| before(aside.placed))
        .map(|aside| AsideLog {
            id: aside.id,
            kind: aside.kind,
            label: aside.label.clone(),
            request: aside.request,
            began: since(aside.began),
            ended: aside.ended.map(since),
            compacting: aside.compacting,
            context: aside.context.clone(),
            on: aside.on,
            placed: Placed::After,
        })
        .collect();
    if changes.is_empty() && asides.is_empty() {
        return None;
    }
    let body = AfterBody {
        schema: RECORD_SCHEMA,
        foreign: true,
        changes,
        asides,
        unplaced: BTreeMap::new(),
    };
    Some(TraceLine::new(TraceEntry::After {
        run: run.clone(),
        body: serde_json::to_value(&body).ok()?,
    }))
}

/// What `version` is, as a version line of a trace record: not kept
/// (`null`) past [`PIECE_BYTES`], or when the reducer let it go, and a
/// page says so.
fn version_line(transcript: &Transcript, version: Version) -> TraceLine {
    let body = transcript
        .sent
        .piece(version)
        .as_ref()
        .and_then(|kept| serde_json::to_value(kept).ok())
        .filter(|body| body.to_string().len() <= PIECE_BYTES)
        .unwrap_or(Value::Null);
    TraceLine::new(TraceEntry::Version {
        key: version.to_string(),
        body,
    })
}
