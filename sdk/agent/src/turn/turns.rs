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

use super::trace::{ms, outcome, turn_title, TraceLog, TurnStanding, TurnSummary};
use super::turn_view::{view, MarkedBlocks, TurnView};
use super::{Block, Phase, Tally, Transcript, TurnStop, UnfinishedStep, UserMessage};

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
        self.calls.work = Tally::default();
        self.live.phase = Phase::Reading;
        self.live.phase_at = now;
        self.calls.started.clear();
        self.calls.announced.clear();
        self.calls.settled.clear();
        self.calls.models_own.clear();
        self.reply_so_far.narration_solid = 0;
        // What `/copy` carried on belonged to the last turn.
        self.reply_so_far.copy_continues = false;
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
        self.calls.started.clear();
        self.calls.announced.clear();
        self.calls.settled.clear();
        self.calls.models_own.clear();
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
        self.replayed.clear();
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
        view(MarkedBlocks {
            turn,
            message: mark.message.as_deref(),
            blocks,
            body,
            took: mark.ended.map(|ended| elapsed_ms(mark.began, ended)),
            saved: mark.saved,
            counts: &self.line_counts,
        })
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
            if self.reply_so_far.reply_turn == Some(turn) && !reply.trim().is_empty() {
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

    /// The message that began turn `turn` (from 0), whole.
    #[must_use]
    pub fn message_of(&self, turn: usize) -> Option<String> {
        self.marks.get(turn)?.message.clone()
    }

    /// The answer of turn `turn` (from 0), whole: what a saved turn keeps.
    #[must_use]
    pub fn answer_of(&self, turn: usize) -> Option<String> {
        let answer = self.turn_view(turn)?.answer();
        (!answer.trim().is_empty()).then_some(answer)
    }

    /// Turn `turn` (from 0) summed up, read without the others and without
    /// its nodes; `None` for a turn the conversation does not have.
    #[must_use]
    pub fn turn_summary(&self, turn: usize) -> Option<TurnSummary> {
        let view = self.turn_view(turn)?;
        let mark = self.marks.get(turn)?;
        let outcome = outcome(&view);
        let elapsed_ms = match mark.ended {
            Some(ended) if !mark.saved => ms(mark.began, ended),
            _ => 0,
        };
        // A saved turn kept no tokens; its record says none.
        let tokens = mark.log.tokens();
        Some(TurnSummary {
            n: turn + 1,
            outcome,
            standing: TurnStanding::of(outcome, mark.log.waits_on_you()),
            saved: mark.saved,
            title: turn_title(turn + 1, outcome, mark.saved, elapsed_ms, tokens),
            message: mark
                .message
                .as_deref()
                .map(|message| crate::first_line(message).to_string())
                .unwrap_or_default(),
        })
    }
}

fn elapsed_ms(began: Instant, ended: Instant) -> u64 {
    u64::try_from(ended.saturating_duration_since(began).as_millis()).unwrap_or(u64::MAX)
}
