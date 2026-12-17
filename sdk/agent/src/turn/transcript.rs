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

use std::collections::HashMap;
use std::time::{Instant, SystemTime};

use super::draft::ReplySoFar;
use super::release::TakenBlock;
use super::step_calls::StepCalls;
use super::trace::{TraceBook, TraceLog};
use super::turns::TurnMark;
use super::{Activity, Block, Failure, Phase, Redo, TurnStop, UnfinishedStep};
use crate::{present, AgentErrorSource, AgentEvent};

#[cfg(test)]
mod state_text;

/// What the person said to begin a turn: the block that opens it.
#[derive(Debug, Clone)]
pub struct UserMessage {
    pub text: String,
    /// The chars of the known `/command` it starts with, decided where the
    /// command set is.
    pub verb_len: Option<usize>,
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
    pub(super) thinking_began: Option<Instant>,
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
    /// The turn's calls, by call id, and the work they have done.
    pub(super) calls: StepCalls,
    /// The reply the run is writing, the turn it began in, and what of an
    /// incomplete turn's answer was narration.
    pub reply_so_far: ReplySoFar,
    pub(super) next_id: u64,
    pub(super) taken_cap: usize,
    /// When an event is applied, and the wall-clock time a turn began.
    pub(super) clock: TurnClock,
    /// Taken blocks dropped past the cap: the stream index of the first one
    /// kept.
    pub(super) dropped: usize,
    pub(super) marks: Vec<TurnMark>,
    /// The lines each settled edit added and removed (`None`: the call left
    /// no file to compare), by its call (an engine may number its calls from
    /// the start in each reply): reading them is a parse and a diff
    /// of the file, and [`Transcript::turns`] is asked again after every
    /// event.
    pub(super) line_counts: LineCounts,
    /// What the trace's recorder keeps across turns: the ids given out, the
    /// active part, the session followed, the window's own runs.
    pub(super) book: TraceBook,
    /// What the conversation's requests were sent.
    pub(super) sent: super::trace::SentLedger,
    /// What happened before the conversation's first turn (a model
    /// switch, a setting, your own `!cmd`), for the trace: the first turn
    /// takes it when it begins.
    pub(super) early: Option<TraceLog>,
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
            calls: StepCalls::default(),
            reply_so_far: ReplySoFar::default(),
            next_id: 0,
            taken_cap: usize::MAX,
            clock: TurnClock::new(),
            dropped: 0,
            marks: Vec::new(),
            line_counts: std::sync::Mutex::default(),
            book: TraceBook::default(),
            sent: super::trace::SentLedger::default(),
            early: None,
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

    /// What the conversation is doing now ([`Activity::of`]).
    pub fn activity(&self, question_open: bool) -> Activity {
        Activity::of(self, question_open)
    }

    /// Keep at most `limit` taken blocks, the oldest dropping first.
    pub fn set_taken_cap(&mut self, limit: usize) {
        self.taken_cap = limit;
        self.trim_taken();
    }

    // ------------------------------------------------------------------
    // Local blocks and what the consumer takes.

    /// A block the frontend adds itself (the person's message, a command's
    /// output): settled at once, in order with the rest.
    pub fn push(&mut self, block: Block) {
        self.pending_blocks.push(block);
    }

    // ------------------------------------------------------------------
    // Events.

    /// Apply one event of the turn.
    pub fn apply(&mut self, event: &AgentEvent) -> Applied {
        let mut applied = Applied::default();
        // When the event happened, for the trace. A question about a call
        // settled already (denied, stopped) asks nothing.
        if !matches!(
            event,
            AgentEvent::ApprovalRequest { call_id, .. } if self.calls.settled.contains(call_id)
        ) {
            self.trace_event(event);
        }
        applied.phase = self.move_phase(event);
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
                self.apply_incomplete(ending);
                applied.redo = Some(self.live.redo);
            }
            AgentEvent::ToolStart { .. } => applied.started = self.apply_call(event),
            AgentEvent::ToolArgsRewritten { .. } => applied.started = self.apply_call(event),
            AgentEvent::ApprovalRequest { .. } => applied.started = self.apply_call(event),
            AgentEvent::ToolProgress { .. } => applied.started = self.apply_call(event),
            AgentEvent::ToolEnd { .. } => applied.started = self.apply_call(event),
            AgentEvent::UsageUpdate { output_tokens, .. } => {
                self.live.out_tokens = *output_tokens;
                applied.out_tokens = Some(*output_tokens);
            }
            // Model output is complete: flush the answer and add the footer,
            // but the turn is not over until `TurnIdle`.
            AgentEvent::Done {
                input_tokens,
                output_tokens,
            } => self.apply_done(*input_tokens, *output_tokens),
            AgentEvent::TurnIdle => {
                self.finish();
                applied.finished = true;
            }
            AgentEvent::Error { message, source } => {
                if self.apply_failed(message, *source) {
                    applied.redo = Some(self.live.redo);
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
                applied.reprint = self.apply_repeat_cut(*dropped, *bytes);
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

    /// What the turn does now (§7), moved by `event`: the phase and when its
    /// word last changed. `None`: a start or an end for a call settled
    /// already (a deny, a stop) says nothing of it, and the phase stays.
    fn move_phase(&mut self, event: &AgentEvent) -> Option<(Phase, Instant)> {
        let settled = matches!(
            event,
            AgentEvent::ToolStart { call_id, .. } | AgentEvent::ToolEnd { call_id, .. }
                if self.calls.settled.contains(call_id)
        );
        if settled {
            return None;
        }
        let tools_running = match event {
            AgentEvent::ToolEnd { call_id, .. } => {
                self.calls.started.keys().any(|id| id != call_id)
            }
            _ => !self.calls.started.is_empty(),
        };
        let next = self.live.phase.clone().after(event, tools_running);
        self.set_phase(next);
        Some((self.live.phase.clone(), self.live.phase_at))
    }

    /// One of the five events that name a call: its start, a rewrite of its
    /// arguments, its question, its output, its end. A call settled already
    /// (a deny, a stop) takes none of them. Answers the call whose step the
    /// event started ([`Applied::started`]).
    fn apply_call(&mut self, event: &AgentEvent) -> Option<String> {
        let mut started = None;
        match event {
            AgentEvent::ToolStart {
                name,
                label,
                args,
                call_id,
            } if !self.calls.settled.contains(call_id) => {
                self.start_step(name, label, args, call_id);
                started = Some(call_id.clone());
            }
            AgentEvent::ToolArgsRewritten {
                call_id,
                label,
                args,
            } if !self.calls.settled.contains(call_id) => {
                self.rewrite_step(call_id, label, args, true);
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
            } if !self.calls.settled.contains(call_id) => {
                self.rewrite_step(call_id, label, args, false);
            }
            AgentEvent::ToolProgress {
                call_id,
                chunk,
                spent,
            } if !self.calls.settled.contains(call_id) => {
                self.progress_step(call_id, chunk, *spent);
            }
            AgentEvent::ToolEnd {
                call_id,
                result,
                held,
            } if !self.calls.settled.contains(call_id) => {
                self.end_step(call_id, result, *held);
            }
            // One of the five for a call settled already, which says nothing;
            // `apply` sends no other event here.
            _ => {}
        }
        started
    }

    /// The model stopped before finishing (`TurnIncomplete`): the problem
    /// closes the turn's work, and `enter` offers to resume while a recovery
    /// is left ([`Live::redo`]).
    fn apply_incomplete(&mut self, ending: &crate::TurnIncomplete) {
        self.settle_running_steps(UnfinishedStep::NoResult);
        self.flush_active();
        // The text since the last call was the model saying what it
        // would do ([`Transcript::take_narration`]); `/copy` takes the
        // last answer, and the narration is not one.
        self.reply_so_far.narration_solid = present::solid_bytes(self.run_text());
        self.reply_so_far.last_response.clear();
        self.reply_so_far.copy_continues = false;
        self.live.redo = (!ending.recovery_spent).then_some(Redo::Resume);
        self.live.stopped = Some(TurnStop::Failed);
        self.pending_blocks.push(Block::Incomplete {
            ending: ending.clone(),
        });
    }

    /// The model's output is complete (`Done`): the answer settles and the
    /// footer follows it.
    fn apply_done(&mut self, input_tokens: u32, output_tokens: u32) {
        // A step that lost its end settles above the footer.
        self.settle_running_steps(UnfinishedStep::NoResult);
        self.flush_active();
        let elapsed = self
            .live
            .began
            .map_or(0, |began| self.clock.elapsed_ms(began));
        if input_tokens > 0 || output_tokens > 0 || elapsed > 0 {
            self.pending_blocks.push(Block::Stats {
                in_tok: input_tokens,
                out_tok: output_tokens,
                elapsed_ms: elapsed,
                work: self.calls.work,
            });
        }
    }

    /// The turn stopped on an `Error`: the block that says why closes its
    /// work. Answers whether it failed: a failure sets what `enter` offers
    /// ([`Live::redo`]), and the person's own cancel sets nothing.
    fn apply_failed(&mut self, message: &str, source: AgentErrorSource) -> bool {
        self.settle_running_steps(UnfinishedStep::Stopped);
        self.flush_active();
        // A user-initiated cancel arrives on this channel too, but
        // it is not a failure: it closes the turn in place of the
        // footer.
        let failure = match source {
            AgentErrorSource::Cancel => {
                let elapsed_ms = self
                    .live
                    .began
                    .map_or(0, |began| self.clock.elapsed_ms(began));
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
                message: message.to_string(),
            });
            // Only a failed run is worth running again: a
            // session-layer failure would fail the same way.
            self.live.redo = failure.worth_retrying().then_some(Redo::TryAgain);
            self.live.stopped = Some(TurnStop::Failed);
        }
        failure.is_some()
    }

    /// The reply began repeating itself and was stopped (`RepeatCut`): the
    /// loop's last `bytes` come off the reply and a notice says `dropped`.
    /// Answers whether the cut reached blocks the consumer had taken
    /// ([`Applied::reprint`]).
    fn apply_repeat_cut(&mut self, dropped: usize, bytes: usize) -> bool {
        self.flush_active();
        let run = self.run_text().to_string();
        let mut kept = run.clone();
        present::drop_tail(&mut kept, bytes);
        let looped = present::solid_bytes(&run[kept.len()..]);
        self.reply_so_far.last_response = kept;
        // The loop is the last `bytes` of the text streamed. Where
        // that text is all still here it is cut by those bytes, its
        // indentation with it; what a consumer took (and trimmed) is
        // found by its non-whitespace bytes.
        let mut reprint = false;
        if !self.cut_untaken_tail(bytes, &run) && looped > 0 {
            reprint = self.collapse_tail(Some(looped), None);
        }
        self.pending_blocks.push(Block::System {
            text: present::repeat_cut(dropped),
        });
        reprint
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
}
