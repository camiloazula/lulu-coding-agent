//! The conversation the window shows: the SDK's turn reducer
//! (`agent::turn::Transcript`, the one every frontend reads) and the little
//! the window adds around it: whether a question waits on you, and the clock
//! the turns are timed by.
//!
//! The reducer decides what a turn is (its blocks, steps, drafts, problems
//! and footer); `views::transcript` only draws its `turns()`. It holds no
//! GPUI type, so its tests run without a window.

use std::cell::Cell;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use agent::question::{ApprovalChoice, Prompt};
use agent::turn::{Activity, Block, Live, Transcript, TurnView, UserMessage};
use agent::{AgentEvent, AgentOp};

use crate::clock::Clock;
use crate::pictures::Picture;
use crate::scene::Scene;

/// The scene the running line's critter played when it was last looked at,
/// the word's age then, and when the scene began ([`Conversation::scene_ms`]).
#[derive(Debug, Clone, Copy)]
struct SceneSeen {
    scene: Scene,
    phase_at: Instant,
    began: Instant,
}

/// What applying an event asks of the window beyond a redraw.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    None,
    /// The session was saved: the sidebar reads the list again.
    Saved(String),
}

/// The current session's conversation.
#[derive(Debug, Default)]
pub struct Conversation {
    transcript: Transcript,
    /// A question waits on you; the words name the step it is about.
    pub waiting: Option<String>,
    /// The approval that waits, with what it previews and which choice has
    /// the focus (`agent::question`, the same in every frontend). Set and
    /// cleared with [`Self::waiting`].
    pub question: Option<Prompt>,
    /// The folder a question reads its preview against.
    workspace: PathBuf,
    /// A turn ended since [`Self::take_ended`] last said so.
    ended: bool,
    /// The conversation has a turn for a block to belong to.
    has_turn: bool,
    /// What you said to begin the first turn: the session's name until it is
    /// saved under one.
    first_message: Option<String>,
    /// The last turn ended in a problem (a stop, an early end, a failure),
    /// read once when the turn ended.
    stopped: bool,
    clock: Clock,
    /// The instant a still clock reads, for every turn and event.
    still_at: Option<Instant>,
    /// The images each turn's message carried, by turn: the reducer holds
    /// the words, not the images (`app.md` §9.4). One entry for every turn
    /// the reducer has.
    pictures: Arc<Vec<Vec<Picture>>>,
    /// Since when the critter has played the scene it plays now.
    scene_seen: Cell<Option<SceneSeen>>,
}

impl Conversation {
    /// The folder the session works in: an edit's question previews its file
    /// against it.
    pub fn set_workspace(&mut self, workspace: PathBuf) {
        self.workspace = workspace;
    }

    /// Whether a turn ended since this was last asked: what waited out the
    /// turn (a `!cmd` run) goes into the conversation now, after its rows.
    pub fn take_ended(&mut self) -> bool {
        std::mem::take(&mut self.ended)
    }

    /// Time the turns with `clock`: a still clock makes every turn take no
    /// time, so a render reads the same on every run.
    pub fn set_clock(&mut self, clock: Clock) {
        self.clock = clock;
        self.still_at = (clock == Clock::Still).then(Instant::now);
        // Held still, the wall clock reads the held moment too: a trace says
        // the same time of day on every run.
        if let Some(at) = self.still_at {
            self.transcript
                .set_clock_origin(at, std::time::SystemTime::from(clock.now_utc()));
        }
    }

    /// The instant an event happens at, as the clock reads it.
    pub fn now(&self) -> Instant {
        self.still_at.unwrap_or_else(Instant::now)
    }

    /// What the conversation is doing as a whole, as the reducer says
    /// (`agent::turn::Activity`): the running line over the content shows it.
    /// The sidebar's rows read [`crate::views::SessionView::state`] instead.
    pub fn activity(&self) -> Activity {
        self.transcript.activity(self.question.is_some())
    }

    /// Let `by` pass on a still clock, so a scripted session gives its steps
    /// and its turn the times a screenshot reads (`31ms`, `14s`). The wall
    /// clock passes by itself and ignores this.
    pub fn advance(&mut self, by: Duration) {
        if let Some(at) = &mut self.still_at {
            *at += by;
        }
    }

    /// What the turn does now: its phase, the time it began and the tokens
    /// it has streamed.
    pub fn live(&self) -> &Live {
        &self.transcript.live
    }

    /// How long the running turn has run, as the clock reads it.
    pub fn turn_elapsed_ms(&self) -> Option<u64> {
        let began = self.transcript.live.began.filter(|_| self.running())?;
        Some(
            u64::try_from(self.now().saturating_duration_since(began).as_millis())
                .unwrap_or(u64::MAX),
        )
    }

    /// How long the live line's word has been the same, as the clock reads
    /// it: the glint sweeps from the moment the word changes.
    pub fn phase_ms(&self) -> u64 {
        u64::try_from(
            self.now()
                .saturating_duration_since(self.transcript.live.phase_at)
                .as_millis(),
        )
        .unwrap_or(u64::MAX)
    }

    /// How long the critter on the running line has played `scene`, as the
    /// clock reads it: a scene begins with its word, and also when the call
    /// being written changes to another verb under the same word (`Calling`
    /// is the word of every call, so the reducer keeps the word's age across
    /// them, and the light on it goes on; the critter starts the other tool's
    /// scene from its beginning). Asked as the critter is drawn, so a change
    /// is seen a frame after it was made.
    pub fn scene_ms(&self, scene: Scene) -> u64 {
        let now = self.now();
        let phase_at = self.transcript.live.phase_at;
        let began = match self.scene_seen.get() {
            Some(seen) if seen.scene == scene => seen.began,
            // The same word, another verb: it begins now.
            Some(seen) if seen.phase_at == phase_at => now,
            // A new word: the scene is as old as the word.
            _ => phase_at,
        };
        self.scene_seen.set(Some(SceneSeen {
            scene,
            phase_at,
            began,
        }));
        u64::try_from(now.saturating_duration_since(began).as_millis()).unwrap_or(u64::MAX)
    }

    /// Every step that has started and not ended, with how long it has run.
    pub fn running_calls(&self) -> Vec<(String, u64)> {
        let now = self.now();
        self.transcript
            .started_calls()
            .map(|(call_id, started)| {
                let ms = now.saturating_duration_since(started.at).as_millis();
                (call_id.clone(), u64::try_from(ms).unwrap_or(u64::MAX))
            })
            .collect()
    }

    /// Whether the conversation has any turn, which costs nothing to ask.
    #[must_use]
    pub fn has_turns(&self) -> bool {
        self.has_turn
    }

    /// The first line of what you said to begin the conversation.
    #[must_use]
    pub fn first_message(&self) -> Option<&str> {
        self.first_message.as_deref()
    }

    /// The last turn ended in a problem: `stopped early` in the sidebar.
    #[must_use]
    pub fn stopped(&self) -> bool {
        self.stopped
    }

    /// Remember the words that began the conversation.
    fn remember_first(&mut self, said: &str) {
        if self.first_message.is_none() {
            self.first_message = said.lines().next().map(str::to_string);
        }
    }

    /// A new turn for `prompt`, running.
    pub fn begin(&mut self, prompt: String) {
        self.begin_with(prompt, Vec::new());
    }

    /// A new turn for `prompt` and the images sent with it, running.
    pub fn begin_with(&mut self, prompt: String, pictures: Vec<Picture>) {
        self.leave_question();
        self.stopped = false;
        self.remember_first(&prompt);
        self.has_turn = true;
        let now = self.now();
        self.open_turn(
            Some(UserMessage {
                text: prompt,
                verb_len: None,
            }),
            pictures,
            now,
        );
    }

    /// A turn nobody asked for (`/retry`: the last question again), running.
    pub fn begin_unasked(&mut self) {
        self.leave_question();
        self.has_turn = true;
        let now = self.now();
        self.open_turn(None, Vec::new(), now);
    }

    /// Begin a turn in the reducer and note the images it carries, so that
    /// the two lists stay one entry to a turn.
    fn open_turn(&mut self, message: Option<UserMessage>, pictures: Vec<Picture>, now: Instant) {
        self.transcript.begin_at(message, now);
        Arc::make_mut(&mut self.pictures).push(pictures);
    }

    /// The images each turn's message carried, by turn.
    #[must_use]
    pub fn pictures(&self) -> Arc<Vec<Vec<Picture>>> {
        self.pictures.clone()
    }

    /// Put a saved session's turns into the conversation, settled: each is
    /// what you said, the images it carried and the answer it was saved
    /// with (a `!cmd` saved into its message is a step before it, as it was
    /// live), and what it did as its record (`recorded`, by the run its
    /// messages carry) keeps it; a turn with no record is your words and
    /// the answer alone, and says so (`sessions.md`). Nothing runs.
    pub fn replay(
        &mut self,
        turns: impl IntoIterator<Item = SavedTurn>,
        recorded: &agent::turn::trace::Recorded,
    ) {
        for SavedTurn {
            said,
            pictures,
            runs,
            answer,
            run,
        } in turns
        {
            // The runs saved into the message were shown before it, after
            // the turn before, as they ran: a step of their own.
            self.replay_runs(&runs);
            self.has_turn = true;
            self.remember_first(&said);
            // The reducer opens, fills and settles the turn; its images go in
            // beside it, one entry to a turn like every other.
            self.transcript
                .replay_turn(said, answer, run.as_deref(), recorded);
            Arc::make_mut(&mut self.pictures).push(pictures);
            self.take_all();
        }
    }

    /// The `!cmd` runs a replayed message carried, each as the step it ended
    /// as, the trace's too, where they ran: after the turn before, and
    /// before the first message.
    fn replay_runs(&mut self, runs: &[agent::shell::SavedRun]) {
        for run in runs {
            let block = run.block();
            self.ran_locally(&block);
            self.push_blocks([block]);
        }
    }

    /// The session this conversation is, and the provider of the model it
    /// runs on, as the window knows them: the trace draws a setting of this
    /// session only (`agent::turn::Transcript::follow`).
    pub fn follow(&mut self, session: Option<&str>, provider: Option<&agent::ProviderName>) {
        self.transcript.follow(session, provider);
    }

    /// The call `call_id` the window is about to play (a revert, a commit)
    /// is its own run, drawn as yours (`agent::turn::Transcript::window_run`).
    pub fn window_run(&mut self, call_id: &str) {
        self.transcript.window_run(call_id);
    }

    /// Your own `!cmd` ended as `block`: the trace draws it where it ended
    /// (`agent::turn::Transcript::ran_locally`), before its row is printed.
    pub fn ran_locally(&mut self, block: &Block) {
        let now = self.now();
        self.transcript.ran_locally_at(block, now);
    }

    /// Put `blocks` into the conversation, settled, in order with the rest
    /// (a command's output, a kept aside, a notice). Between turns they
    /// belong to the turn before them.
    pub fn push_blocks(&mut self, blocks: impl IntoIterator<Item = Block>) {
        let mut blocks = blocks.into_iter().peekable();
        if blocks.peek().is_none() {
            return;
        }
        // Before the first turn there is none to belong to: a block that
        // nobody asked for is one of its own, already over.
        if !self.has_turn {
            self.has_turn = true;
            let now = self.now();
            self.open_turn(None, Vec::new(), now);
            self.transcript.finish();
        }
        for block in blocks {
            self.transcript.push(block);
        }
        self.take_all();
    }

    /// Answer the open question with `choice`: the ops to send come back (the
    /// answer, and after a deny the stop). In a turn a deny settles its step
    /// as denied now, through the reducer; outside one (`in_turn` false) there
    /// is no step of a turn to settle, whoever's run asked. `None` with no
    /// question open.
    pub fn answer(&mut self, choice: ApprovalChoice, in_turn: bool) -> Option<Vec<AgentOp>> {
        let prompt = self.question.take()?;
        self.waiting = None;
        let ops = if in_turn {
            let now = self.now();
            prompt.answer_at(choice, &mut self.transcript, now)
        } else {
            AgentOp::answer_approval(prompt.approval_id, choice.answer())
        };
        self.take_all();
        Some(ops)
    }

    /// The question went away without an answer of ours: the turn moved on.
    fn leave_question(&mut self) {
        self.waiting = None;
        self.question = None;
    }

    /// The window keeps every block it is given (the reducer's contract for a
    /// consumer that draws the whole conversation).
    fn take_all(&mut self) {
        for block in self.transcript.take_pending() {
            self.transcript.mark_taken(block);
        }
    }

    /// The reducer, read: what `/copy` picks its answer from
    /// (`agent::commands::plan::copy`).
    pub fn transcript(&self) -> &Transcript {
        &self.transcript
    }

    /// The conversation's trace (`agent::turn::trace`) as the clock reads
    /// now: what still runs has run until then, so a held clock gives fixed
    /// times.
    #[must_use]
    pub fn trace(&self) -> agent::turn::trace::Trace {
        self.transcript.trace_at(self.now())
    }

    /// Turn `turn` (from 0) of [`Self::trace`] alone, read without the
    /// others: the Trace view keeps the turns that ended and reads again the
    /// one that runs.
    #[must_use]
    pub fn trace_turn(&self, turn: usize) -> Option<agent::turn::trace::TraceTurn> {
        self.transcript.trace_turn_at(turn, self.now())
    }

    /// Turn `turn` (from 0) in one line (`Transcript::turn_summary`): what
    /// the turn rail marks and says of it, in either view.
    #[must_use]
    pub fn turn_summary(&self, turn: usize) -> Option<agent::turn::trace::TurnSummary> {
        self.transcript.turn_summary(turn)
    }

    /// The clock the conversation is timed by.
    #[must_use]
    pub const fn clock(&self) -> Clock {
        self.clock
    }

    /// The text request `n` of turn `turn` (from 0) wrote, whole
    /// (`Transcript::request_text`).
    #[must_use]
    pub fn request_text(&self, turn: usize, n: u32) -> Option<String> {
        self.transcript.request_text(turn, n)
    }

    /// What request `n` of turn `turn` (from 0) thought, whole.
    #[must_use]
    pub fn request_thought(&self, turn: usize, n: u32) -> Option<String> {
        self.transcript.request_thought(turn, n)
    }

    /// The message that began turn `turn` (from 0), whole.
    #[must_use]
    pub fn message_of(&self, turn: usize) -> Option<String> {
        self.transcript.message_of(turn)
    }

    /// The answer of turn `turn` (from 0), whole.
    #[must_use]
    pub fn answer_of(&self, turn: usize) -> Option<String> {
        self.transcript.answer_of(turn)
    }

    /// How many turns the conversation has, without reading them.
    #[must_use]
    pub fn turn_count(&self) -> usize {
        self.transcript.turn_count()
    }

    /// A turn runs: the send button is Stop.
    pub fn running(&self) -> bool {
        self.transcript.live.streaming
    }

    /// The conversation's turns, oldest first, as the reducer groups them.
    pub fn turns(&self) -> Vec<TurnView<'_>> {
        self.transcript.turns()
    }

    /// Apply one event of the agent's.
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    pub fn apply(&mut self, event: &AgentEvent) -> Effect {
        match event {
            AgentEvent::SessionSaved { session_id } => {
                // The trace learns the session it follows from it too.
                self.transcript.follow(Some(session_id), None);
                return Effect::Saved(session_id.clone());
            }
            AgentEvent::SessionCleared => {
                self.transcript.clear();
                self.pictures = Arc::default();
                self.has_turn = false;
                self.first_message = None;
                self.stopped = false;
                self.leave_question();
                return Effect::None;
            }
            AgentEvent::ApprovalRequest {
                approval_id,
                tool_name,
                args,
                label,
                call_id,
                session_rule,
                findings,
            } => {
                // The card and the step name the call by the arguments that
                // would run, never by the tool's id: the request says them
                // itself, so neither waits on the rewrite (the reducer renames
                // the step from it).
                self.waiting = Some(
                    format!("{} {}", label.verb, target_words(&label.target))
                        .trim()
                        .to_string(),
                );
                let prompt = Prompt::new(
                    *approval_id,
                    tool_name.clone(),
                    args.clone(),
                    session_rule.clone(),
                    &self.workspace,
                )
                .with_label(label.clone())
                .with_findings(findings.clone())
                .with_call_id(call_id.clone());
                self.question = Some(prompt);
                let now = self.now();
                self.transcript.apply_at(event, now);
                return Effect::None;
            }
            // A start that comes after the question about its call is not
            // the turn moving on (the agent sends a call's start before it
            // asks), and the question already names the call by what would
            // run.
            AgentEvent::ToolStart { call_id, .. }
                if self
                    .question
                    .as_ref()
                    .is_some_and(|q| q.call_id.as_deref() == Some(call_id.as_str())) => {}
            AgentEvent::ToolStart { .. }
            | AgentEvent::ToolEnd { .. }
            | AgentEvent::TurnIdle
            | AgentEvent::Error { .. } => self.leave_question(),
            _ => {}
        }
        let now = self.now();
        let applied = self.transcript.apply_at(event, now);
        self.take_all();
        if matches!(event, AgentEvent::TurnIdle) {
            // Read once, as the turn ends: asking the reducer for its turns
            // costs the whole conversation.
            self.stopped = self
                .transcript
                .turns()
                .last()
                .is_some_and(|turn| turn.problem.is_some());
        }
        if applied.finished {
            self.leave_question();
            self.ended = true;
        }
        Effect::None
    }
}

/// One turn of a saved transcript: what you said, the images that went with
/// it, the `!cmd` runs saved into it and the answer.
#[derive(Debug, Clone, Default)]
pub struct SavedTurn {
    /// The words you typed, with nothing attached.
    pub said: String,
    pub pictures: Vec<Picture>,
    /// The runs that went with the message: each is shown as a step before
    /// it, as it was live.
    pub runs: Vec<agent::shell::SavedRun>,
    pub answer: String,
    /// The run its messages carry: what its record is kept under.
    pub run: Option<String>,
}

/// The turns a saved transcript holds, as `agent::turn::saved_turn` reads them,
/// with the images of each as pictures.
pub fn saved_turns(messages: &[agent::model::Message]) -> Vec<SavedTurn> {
    agent::turn::saved_turn::turns(messages)
        .into_iter()
        .map(|turn| SavedTurn {
            said: turn.said,
            pictures: Picture::all(&turn.images),
            runs: turn.runs,
            answer: turn.answer,
            run: turn.run,
        })
        .collect()
}

/// [`saved_turns`] for a reader of the words alone (a search hit's place in
/// a session): the turns with no pictures made.
pub fn saved_words(messages: &[agent::model::Message]) -> Vec<SavedTurn> {
    agent::turn::saved_turn::turns(messages)
        .into_iter()
        .map(|turn| SavedTurn {
            said: turn.said,
            pictures: Vec::new(),
            runs: turn.runs,
            answer: turn.answer,
            run: turn.run,
        })
        .collect()
}

/// A step's target in words: a path as the call gave it, or the text.
pub fn target_words(target: &agent::model::LabelTarget) -> String {
    match target {
        agent::model::LabelTarget::None => String::new(),
        agent::model::LabelTarget::Path(text) | agent::model::LabelTarget::Text(text) => {
            text.clone()
        }
    }
}

#[cfg(test)]
mod tests;
