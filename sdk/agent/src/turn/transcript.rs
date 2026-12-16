//! The transcript: the blocks a conversation is made of, kept up to date from
//! the agent's events.
//!
//! A frontend feeds every [`AgentEvent`] to [`Transcript::apply`] and draws
//! (or sends) what comes out. The rules that decide what a turn looks like
//! live here once, whatever draws it:
//!
//! - a rejected draft is never the answer ([`Transcript::collapse_tail`]);
//! - an incomplete turn's narration is not an answer either, and its problem
//!   stands in its place;
//! - a step still running when its turn ends, is denied, or is stopped, is
//!   settled with the words for it (`present::STEP_*`), once, in start order;
//! - the live line's word is the last event that proves it ([`Phase`]);
//! - settled reads fold ([`super::steps::FOLD_AT`]);
//! - the footer, the notices, the problems and the way forward they offer.
//!
//! Blocks move through four places: *active* (the block streaming now),
//! *running* (steps still running that something else pushed out of the
//! active block), *pending* (settled, waiting for the consumer to take them)
//! and *taken* (the consumer drew or sent them; a rejected draft can still
//! reach back into them, and says so in [`Applied::reprint`]).

use std::collections::{HashMap, HashSet};
use std::time::{Instant, SystemTime};

use capabilities_core::ToolIdentity;
use model::ToolLabel;
use serde_json::Value;

use super::trace::{NodeId, NodeStatus, TraceLog};
use super::{
    Block, Failure, Phase, Progress, Redo, TakenBlock, Tally, ToolStatus, TurnStop, UnfinishedStep,
};
use crate::{present, AgentErrorSource, AgentEvent, Held};

#[cfg(test)]
mod state_text;

/// A tool call as its `ToolStart` named it (design spec §9.6).
#[derive(Debug, Clone)]
pub struct Started {
    pub name: String,
    pub label: ToolLabel,
    pub args: Value,
    /// When the call started; its time counts from here.
    pub at: Instant,
}

/// What a call is before its start arrives: its tool, its label and its
/// arguments, for a step settled (denied, stopped) or announced by its
/// permission request before then.
#[derive(Debug, Clone)]
pub struct Unstarted {
    pub name: String,
    pub label: ToolLabel,
    pub args: Value,
    /// When the call was announced (its permission request arrived): its
    /// time counts from here, and a stop settles the calls in this order
    /// among the started ones. `None` for a call settled at once.
    pub since: Option<Instant>,
}

impl Unstarted {
    #[must_use]
    pub fn new(name: String, label: ToolLabel, args: Value) -> Self {
        Self {
            name,
            label,
            args,
            since: None,
        }
    }
}

/// What the person said to begin a turn: the block that opens it.
#[derive(Debug, Clone)]
pub struct UserMessage {
    pub text: String,
    /// The chars of the known `/command` it starts with, decided where the
    /// command set is.
    pub verb_len: Option<usize>,
}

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

/// What the turn does and has done, apart from its blocks.
#[derive(Debug, Clone)]
pub struct Live {
    /// A turn is running ([`Transcript::begin`] to [`Transcript::finish`]).
    pub streaming: bool,
    /// When the turn began.
    pub began: Option<Instant>,
    /// What the turn does now, from the last event that says so.
    pub phase: Phase,
    /// When the phase's word last changed.
    pub phase_at: Instant,
    /// Output tokens the turn has streamed so far (`UsageUpdate`).
    pub out_tokens: u32,
    /// What `enter` on an empty input does: the last turn ended on a problem
    /// with a way forward (design spec §9.10). Cleared when the next turn
    /// begins.
    pub redo: Option<Redo>,
    /// How the last turn stopped early, when it did: what a frontend shows
    /// outside the transcript ([`Transcript::activity`]). Cleared when the
    /// next turn begins, like `redo`; [`Transcript::finish`] keeps it.
    pub stopped: Option<TurnStop>,
    started: HashMap<String, Started>,
    /// Calls announced by their permission request whose start has not come.
    announced: HashMap<String, Unstarted>,
    settled: HashSet<String>,
    /// What the turn's work has come to so far, counted as its steps settle:
    /// the footer says it ([`Block::Stats`]).
    work: Tally,
    /// The model's own label and arguments of a started call a question or
    /// a rewrite renamed, until a rewrite says a hook changed them.
    models_own: HashMap<String, (ToolLabel, Value)>,
    thinking_began: Option<Instant>,
}

impl Live {
    fn new(now: Instant) -> Self {
        Self {
            streaming: false,
            began: None,
            phase: Phase::default(),
            phase_at: now,
            out_tokens: 0,
            redo: None,
            stopped: None,
            started: HashMap::new(),
            announced: HashMap::new(),
            settled: HashSet::new(),
            work: Tally::default(),
            models_own: HashMap::new(),
            thinking_began: None,
        }
    }
}

/// What one event changed that its consumer must act on.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Applied {
    /// A rejected draft or a repeating reply reached into blocks the
    /// consumer had taken: they were replaced, so a consumer that drew them
    /// must draw them again.
    pub reprint: bool,
    /// A step started (its `ToolStart` was not for a call settled already).
    pub started: Option<String>,
    /// The event ended the turn (`TurnIdle`, `Error`).
    pub finished: bool,
    /// The event set what `enter` offers (`Some(None)`: nothing).
    pub redo: Option<Option<Redo>>,
    /// What the turn does now, when the event says ([`Transcript::set_phase`]
    /// moved it); with when its word last changed.
    pub phase: Option<(Phase, Instant)>,
    /// The output tokens streamed so far, when the event reports them.
    pub out_tokens: Option<u32>,
}

/// What a settled edit added and removed, by its call (`None`: it left no
/// file to compare).
pub(super) type LineCounts =
    std::sync::Mutex<HashMap<super::trace::CallRef, Option<(usize, usize)>>>;

/// The transcript of a conversation as a frontend shows it.
#[derive(Debug)]
pub struct Transcript {
    /// Settled blocks the consumer has not taken yet, oldest first.
    pub pending_blocks: Vec<Block>,
    /// Blocks the consumer took, oldest first.
    pub transcript_cells: Vec<TakenBlock>,
    /// The block streaming now.
    pub active_block: Option<Block>,
    /// Steps still running that text, reasoning or another step pushed out of
    /// the active block, in start order: each ends with its own `ToolEnd` and
    /// is taken once, settled.
    pub running_steps: Vec<Block>,
    /// Settled reads or searches in a row, kept while the run may still grow:
    /// [`Transcript::fold_settle`] releases them as a fold or as they are.
    pub held_steps: Vec<Block>,
    /// What the turn is and has done.
    pub live: Live,
    pub last_response: String,
    pub copy_continues: bool,
    /// The turn (from 0) the reply started over in: when that turn has the
    /// last answer, `/copy` takes the reply, whole across a continuation, a
    /// thought or a notice, rather than the answer's blocks joined
    /// ([`Self::answer_back`]).
    pub(super) reply_turn: Option<usize>,
    next_id: u64,
    taken_cap: usize,
    /// When an event is applied, and the wall-clock time a turn began.
    pub(super) clock: TurnClock,
    /// Taken blocks dropped past the cap: the stream index of the first one
    /// kept.
    pub(super) dropped: usize,
    pub(super) marks: Vec<TurnMark>,
    /// The answer text of an incomplete turn that was narration, in solid
    /// bytes, until a consumer takes it ([`Transcript::take_narration`]).
    pub(super) narration_solid: usize,
    /// The lines each settled edit added and removed (`None`: the call left
    /// no file to compare), by its call (an engine may number its calls from
    /// the start in each reply): reading them is a parse and a diff
    /// of the file, and [`Transcript::turns`] is asked again after every
    /// event.
    pub(super) line_counts: LineCounts,
    /// The last trace node id given out ([`super::trace::NodeId`]): ids are
    /// never given twice in a conversation.
    pub(super) node_ids: u64,
    /// The trace part (a thought, a text) the active block is.
    pub(super) active_part: Option<NodeId>,
    /// What the conversation's requests were sent.
    pub(super) sent: super::trace::SentLedger,
    /// What happened before the conversation's first turn (a model
    /// switch, a setting, your own `!cmd`), for the trace: the first turn
    /// takes it when it begins.
    pub(super) early: Option<TraceLog>,
    /// The session this conversation follows, once an event named it: a
    /// setting of another session of the same agent is not its.
    pub(super) session: Option<String>,
    /// The provider of the model the session runs on, when known: a setting
    /// kept for another provider's model is not this session's.
    pub(super) provider: Option<model::ProviderName>,
    /// The window's own runs (a revert, a commit from its Changes tab)
    /// started with no turn open, by call id: their tool, label and start,
    /// until their end makes them a node of the trace.
    pub(super) window_runs: HashMap<String, (String, ToolLabel, Instant)>,
    /// The calls the frontend said are its own runs ([`Self::window_run`])
    /// whose start has not come yet.
    pub(super) window_marked: HashSet<String>,
    /// The turns read back from a saved record, by their run: where each
    /// is and how its node ids moved, so a later turn's record that refers
    /// to one finds it.
    pub(super) restored: HashMap<String, super::trace::Restored>,
}

/// The reducer's clock: the instant the event being applied came at, when a
/// frontend holds its own clock, and how an instant reads as a time of day.
#[derive(Debug)]
pub(super) struct TurnClock {
    /// The instant of the event being applied ([`Transcript::apply_at`]);
    /// `None`: now.
    at: Option<Instant>,
    /// One instant and the wall-clock time it was, so a turn's start on the
    /// reducer's clock reads as a time of day.
    origin: (Instant, SystemTime),
}

impl TurnClock {
    fn new() -> Self {
        Self {
            at: None,
            origin: (Instant::now(), SystemTime::now()),
        }
    }

    /// Read the clock as the wall clock from `at`, which was `wall`.
    fn set_origin(&mut self, at: Instant, wall: SystemTime) {
        self.origin = (at, wall);
    }

    /// The wall-clock time `at` was.
    pub(super) fn wall_at(&self, at: Instant) -> SystemTime {
        let (origin, wall) = self.origin;
        if at >= origin {
            wall + at.duration_since(origin)
        } else {
            wall - origin.duration_since(at)
        }
    }

    /// The instant of the event being applied, or now.
    pub(super) fn now(&self) -> Instant {
        self.at.unwrap_or_else(Instant::now)
    }

    /// The milliseconds from `since` to [`Self::now`].
    pub(super) fn elapsed_ms(&self, since: Instant) -> u64 {
        u64::try_from(self.now().saturating_duration_since(since).as_millis()).unwrap_or(u64::MAX)
    }

    /// Apply what follows at `at` ([`Transcript::apply_at`]), or now again
    /// (`None`).
    fn hold(&mut self, at: Option<Instant>) {
        self.at = at;
    }
}

impl Default for Transcript {
    fn default() -> Self {
        Self::new()
    }
}

impl Transcript {
    #[must_use]
    pub fn new() -> Self {
        Self {
            pending_blocks: Vec::new(),
            transcript_cells: Vec::new(),
            active_block: None,
            running_steps: Vec::new(),
            held_steps: Vec::new(),
            live: Live::new(Instant::now()),
            last_response: String::new(),
            copy_continues: false,
            reply_turn: None,
            next_id: 0,
            taken_cap: usize::MAX,
            clock: TurnClock::new(),
            dropped: 0,
            marks: Vec::new(),
            narration_solid: 0,
            line_counts: std::sync::Mutex::default(),
            node_ids: 0,
            active_part: None,
            sent: super::trace::SentLedger::default(),
            early: None,
            session: None,
            provider: None,
            window_runs: HashMap::new(),
            window_marked: HashSet::new(),
            restored: HashMap::new(),
        }
    }

    /// Read the reducer's clock as the wall clock from `at`, which was
    /// `wall`: a turn begun at `at + d` began at `wall + d`. A held clock
    /// (a test, a scripted window) sets both, so a turn's time of day is
    /// fixed too.
    pub fn set_clock_origin(&mut self, at: Instant, wall: SystemTime) {
        self.clock.set_origin(at, wall);
    }

    /// Keep at most `limit` taken blocks, the oldest dropping first.
    pub fn set_taken_cap(&mut self, limit: usize) {
        self.taken_cap = limit;
        self.trim_taken();
    }

    /// The reply the run is writing: what the model has written since the
    /// last tool call, carried across thoughts, notices and a rejected draft
    /// that left the earlier part standing; empty once a whole-reply
    /// rejection or an incomplete turn took it back. A rejected draft and a
    /// repeat are measured against it. It is what `/copy` takes only while it
    /// is the last answer's ([`Self::answer_back`]): the narration before a
    /// call stays in it until new text starts over, and a turn read back
    /// from a saved session never streamed one.
    #[must_use]
    pub fn reply(&self) -> &str {
        &self.last_response
    }

    /// Forget the reply (a new conversation).
    pub fn clear_reply(&mut self) {
        self.last_response.clear();
        self.copy_continues = false;
        self.reply_turn = None;
    }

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
        self.active_part = None;
        // A turn left unfinished ends where this one begins.
        self.close_turn(now);
        let mut log = TraceLog::new(&mut self.node_ids);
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
        self.active_part = None;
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
        self.window_runs.clear();
        self.window_marked.clear();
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
        self.active_part = None;
        if let Ok(mut counts) = self.line_counts.lock() {
            counts.clear();
        }
        self.clear_reply();
    }

    // ------------------------------------------------------------------
    // Local blocks and what the consumer takes.

    /// A block the frontend adds itself (the person's message, a command's
    /// output): settled at once, in order with the rest.
    pub fn push(&mut self, block: Block) {
        self.pending_blocks.push(block);
    }

    /// The settled blocks not yet taken, oldest first.
    pub fn take_pending(&mut self) -> Vec<Block> {
        std::mem::take(&mut self.pending_blocks)
    }

    /// Record `block` as taken (drawn, sent) and give it its id.
    pub fn mark_taken(&mut self, block: Block) {
        let id = self.next_id;
        self.next_id += 1;
        self.transcript_cells.push(TakenBlock { id, block });
        self.trim_taken();
    }

    fn trim_taken(&mut self) {
        if self.transcript_cells.len() > self.taken_cap {
            let excess = self.transcript_cells.len() - self.taken_cap;
            self.transcript_cells.drain(0..excess);
            self.dropped += excess;
        }
    }

    // ------------------------------------------------------------------
    // Events.

    /// Apply one event of the turn.
    #[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
    pub fn apply(&mut self, event: &AgentEvent) -> Applied {
        let mut applied = Applied::default();
        // When the event happened, for the trace. A question about a call
        // settled already (denied, stopped) asks nothing.
        if !matches!(
            event,
            AgentEvent::ApprovalRequest { call_id, .. } if self.live.settled.contains(call_id)
        ) {
            self.trace_event(event);
        }
        // What the turn does now (§7). A start or an end for a call settled
        // already (a deny, a stop) says nothing of it.
        let settled = matches!(
            event,
            AgentEvent::ToolStart { call_id, .. } | AgentEvent::ToolEnd { call_id, .. }
                if self.live.settled.contains(call_id)
        );
        if !settled {
            let tools_running = match event {
                AgentEvent::ToolEnd { call_id, .. } => {
                    self.live.started.keys().any(|id| id != call_id)
                }
                _ => !self.live.started.is_empty(),
            };
            let next = self.live.phase.clone().after(event, tools_running);
            self.set_phase(next);
            applied.phase = Some((self.live.phase.clone(), self.live.phase_at));
        }
        match event {
            AgentEvent::TextDelta { data } => self.append_text(data),
            AgentEvent::ThinkingDelta { data } => self.append_thinking(data),
            // The model began a call: what it wrote before is whole, a thought
            // included, and settles now rather than when the call is
            // dispatched. The call itself shows from the phase, never as a
            // block: the run may discard it.
            AgentEvent::ToolCalling { .. } => self.flush_active(),
            // The answer streamed so far was a draft a capability sent back.
            AgentEvent::DraftRejected {
                capability,
                reason,
                draft_solid_bytes,
            } => {
                applied.reprint =
                    self.reject_draft(capability.clone(), reason.clone(), *draft_solid_bytes);
            }
            // The model stopped before finishing: the narration stays where it
            // streamed, and the problem closes it where an answer would be.
            AgentEvent::TurnIncomplete { ending } => {
                self.settle_running_steps(UnfinishedStep::NoResult);
                self.flush_active();
                // The text since the last call was the model saying what it
                // would do ([`Transcript::take_narration`]); `/copy` takes the
                // last answer, and the narration is not one.
                self.narration_solid = present::solid_bytes(self.run_text());
                self.last_response.clear();
                self.copy_continues = false;
                self.live.redo = (!ending.recovery_spent).then_some(Redo::Resume);
                self.live.stopped = Some(TurnStop::Failed);
                applied.redo = Some(self.live.redo);
                self.pending_blocks.push(Block::Incomplete {
                    ending: ending.clone(),
                });
            }
            AgentEvent::ToolStart {
                name,
                label,
                args,
                call_id,
            } => {
                if !self.live.settled.contains(call_id) {
                    self.start_step(name, label, args, call_id);
                    applied.started = Some(call_id.clone());
                }
            }
            AgentEvent::ToolArgsRewritten {
                call_id,
                label,
                args,
            } => {
                if !self.live.settled.contains(call_id) {
                    self.rewrite_step(call_id, label, args, true);
                }
            }
            // The question names the call by the arguments that would run:
            // the step takes them from it as from the rewrite that set them
            // (the same label, the same arguments), whichever a frontend reads
            // first, so it never shows the model's while it is asked.
            AgentEvent::ApprovalRequest {
                call_id,
                label,
                args,
                ..
            } => {
                if !self.live.settled.contains(call_id) {
                    self.rewrite_step(call_id, label, args, false);
                }
            }
            AgentEvent::ToolProgress {
                call_id,
                chunk,
                spent,
            } => {
                if !self.live.settled.contains(call_id) {
                    self.progress_step(call_id, chunk, *spent);
                }
            }
            AgentEvent::ToolEnd {
                call_id,
                result,
                held,
            } => {
                if !self.live.settled.contains(call_id) {
                    self.end_step(call_id, result, *held);
                }
            }
            AgentEvent::UsageUpdate { output_tokens, .. } => {
                self.live.out_tokens = *output_tokens;
                applied.out_tokens = Some(*output_tokens);
            }
            // Model output is complete: flush the answer and add the footer,
            // but the turn is not over until `TurnIdle`.
            AgentEvent::Done {
                input_tokens,
                output_tokens,
            } => {
                // A step that lost its end settles above the footer.
                self.settle_running_steps(UnfinishedStep::NoResult);
                self.flush_active();
                let elapsed = self.live.began.map_or(0, |began| self.clock.elapsed_ms(began));
                if *input_tokens > 0 || *output_tokens > 0 || elapsed > 0 {
                    self.pending_blocks.push(Block::Stats {
                        in_tok: *input_tokens,
                        out_tok: *output_tokens,
                        elapsed_ms: elapsed,
                        work: self.live.work,
                    });
                }
            }
            AgentEvent::TurnIdle => {
                self.finish();
                applied.finished = true;
            }
            AgentEvent::Error { message, source } => {
                self.settle_running_steps(UnfinishedStep::Stopped);
                self.flush_active();
                // A user-initiated cancel arrives on this channel too, but
                // it is not a failure: it closes the turn in place of the
                // footer.
                let failure = match source {
                    AgentErrorSource::Cancel => {
                        let elapsed_ms = self.live.began.map_or(0, |began| self.clock.elapsed_ms(began));
                        self.pending_blocks.push(Block::Cancelled { elapsed_ms });
                        self.live.stopped = Some(TurnStop::ByYou);
                        None
                    }
                    AgentErrorSource::Run => Some(Failure::Run),
                    AgentErrorSource::OutOfMemory => Some(Failure::OutOfMemory),
                    AgentErrorSource::Agent => Some(Failure::Session),
                };
                if let Some(failure) = failure {
                    self.pending_blocks.push(Block::Failed {
                        failure,
                        message: message.clone(),
                    });
                    // Only a failed run is worth running again: a
                    // session-layer failure would fail the same way.
                    self.live.redo = failure.worth_retrying().then_some(Redo::TryAgain);
                    applied.redo = Some(self.live.redo);
                    self.live.stopped = Some(TurnStop::Failed);
                }
                self.finish();
                applied.finished = true;
            }
            AgentEvent::Compacting => self.notice(present::COMPACTING.to_string()),
            AgentEvent::Compacted { before, after, .. } => {
                // Same outcome as a manual `/compact`, so the same notice.
                self.notice(present::compacted(*before, *after));
            }
            AgentEvent::PromptCut { expected, reported } => {
                self.notice(present::prompt_cut(*expected, *reported));
            }
            AgentEvent::ThinkingCut {
                thought,
                limit,
                recovery,
            } => {
                self.notice(present::thinking_cut(*thought, *limit, *recovery));
            }
            AgentEvent::ThinkingRepeat {
                thought,
                looped,
                recovery,
            } => {
                self.notice(present::thinking_repeat(*thought, *looped, *recovery));
            }
            // The reply began repeating itself and was stopped. What streamed
            // of the loop is taken off (the notice says it was dropped, as a
            // rejected draft's row stands for its text); the saved reply ends
            // before it, and so does the reply.
            AgentEvent::RepeatCut { dropped, bytes } => {
                self.flush_active();
                let run = self.run_text().to_string();
                let mut kept = run.clone();
                present::drop_tail(&mut kept, *bytes);
                let looped = present::solid_bytes(&run[kept.len()..]);
                self.last_response = kept;
                // The loop is the last `bytes` of the text streamed. Where
                // that text is all still here it is cut by those bytes, its
                // indentation with it; what a consumer took (and trimmed) is
                // found by its non-whitespace bytes.
                if !self.cut_untaken_tail(*bytes, &run) && looped > 0 {
                    applied.reprint = self.collapse_tail(Some(looped), None);
                }
                self.pending_blocks.push(Block::System {
                    text: present::repeat_cut(*dropped),
                });
            }
            // Not the turn's: the frontend's own business (the context
            // meter belongs to the conversation, not to one turn).
            AgentEvent::ContextUsage { .. }
            | AgentEvent::HookRunning { .. }
            | AgentEvent::StreamQuiet { .. }
            // A request's boundaries draw nothing: the trace reads them
            // (`trace_event` above).
            | AgentEvent::RequestStart { .. }
            | AgentEvent::RequestEnd { .. }
            | AgentEvent::SlashCommandsUpdated { .. }
            | AgentEvent::SessionSaved { .. }
            | AgentEvent::SessionCleared
            | AgentEvent::SessionSettingChanged { .. }
            | AgentEvent::SessionSettingKept { .. }
            | AgentEvent::SessionReset { .. }
            | AgentEvent::WorkingSetChanged { .. }
            // Lulu's own message to the model, a request shed to fit, a
            // rebuild's changes: the trace reads them, the blocks say
            // nothing of them.
            | AgentEvent::Nudged { .. }
            | AgentEvent::Shed { .. }
            | AgentEvent::ModelChanged { .. }
            | AgentEvent::ToolsChanged { .. } => {}
        }
        applied
    }

    /// [`Self::apply`] for an event that arrived at `at` rather than now (one
    /// a frontend held behind a question): a step's time counts from there.
    pub fn apply_at(&mut self, event: &AgentEvent, at: Instant) -> Applied {
        self.clock.hold(Some(at));
        let applied = self.apply(event);
        self.clock.hold(None);
        applied
    }

    /// [`Self::ran_locally`] for a run that ended at `at` (a frontend's
    /// clock).
    pub fn ran_locally_at(&mut self, block: &Block, at: Instant) {
        self.clock.hold(Some(at));
        self.ran_locally(block);
        self.clock.hold(None);
    }

    /// Move the turn to `phase`. A new word restarts the light's sweep; the
    /// same word (a second call being written) carries it on.
    pub fn set_phase(&mut self, phase: Phase) {
        if phase.label() != self.live.phase.label() {
            self.live.phase_at = self.clock.now();
        }
        self.live.phase = phase;
    }

    fn notice(&mut self, text: String) {
        self.flush_active();
        self.pending_blocks.push(Block::System { text });
    }

    /// Whether `call_id` was settled without its own end (denied, stopped, or
    /// ended without a result): a start or an end for it changes nothing.
    #[must_use]
    pub fn is_settled(&self, call_id: &str) -> bool {
        self.live.settled.contains(call_id)
    }

    /// The call `call_id` as its `ToolStart` named it, while it has not ended.
    #[must_use]
    pub fn started(&self, call_id: &str) -> Option<&Started> {
        self.live.started.get(call_id)
    }

    /// Every call started and not yet ended.
    pub fn started_calls(&self) -> impl Iterator<Item = (&String, &Started)> {
        self.live.started.iter()
    }

    /// Put the start of `call_id` at `at` (a frontend's test harness, or a
    /// call announced by its permission request whose own start arrived).
    pub fn set_started_at(&mut self, call_id: &str, at: Instant) {
        if let Some(call) = self.live.started.get_mut(call_id) {
            call.at = at;
        }
    }

    /// Record a call as started without a block: the frontend drew it itself.
    pub fn record_started(&mut self, call_id: String, started: Started) {
        self.live.started.insert(call_id, started);
    }

    /// How long `call_id` has run, if it has started and not ended.
    #[must_use]
    pub fn running_ms(&self, call_id: &str) -> Option<u64> {
        self.live
            .started
            .get(call_id)
            .map(|call| self.clock.elapsed_ms(call.at))
    }

    // ------------------------------------------------------------------
    // Streaming blocks.

    /// Finalize the active block. A text or thought with nothing in it is
    /// dropped; a thought is stamped with how long the model thought.
    pub fn flush_active(&mut self) {
        let Some(mut block) = self.active_block.take() else {
            return;
        };
        let drop_empty = match &block {
            Block::Text { text } | Block::Thinking { text, .. } => {
                self.trace_part_ended();
                text.is_empty()
            }
            _ => false,
        };
        if let Block::Thinking {
            elapsed_ms: elapsed_ms @ None,
            ..
        } = &mut block
        {
            if let Some(began) = self.live.thinking_began.take() {
                *elapsed_ms = Some(self.clock.elapsed_ms(began));
            }
        }
        if !drop_empty {
            self.pending_blocks.push(block);
        }
    }

    /// Append `data` to the active block when it is already text, or finalize
    /// whatever else was active and start a new text block.
    pub fn append_text(&mut self, data: &str) {
        let starting_new = !matches!(self.active_block, Some(Block::Text { .. }));
        if starting_new {
            self.park_running_step();
            self.flush_active();
            self.active_block = Some(Block::Text {
                text: String::new(),
            });
            self.trace_part_began(false);
            // The reply starts over with this text, unless it carries on the
            // reply so far (after a thought or a notice, or after a rejected
            // draft left the earlier part standing).
            if !self.copy_continues {
                self.last_response.clear();
                self.reply_turn = self.marks.len().checked_sub(1);
            }
        }
        if let Some(Block::Text { text }) = &mut self.active_block {
            text.push_str(data);
            self.last_response.push_str(data);
            self.copy_continues = true;
            self.trace_part_grew(data);
        }
    }

    /// Same shape as [`Self::append_text`], for reasoning.
    pub fn append_thinking(&mut self, data: &str) {
        if !matches!(self.active_block, Some(Block::Thinking { .. })) {
            self.park_running_step();
            self.flush_active();
            self.active_block = Some(Block::Thinking {
                text: String::new(),
                elapsed_ms: None,
            });
            self.live.thinking_began = Some(self.clock.now());
            self.trace_part_began(true);
        }
        if let Some(Block::Thinking { text, .. }) = &mut self.active_block {
            text.push_str(data);
            self.trace_part_grew(data);
        }
    }

    /// Take the first `split_at` bytes off the active text, for a consumer
    /// that prints a block as soon as it closes. The rest stays active.
    /// Returns what was taken; the consumer records it with
    /// [`Self::mark_taken`] once it has drawn it.
    pub fn take_text_front(&mut self, split_at: usize) -> Option<String> {
        let Some(Block::Text { text }) = &mut self.active_block else {
            return None;
        };
        if split_at > text.len() || !text.is_char_boundary(split_at) {
            return None;
        }
        let tail = text.split_off(split_at);
        Some(std::mem::replace(text, tail))
    }

    // ------------------------------------------------------------------
    // Steps.

    fn start_step(&mut self, name: &str, label: &ToolLabel, args: &Value, call_id: &str) {
        // A step still running (calls in parallel) stays live.
        self.park_running_step();
        self.flush_active();
        // The text before a call is no longer the start of an answer.
        self.copy_continues = false;
        // A call announced by its permission request has started.
        self.live.announced.remove(call_id);
        self.trace_call_started(call_id, name, label);
        self.live.started.insert(
            call_id.to_string(),
            Started {
                name: name.to_string(),
                label: label.clone(),
                args: args.clone(),
                at: self.clock.now(),
            },
        );
        self.active_block = Some(Block::ToolCall {
            call_id: call_id.to_string(),
            name: name.to_string(),
            label: label.clone(),
            args: args.clone(),
            status: ToolStatus::Running,
            result: None,
            progress: Progress::default(),
            elapsed_ms: None,
        });
    }

    /// A running step printed `chunk`: it joins what the step shows, in the
    /// active block or among the steps kept running. A call that is not
    /// running (it ended, or never started) shows nothing of it.
    fn progress_step(&mut self, call_id: &str, chunk: &str, spent: bool) {
        let running = self
            .running_steps
            .iter_mut()
            .chain(self.active_block.as_mut())
            .find(|step| step.is_running_step() && step.call_id() == Some(call_id));
        if let Some(Block::ToolCall { progress, .. }) = running {
            progress.text.push_str(chunk);
            progress.spent |= spent;
        }
    }

    /// A gate rewrote the arguments of `call_id`: the call is named by the
    /// arguments that would run, wherever it is held (started, announced by
    /// its permission request, running in the active block or pushed out of
    /// it). A call that is not live (it ended, or never started) is left.
    /// `rewritten`: a hook's rewrite said so (`ToolArgsRewritten`), not the
    /// question, which may come first with the same arguments.
    fn rewrite_step(
        &mut self,
        call_id: &str,
        new_label: &ToolLabel,
        new_args: &Value,
        rewritten: bool,
    ) {
        self.trace_call_renamed(call_id, new_label);
        // The model's own arguments, before the question or a hook's rewrite
        // replaces them: kept until the rewrite says it, and then the trace
        // keeps both. A question with other arguments and no rewrite after
        // it renames the call and says nothing of a hook.
        let model = self
            .live
            .started
            .get(call_id)
            .filter(|started| started.args != *new_args)
            .map(|started| (started.label.clone(), started.args.clone()));
        if let Some(model) = model {
            self.live
                .models_own
                .entry(call_id.to_string())
                .or_insert(model);
        }
        if rewritten {
            if let Some((label, args)) = self
                .live
                .models_own
                .remove(call_id)
                .filter(|(_, args)| args != new_args)
            {
                self.trace_call_rewritten(call_id, &label, &args, new_args);
            }
        }
        if let Some(started) = self.live.started.get_mut(call_id) {
            started.label = new_label.clone();
            started.args = new_args.clone();
        }
        if let Some(announced) = self.live.announced.get_mut(call_id) {
            announced.label = new_label.clone();
            announced.args = new_args.clone();
        }
        let running = self
            .running_steps
            .iter_mut()
            .chain(self.active_block.as_mut())
            .find(|step| step.is_running_step() && step.call_id() == Some(call_id));
        if let Some(Block::ToolCall { label, args, .. }) = running {
            *label = new_label.clone();
            *args = new_args.clone();
        }
    }

    fn end_step(&mut self, call_id: &str, result: &str, held: Option<Held>) {
        // What the call's `ToolStart` said, taken before the active block is
        // borrowed mutably below.
        let started = self.live.started.remove(call_id);
        // What it was before a question renamed it is no later call's.
        self.live.models_own.remove(call_id);
        let elapsed_ms = started.as_ref().map(|tool| self.clock.elapsed_ms(tool.at));
        // What the run says of the call wins over what its text looks like:
        // a guard's refusal reads as a failure to the model, and is none.
        let status = held.map_or_else(|| status_of(result), ToolStatus::Held);
        // A call with a step to settle is one of the turn's steps; an end
        // with no start and no step is none.
        if let Some(name) = started
            .as_ref()
            .map(|tool| tool.name.clone())
            .or_else(|| self.step_name(call_id))
        {
            self.tally_step(&name, status, result);
        }
        let traced = match status {
            ToolStatus::Done => NodeStatus::Done,
            ToolStatus::Held(_) => NodeStatus::Held,
            _ => NodeStatus::Failed,
        };
        self.trace_call_ended(call_id, traced, Some(result), held, None);
        // Most of the time the active block is this call (serial execution).
        if let Some(Block::ToolCall {
            call_id: cid,
            name,
            label,
            status: state,
            result: slot,
            progress,
            elapsed_ms: block_elapsed,
            ..
        }) = &mut self.active_block
        {
            if cid == call_id {
                super::job::settle_label(name, label, result);
                *state = status;
                *slot = Some(result.to_string());
                if !keeps_partial(status, result) {
                    *progress = Progress::default();
                }
                *block_elapsed = elapsed_ms;
                self.flush_active();
                return;
            }
        }
        // The call left the active block when text or reasoning opened one of
        // its own, and waits running: it settles there and is taken once.
        if self.settle_running_step(call_id, status, result.to_string(), elapsed_ms) {
            return;
        }
        // Otherwise it lands as a settled step of its own, in the words its
        // `ToolStart` gave it.
        self.flush_active();
        if let Some(mut tool) = started {
            super::job::settle_label(&tool.name, &mut tool.label, result);
            self.pending_blocks.push(Block::ToolCall {
                call_id: call_id.to_string(),
                name: tool.name,
                label: tool.label,
                args: tool.args,
                status,
                result: Some(result.to_string()),
                progress: Progress::default(),
                elapsed_ms,
            });
        } else {
            // An end with no start has no words to show: the trace counts
            // it among what it could not place.
            tracing::warn!(%call_id, "a tool call ended that never started");
            self.count_unplaced(super::trace::Unplaced::CallEnd);
        }
    }

    /// The tool of the step `call_id` that has not settled yet: the active
    /// block's, or one kept running.
    fn step_name(&self, call_id: &str) -> Option<String> {
        self.running_steps
            .iter()
            .chain(self.active_block.as_ref())
            .find_map(|step| match step {
                Block::ToolCall {
                    call_id: id, name, ..
                } if id == call_id => Some(name.clone()),
                _ => None,
            })
    }

    /// One more step of the turn's work settled, as `status` with `result`:
    /// it counts, and so do the lines it changed when it is an edit or a new
    /// file that went through, read as [`TurnView`](super::TurnView) reads
    /// them.
    fn tally_step(&mut self, name: &str, status: ToolStatus, result: &str) {
        self.live.work.steps += 1;
        if status != ToolStatus::Done {
            return;
        }
        let lines = ToolIdentity::parse(name)
            .and_then(|tool| present::file_change(tool, result))
            .map(|change| change.line_changes());
        if let Some((added, removed)) = lines {
            self.live.work.added += added;
            self.live.work.removed += removed;
        }
    }

    /// A step still running when text, reasoning or another step opens a
    /// block of its own leaves the active block for the running steps rather
    /// than being taken running: its `ToolEnd` takes it once, settled.
    fn park_running_step(&mut self) {
        if matches!(&self.active_block, Some(block) if block.is_running_step()) {
            if let Some(step) = self.active_block.take() {
                self.running_steps.push(step);
            }
        }
    }

    /// The step `call_id` settled with `result` after `elapsed`, if it is one
    /// that was kept running: it leaves to be taken. `false` when no running
    /// step has that id.
    fn settle_running_step(
        &mut self,
        call_id: &str,
        status: ToolStatus,
        result: String,
        elapsed: Option<u64>,
    ) -> bool {
        let Some(at) = self
            .running_steps
            .iter()
            .position(|step| step.call_id() == Some(call_id))
        else {
            return false;
        };
        let mut step = self.running_steps.remove(at);
        if let Block::ToolCall {
            name,
            label,
            status: step_status,
            result: step_result,
            progress,
            elapsed_ms,
            ..
        } = &mut step
        {
            super::job::settle_label(name, label, &result);
            *step_status = status;
            if !keeps_partial(status, &result) {
                *progress = Progress::default();
            }
            *step_result = Some(result);
            *elapsed_ms = elapsed;
        }
        // Whatever is active closes first, so the step lands after it; a step
        // still running there stays live too.
        self.park_running_step();
        self.flush_active();
        self.pending_blocks.push(step);
        true
    }

    /// A call whose permission request came before its start: the frontend
    /// shows it already, and it is settled with the others if the turn stops
    /// or it is denied before its start arrives. Its time counts from `since`
    /// (now when `None`).
    pub fn announce(&mut self, call_id: &str, mut call: Unstarted) {
        call.since.get_or_insert_with(|| self.clock.now());
        self.live.announced.insert(call_id.to_string(), call);
    }

    /// The call `call_id`, announced by its request, while it has not
    /// started.
    #[must_use]
    pub fn announced(&self, call_id: &str) -> Option<&Unstarted> {
        self.live.announced.get(call_id)
    }

    /// Settle `call_id`'s step without its own end, as a failure that says
    /// `why` ([`UnfinishedStep::words`]): in the active block, among the
    /// running steps, or, when its start has not arrived yet, as a new step
    /// drawn from `unstarted` (or from the call announced by its request),
    /// timed from the request. A `ToolStart` or `ToolEnd` that arrives for it
    /// later changes nothing.
    pub fn settle_unfinished(
        &mut self,
        call_id: &str,
        why: UnfinishedStep,
        unstarted: Option<Unstarted>,
    ) {
        if !self.live.settled.insert(call_id.to_string()) {
            return;
        }
        let announced = self.live.announced.remove(call_id);
        self.live.models_own.remove(call_id);
        let unstarted = unstarted.map(|mut call| {
            call.since = call
                .since
                .or(announced.as_ref().and_then(|seen| seen.since));
            call
        });
        let unstarted = unstarted.or(announced);
        if let Some(name) = self
            .step_name(call_id)
            .or_else(|| unstarted.as_ref().map(|call| call.name.clone()))
        {
            self.tally_step(&name, ToolStatus::Error, "");
        }
        self.trace_call_ended(
            call_id,
            NodeStatus::from(why),
            None,
            None,
            unstarted
                .as_ref()
                .map(|call| (call.name.as_str(), &call.label, call.since)),
        );
        let result = present::unfinished_step(why.words());
        let elapsed = self
            .live
            .started
            .remove(call_id)
            .map(|tool| self.clock.elapsed_ms(tool.at));
        if let Some(Block::ToolCall {
            call_id: active,
            status,
            result: settled,
            elapsed_ms,
            ..
        }) = self.active_block.as_mut()
        {
            if active == call_id {
                *status = ToolStatus::Error;
                // What it printed stays: it settled without its output.
                *settled = Some(result);
                *elapsed_ms = elapsed;
                self.flush_active();
                return;
            }
        }
        if self.settle_running_step(call_id, ToolStatus::Error, result.clone(), elapsed) {
            return;
        }
        if let Some(call) = unstarted {
            self.park_running_step();
            self.flush_active();
            self.pending_blocks.push(Block::ToolCall {
                call_id: call_id.to_string(),
                name: call.name,
                label: call.label,
                args: call.args,
                status: ToolStatus::Error,
                result: Some(result),
                progress: Progress::default(),
                elapsed_ms: call.since.map(|since| self.clock.elapsed_ms(since)),
            });
        }
    }

    /// The calls still running, in the order they started: those kept among
    /// the running steps (a step is kept when the next one opens), the
    /// active block's, and the calls announced by their request, each where
    /// its time puts it.
    fn running_call_ids(&self) -> Vec<String> {
        let mut running: Vec<String> = self
            .running_steps
            .iter()
            .filter_map(|step| step.call_id().map(str::to_string))
            .collect();
        if let Some(block) = &self.active_block {
            if block.is_running_step() {
                running.extend(block.call_id().map(str::to_string));
            }
        }
        if self.live.announced.is_empty() {
            return running;
        }
        // A call that has not started starts last among those announced with
        // it; sorted by when each began, stably.
        let mut timed: Vec<(Option<Instant>, String)> = running
            .into_iter()
            .map(|id| (self.live.started.get(&id).map(|call| call.at), id))
            .collect();
        timed.extend(
            self.live
                .announced
                .iter()
                .map(|(id, call)| (call.since, id.clone())),
        );
        timed.sort_by(|first, second| first.0.cmp(&second.0).then_with(|| first.1.cmp(&second.1)));
        timed.into_iter().map(|(_, id)| id).collect()
    }

    /// Every step still running settles without its own end, as a failure
    /// that says `why` ([`UnfinishedStep::Stopped`] when the turn stopped,
    /// [`UnfinishedStep::NoResult`] when it finished), in the order they
    /// started, so none reads `running` once the turn is over.
    pub fn settle_running_steps(&mut self, why: UnfinishedStep) {
        for call_id in self.running_call_ids() {
            self.settle_unfinished(&call_id, why, None);
        }
    }

    /// The person denied `call_id`'s call, which stops the turn. Its step
    /// settles as denied and every other step still running as stopped, all
    /// at once and in the order they started, so the rows read in start order
    /// whichever call was denied. `unstarted` is as for
    /// [`Self::settle_unfinished`]; a call whose start has not arrived started
    /// last.
    pub fn deny(&mut self, call_id: &str, unstarted: Option<Unstarted>) {
        let running = self.running_call_ids();
        let at = running
            .iter()
            .position(|id| id == call_id)
            .unwrap_or(running.len());
        for id in &running[..at] {
            self.settle_unfinished(id, UnfinishedStep::Stopped, None);
        }
        self.settle_unfinished(call_id, UnfinishedStep::Denied, unstarted);
        for id in running.iter().skip(at + 1) {
            self.settle_unfinished(id, UnfinishedStep::Stopped, None);
        }
    }
}

/// Whether a step that ended with `result` keeps the lines it printed while it
/// ran: it failed and its result holds no output (a timeout, a refusal), so
/// they are all there is of it. A result with its data holds the output.
fn keeps_partial(status: ToolStatus, result: &str) -> bool {
    status == ToolStatus::Error
        && serde_json::from_str::<Value>(result)
            .ok()
            .and_then(|parsed| parsed.get("data").cloned())
            .is_none_or(|data| data.is_null())
}

/// The state of a settled step from its result: a failure (a tool's own
/// envelope, the run loop's refusal `{"code":"error","error":…}`, or an
/// external tool's plain `{"error":…}`) is
/// [`ToolStatus::Error`]; the classification is shared with every frontend by
/// [`capabilities_core::is_error_result`].
#[must_use]
pub fn status_of(result: &str) -> ToolStatus {
    if capabilities_core::is_error_result(result) {
        ToolStatus::Error
    } else {
        ToolStatus::Done
    }
}
