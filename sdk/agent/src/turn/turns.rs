//! The transcript as turns (design spec §9.4): the person's message, the
//! steps and text and problems that followed, what a turn that is done says
//! of itself, and where its work ends and its answer begins.
//! [`Transcript::begin`] opens a turn and [`Transcript::finish`] closes it, so
//! nothing downstream decides where a turn starts or what ends it.
//!
//! This is a view over the blocks the transcript holds (the ones a consumer
//! took, the ones waiting, the ones running), in the order they are read.
//! It is for a consumer that keeps what it takes ([`Transcript::mark_taken`]);
//! one that takes blocks away for good (ACP, one-shot) reads the stream.

use std::collections::HashMap;
use std::time::{Instant, SystemTime};

use capabilities_core::ToolIdentity;

use super::trace::TraceLog;
use super::{Block, Phase, Tally, ToolStatus, Transcript, TurnStop, UnfinishedStep, UserMessage};
use crate::present::{self, TurnProblem};

/// Where a turn sits in the stream, and when it began and ended.
#[derive(Debug, Clone)]
pub(super) struct TurnMark {
    /// The stream index of the turn's first block.
    pub(super) start: usize,
    pub(super) message: Option<String>,
    pub(super) began: Instant,
    pub(super) ended: Option<Instant>,
    /// The stream index of the first block that came after the turn ended
    /// (what [`Transcript::finish`] found when it closed it): a block kept
    /// with the turn from there on, your `!cmd` printed once it was over, is
    /// not the turn's own. `None` while the turn runs.
    pub(super) closed_at: Option<usize>,
    /// The turn was replayed from a saved session ([`Transcript::replay_saved`]).
    pub(super) saved: bool,
    /// When it began by the wall clock ([`Transcript::set_clock_origin`]).
    pub(super) wall: SystemTime,
    /// When each of its parts began and ended, for its trace.
    pub(super) log: TraceLog,
    /// What a turn read back from its saved record did not keep, by the
    /// step a page opens ([`Transcript::not_kept`]); empty for any other.
    pub(super) not_kept: HashMap<super::trace::StepRef, super::trace::NotKept>,
}

/// One turn, as the app lists it.
#[derive(Debug)]
pub struct TurnView<'a> {
    /// What the person said to begin it; `None` for a turn nobody asked
    /// for (a `/retry`, a compaction).
    pub message: Option<&'a str>,
    /// Everything the turn holds, in order, the person's message first.
    pub blocks: Vec<&'a Block>,
    /// The turn has ended (`finish`). The last turn of a running
    /// conversation is not.
    pub done: bool,
    /// How many of `blocks` are the turn's own: all of them while it runs,
    /// and once it has ended the ones it held then. What follows (your
    /// `!cmd`, printed once the turn is over) is kept with the turn but is
    /// not part of it: it bounds the work ([`Self::work_blocks`]) and its facts.
    pub body: usize,
    /// How many steps its work ran, those folded into one block included.
    pub steps: usize,
    /// The lines its work's edits and new files added and removed.
    pub added: usize,
    pub removed: usize,
    /// How long it took, once it is done.
    pub elapsed_ms: Option<u64>,
    /// The problem it ended on: a stop, an early end, a failure.
    pub problem: Option<&'a Block>,
    /// It was replayed from a saved session, which keeps your message and the
    /// answer only: no steps, no lines, no time.
    pub saved: bool,
    /// What a turn that ended says in a line: the answer's first sentence, or
    /// the problem's title when it ended in one. A frontend that has no list
    /// of folded turns still words a notification with it.
    pub summary: String,
}

impl Transcript {
    // ------------------------------------------------------------------
    // The turn's edges.

    /// A turn begins, opened by `message` when the person said one: the
    /// request is on its way and the engine reads it first. The turn is what
    /// [`Transcript::turns`] groups from here to [`Transcript::finish`].
    pub fn begin(&mut self, message: Option<UserMessage>) {
        self.begin_at(message, Instant::now());
    }

    /// [`Self::begin`] at `now`.
    pub fn begin_at(&mut self, message: Option<UserMessage>, now: Instant) {
        self.active_block = None;
        self.book.active_part = None;
        // A turn left unfinished ends where this one begins.
        self.close_turn(now);
        let mut log = TraceLog::new(&mut self.book.node_ids);
        // What happened before the first turn sits above its message.
        if self.marks.is_empty() {
            if let Some(early) = self.early.take() {
                log.take_early(early);
            }
        }
        let wall = self.clock.wall_at(now);
        let start = self.stream_len();
        let text = message.as_ref().map(|message| message.text.clone());
        if let Some(UserMessage { text, verb_len }) = message {
            self.pending_blocks.push(Block::UserBar { text, verb_len });
        }
        self.marks.push(TurnMark {
            start,
            message: text,
            began: now,
            ended: None,
            closed_at: None,
            saved: false,
            wall,
            log,
            not_kept: HashMap::new(),
        });
        self.live.streaming = true;
        self.live.began = Some(now);
        self.live.out_tokens = 0;
        self.live.work = Tally::default();
        self.live.phase = Phase::Reading;
        self.live.phase_at = now;
        self.live.started.clear();
        self.live.announced.clear();
        self.live.settled.clear();
        self.live.models_own.clear();
        self.narration_solid = 0;
        // What `/copy` carried on belonged to the last turn.
        self.copy_continues = false;
        // A new turn answers the last one's problem, whatever it was.
        self.live.redo = None;
        self.live.stopped = None;
    }

    /// Put one turn of a saved session that has no record of what it did
    /// into the conversation, settled: your message and its answer, nothing
    /// between (`docs/design/sessions.md`). The turn has no steps, no lines
    /// and no time: it is marked ([`TurnView::saved`]) instead of showing a
    /// count of nothing, and the frontend that opens it says so once over
    /// such turns (`present::UNRECORDED`). A turn with a record is read back
    /// by [`Self::replay_recorded`].
    ///
    /// A saved session's turns open a session that starts over (the run
    /// loads it with nothing sent): the next request is the session's first.
    /// What earlier requests were sent is kept, for the pages of the turns
    /// read back.
    pub fn replay_saved(&mut self, message: String, answer: String) {
        self.sent.start_over();
        let now = self.clock.now();
        self.begin_at(
            Some(UserMessage {
                text: message,
                verb_len: None,
            }),
            now,
        );
        if !answer.trim().is_empty() {
            self.push(Block::Text { text: answer });
        }
        self.finish();
        if let Some(mark) = self.marks.last_mut() {
            mark.saved = true;
        }
    }

    /// The turn is over: steps still running (the turn ended before their
    /// end came) settle as stopped, so none is ever left running, and the
    /// live state is at rest.
    pub fn finish(&mut self) {
        self.settle_running_steps(UnfinishedStep::Stopped);
        let now = self.clock.now();
        self.book.active_part = None;
        self.close_turn(now);
        self.live.streaming = false;
        self.live.phase = Phase::default();
        self.live.started.clear();
        self.live.announced.clear();
        self.live.settled.clear();
        self.live.models_own.clear();
        self.live.began = None;
    }

    /// The last turn, if it still runs, ends at `now`, and so does what the
    /// stream holds of it.
    fn close_turn(&mut self, now: Instant) {
        let at = self.stream_len();
        if let Some(mark) = self.marks.last_mut().filter(|mark| mark.ended.is_none()) {
            mark.log.close(now);
            mark.ended = Some(now);
            mark.closed_at = Some(at);
        }
    }

    /// The agent task exited without a terminal event: the steps still running
    /// stop, and the agent being gone is the turn's last block. A frontend
    /// shows one typed failure instead of an endless wait.
    pub fn agent_gone(&mut self) {
        self.settle_running_steps(UnfinishedStep::Stopped);
        self.flush_active();
        self.live.redo = None;
        self.pending_blocks.push(Block::AgentGone);
        self.finish();
        self.live.stopped = Some(TurnStop::Failed);
    }

    /// The agent went away and the consumer holds the answer back until it is
    /// judged (ACP, one-shot): the steps stop, and they are all the turn
    /// leaves to say. Text that may yet have been a rejected draft, and the
    /// thoughts and notices behind it, are never sent: the agent will not
    /// judge them. (A frontend that already shows its text calls
    /// [`Self::agent_gone`] and keeps it.)
    pub fn abandon(&mut self) -> Vec<Block> {
        self.settle_running_steps(UnfinishedStep::Stopped);
        self.finish();
        let steps = self.take_steps();
        self.active_block = None;
        self.pending_blocks.clear();
        steps
    }

    /// Forget the whole conversation: a new session. What its requests were
    /// sent goes too: the run starts the new session with nothing sent
    /// either, so its first request is the conversation's first again.
    pub fn clear(&mut self) {
        self.dropped = 0;
        // The session followed stays: a `/clear` keeps its id, and a
        // frontend that starts another says so ([`Self::follow`]).
        self.early = None;
        self.book.window_runs.clear();
        self.book.window_marked.clear();
        self.restored.clear();
        self.sent = super::trace::SentLedger::default();
        self.marks.clear();
        self.pending_blocks.clear();
        self.transcript_cells.clear();
        self.active_block = None;
        self.held_steps.clear();
        self.running_steps.clear();
        self.live.redo = None;
        self.live.thinking_began = None;
        self.live.stopped = None;
        self.book.active_part = None;
        if let Ok(mut counts) = self.line_counts.lock() {
            counts.clear();
        }
        self.clear_reply();
    }

    /// The index in the stream of the next block to arrive: blocks taken and
    /// dropped past the cap, kept, held, waiting, running and streaming.
    pub(super) fn stream_len(&self) -> usize {
        self.dropped
            + self.transcript_cells.len()
            + self.held_steps.len()
            + self.pending_blocks.len()
            + self.running_steps.len()
            + usize::from(self.active_block.is_some())
    }

    /// The conversation's turns, oldest first. Blocks pushed between turns
    /// (a command's output) belong to the turn before them.
    #[must_use]
    pub fn turns(&self) -> Vec<TurnView<'_>> {
        let stream = self.stream(0);
        (0..self.marks.len())
            .map(|turn| self.view_of(turn, &stream, 0))
            .collect()
    }

    /// How many turns the conversation has: what [`Self::turns`] would
    /// count, without reading them.
    #[must_use]
    pub fn turn_count(&self) -> usize {
        self.marks.len()
    }

    /// Turn `turn` (from 0) alone, as [`Self::turns`] reads it, without
    /// reading the others: what a reader that keeps the finished turns reads
    /// again of the one that runs.
    #[must_use]
    pub fn turn_view(&self, turn: usize) -> Option<TurnView<'_>> {
        let mark = self.marks.get(turn)?;
        // The blocks before the turn's are not read.
        let from = mark.start.saturating_sub(self.dropped);
        Some(self.view_of(turn, &self.stream(from), from))
    }

    /// Every block in the order it arrived, from the first one kept, past
    /// the first `from` of them.
    fn stream(&self, from: usize) -> Vec<&Block> {
        let taken = self.transcript_cells.len();
        let rest = self
            .held_steps
            .iter()
            .chain(&self.pending_blocks)
            .chain(&self.running_steps)
            .chain(self.active_block.as_ref())
            .skip(from.saturating_sub(taken));
        self.transcript_cells[from.min(taken)..]
            .iter()
            .map(|cell| &cell.block)
            .chain(rest)
            .collect()
    }

    /// Turn `turn` of `stream`, which starts `from` blocks into the blocks
    /// kept.
    fn view_of<'a>(&'a self, turn: usize, stream: &[&'a Block], from: usize) -> TurnView<'a> {
        let at = |index: usize| {
            index
                .saturating_sub(self.dropped)
                .saturating_sub(from)
                .min(stream.len())
        };
        let mark = &self.marks[turn];
        let end = self
            .marks
            .get(turn + 1)
            .map_or(stream.len(), |next| at(next.start));
        let from = at(mark.start).min(end);
        let blocks = stream[from..end].to_vec();
        let body = mark
            .closed_at
            .map_or(blocks.len(), |closed| at(closed).clamp(from, end) - from);
        view(
            turn,
            mark.message.as_deref(),
            blocks,
            body,
            mark.ended.map(|ended| elapsed_ms(mark.began, ended)),
            mark.saved,
            &self.line_counts,
        )
    }

    /// What `/copy N` copies: `back` 1 is the last answer, 2 the answer
    /// before it, and so on over the turns that have one
    /// ([`TurnView::answer`]); `None` when there are not that many, or for
    /// 0. `/copy` and `/copy N` read the same answers, so a turn with none
    /// (its steps alone, narration before its last step, a turn that
    /// stopped short) is passed over by both, and `/copy` reaches every
    /// answer [`Self::answer_count`] counts.
    #[must_use]
    pub fn answer_back(&self, back: usize) -> Option<String> {
        let (turn, answer) = self.answers_back().nth(back.checked_sub(1)?)?;
        // The reply the run kept is that answer as it streamed: whole where
        // it carried on across a continuation, a thought or a notice, which
        // the answer's blocks would join as paragraphs.
        let reply = self.reply();
        Some(
            if self.reply_turn == Some(turn) && !reply.trim().is_empty() {
                reply.to_string()
            } else {
                answer
            },
        )
    }

    /// How many answers `/copy N` can reach.
    #[must_use]
    pub fn answer_count(&self) -> usize {
        self.answers_back().count()
    }

    /// Each turn that has an answer, the last first, with its answer.
    fn answers_back(&self) -> impl Iterator<Item = (usize, String)> + '_ {
        let stream = self.stream(0);
        (0..self.marks.len())
            .rev()
            .map(move |turn| (turn, self.view_of(turn, &stream, 0).answer()))
            .filter(|(_, answer)| !answer.trim().is_empty())
    }
}

impl TurnView<'_> {
    /// What its work came to, in the words every frontend says it with
    /// (`3 steps · +4 −2 · 8.1s`). A turn replayed from a saved session did
    /// not keep its steps, lines or time and has none: it says nothing
    /// rather than a count of nothing.
    #[must_use]
    pub fn work_facts(&self) -> present::WorkFacts {
        if self.saved {
            return present::WorkFacts::default();
        }
        present::WorkFacts::new(self.steps, self.added, self.removed, self.elapsed_ms)
    }

    /// The turn's answer, as a copy takes it: what the model wrote after its
    /// work, each text block apart by a blank line. Narration before a step
    /// is not the answer, and a thought after the last step is no text. A
    /// turn that stopped short ([`Block::Incomplete`]) has none: what it
    /// wrote last was the model saying what it would do, its narration
    /// (frontends spec). A turn that failed, was stopped or lost its agent
    /// keeps what it had written after its last step: the start of an
    /// answer, as the person read it stream.
    #[must_use]
    pub fn answer(&self) -> String {
        if matches!(self.problem, Some(Block::Incomplete { .. })) {
            return String::new();
        }
        self.after_work()
            .iter()
            .filter_map(|block| match block {
                Block::Text { text } if !text.trim().is_empty() => Some(text.trim_end()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("\n\n")
    }

    /// The turn's work: everything between your message and its answer, the
    /// thoughts, steps and narration, a thought after the last step included
    /// (design spec §15, Folding). Empty for a turn that ran no step: its
    /// thoughts and text are what it says, not work.
    #[must_use]
    pub fn work_blocks(&self) -> &[&Block] {
        let end = self.work_end();
        &self.blocks[work_start(&self.blocks).min(end)..end]
    }

    /// What follows the work: the answer, the problem and the footer. The
    /// whole turn after your message when it ran no step.
    #[must_use]
    pub fn after_work(&self) -> &[&Block] {
        &self.blocks[self.work_end().max(work_start(&self.blocks))..]
    }

    /// Where the work ends in `blocks`: [`work_end`] over the turn's own.
    fn work_end(&self) -> usize {
        work_end(&self.blocks[..self.body.min(self.blocks.len())])
    }
}

/// A turn's work folds to one row only if it is this many rows or more
/// (design spec §15, Folding): fewer are left as they are, since a row that
/// stands for one or two rows hides nothing worth its click.
pub const WORK_FOLDS_AT: usize = 3;

/// Whether a turn's work folds to one row (design spec §15, Folding): the
/// turn is `done`, and its work is [`WORK_FOLDS_AT`] rows or more as the
/// frontend draws it (`rows`: each frontend counts its own, since how many
/// rows a block takes is how it draws). A turn still running (a question or
/// an approval it waits on is part of that) is drawn open, and so is the
/// `last` turn while it ended in a `problem` (a stop, an early end, a
/// failure, the agent gone): what went wrong is read from its steps. Once
/// another turn begins, a turn that ended in a problem folds like any
/// other, and keeps its problem block in view.
#[must_use]
pub const fn folds_work(done: bool, problem: bool, last: bool, rows: usize) -> bool {
    done && !(problem && last) && rows >= WORK_FOLDS_AT
}

/// Where a turn's work starts in `blocks`: after your message, which opens
/// the turn.
#[must_use]
pub fn work_start(blocks: &[&Block]) -> usize {
    usize::from(matches!(blocks.first(), Some(Block::UserBar { .. })))
}

/// Where a turn's work ends in `blocks`, and its answer begins: the work
/// covers everything between your message and the answer, so it runs from
/// the last step (a call, or a fold of reads) the turn ran through the
/// thoughts, blank text and rejected drafts that directly follow it, and
/// stops at the first text with something in it (the answer) or at the end
/// of the turn. A turn that ran no step has no work: [`work_start`]. Blocks
/// past it are never work, so a frontend that folds the work leaves the
/// answer, the problem and the footer in view. A step kept with the turn
/// after its end (your `!cmd`, printed once the turn is over) is not its
/// work: it would take the answer and the footer into the work with it.
#[must_use]
pub fn work_end(blocks: &[&Block]) -> usize {
    let ended = blocks
        .iter()
        .position(|block| {
            matches!(
                block,
                Block::Stats { .. }
                    | Block::Incomplete { .. }
                    | Block::Failed { .. }
                    | Block::Cancelled { .. }
                    | Block::AgentGone
            )
        })
        .unwrap_or(blocks.len());
    let Some(last_step) = blocks[..ended]
        .iter()
        .rposition(|block| matches!(block, Block::ToolCall { .. } | Block::Steps { .. }))
    else {
        return work_start(blocks);
    };
    let after_step = blocks[last_step + 1..ended]
        .iter()
        .take_while(|block| match block {
            Block::Thinking { .. } | Block::RejectedDraft { .. } => true,
            Block::Text { text } => text.trim().is_empty(),
            _ => false,
        })
        .count();
    last_step + 1 + after_step
}

fn elapsed_ms(began: Instant, ended: Instant) -> u64 {
    u64::try_from(ended.saturating_duration_since(began).as_millis()).unwrap_or(u64::MAX)
}

#[expect(clippy::too_many_arguments, reason = "over the 6-parameter limit")]
fn view<'a>(
    turn: usize,
    message: Option<&'a str>,
    blocks: Vec<&'a Block>,
    body: usize,
    took: Option<u64>,
    saved: bool,
    counts: &super::transcript::LineCounts,
) -> TurnView<'a> {
    let mut steps = 0;
    let (mut added, mut removed) = (0, 0);
    // The facts are the work's: a `!cmd` kept with the turn after it ended
    // is not a step it ran.
    let work_end = work_end(&blocks[..body.min(blocks.len())]);
    let work_blocks = &blocks[work_start(&blocks).min(work_end)..work_end];
    // How many calls of the turn had each id so far: an id given again is
    // another call ([`super::trace::CallRef`]).
    let mut seen: HashMap<&str, usize> = HashMap::new();
    let mut count = |step: &'a Block| {
        if let Block::ToolCall {
            call_id,
            name,
            status,
            result,
            ..
        } = step
        {
            steps += 1;
            let nth = seen.entry(call_id.as_str()).or_default();
            let key = super::trace::CallRef {
                turn,
                id: call_id.clone(),
                nth: *nth,
            };
            *nth += 1;
            if *status != ToolStatus::Done {
                return;
            }
            let Some((tool, result)) = ToolIdentity::parse(name).zip(result.as_deref()) else {
                return;
            };
            // A settled step never changes: read its file once.
            let known = counts
                .lock()
                .ok()
                .and_then(|counts| counts.get(&key).copied());
            let lines = known.unwrap_or_else(|| {
                let lines = present::file_change(tool, result).map(|change| change.line_changes());
                if let Ok(mut counts) = counts.lock() {
                    counts.insert(key, lines);
                }
                lines
            });
            if let Some((added_lines, removed_lines)) = lines {
                added += added_lines;
                removed += removed_lines;
            }
        }
    };
    for block in work_blocks.iter().copied() {
        match block {
            Block::Steps { steps } => steps.iter().for_each(&mut count),
            other => count(other),
        }
    }
    let problem = blocks.iter().copied().find(|block| {
        matches!(
            block,
            Block::Incomplete { .. }
                | Block::Failed { .. }
                | Block::Cancelled { .. }
                | Block::AgentGone
        )
    });
    let summary = problem.map_or_else(|| answer_summary(&blocks), problem_title);
    TurnView {
        message,
        blocks,
        done: took.is_some(),
        body,
        steps,
        added,
        removed,
        elapsed_ms: took,
        problem,
        saved,
        summary,
    }
}

/// The title of the problem a turn ended on (§9.10).
pub(super) fn problem_title(block: &Block) -> String {
    match block {
        Block::Incomplete { ending } => TurnProblem::incomplete(ending).title().to_string(),
        Block::Failed { failure, .. } => TurnProblem::of_failure(*failure).title().to_string(),
        Block::Cancelled { .. } => present::STOPPED_BY_YOU.to_string(),
        _ => TurnProblem::AgentGone.title().to_string(),
    }
}

/// The first sentence of the turn's answer: the last text block that is
/// not a draft or narration.
fn answer_summary(blocks: &[&Block]) -> String {
    blocks
        .iter()
        .rev()
        .find_map(|block| match block {
            Block::Text { text } if !text.trim().is_empty() => Some(first_sentence(text)),
            _ => None,
        })
        .unwrap_or_default()
}

/// `text` up to the end of its first sentence: its first paragraph, its
/// whitespace folded, cut after the first `.`, `!` or `?` that ends a word.
#[must_use]
pub fn first_sentence(text: &str) -> String {
    let paragraph = text
        .split("\n\n")
        .map(str::trim)
        .find(|paragraph| !paragraph.is_empty())
        .unwrap_or("");
    let folded = paragraph.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut end = folded.len();
    let chars: Vec<(usize, char)> = folded.char_indices().collect();
    for (at, (index, ch)) in chars.iter().enumerate() {
        if matches!(ch, '.' | '!' | '?') && chars.get(at + 1).is_none_or(|(_, next)| *next == ' ') {
            end = index + ch.len_utf8();
            break;
        }
    }
    folded[..end].to_string()
}
