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

use agent::question::{Choice, Prompt};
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
    /// The sidebar's rows read [`crate::views::Workspace::state`] instead.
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
            let read = run.as_deref().is_some_and(|run| {
                self.transcript
                    .replay_recorded(said.clone(), answer.clone(), run, recorded)
            });
            if !read {
                self.transcript.replay_saved(said, answer);
            }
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
    pub fn answer(&mut self, choice: Choice, in_turn: bool) -> Option<Vec<AgentOp>> {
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
                // itself, so a rewrite still on its way cannot leave either
                // stale (the reducer renames the step from it).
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
            // The agent asks before it starts a call it gates: the step the
            // question is about starting is not the turn moving on, and the
            // question already names the call by what would run.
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

/// The turns a saved transcript holds, as `agent::turn::saved` reads them,
/// with the images of each as pictures.
pub fn saved_turns(messages: &[agent::model::Message]) -> Vec<SavedTurn> {
    agent::turn::saved::turns(messages)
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
    agent::turn::saved::turns(messages)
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
mod tests {
    use agent::turn::ToolStatus;
    use agent::AgentErrorSource;

    use super::*;

    fn text(data: &str) -> AgentEvent {
        AgentEvent::TextDelta {
            data: data.to_string(),
        }
    }

    fn step(call: &str) -> AgentEvent {
        AgentEvent::ToolStart {
            name: "read".to_string(),
            label: agent::ToolLabel {
                verb: "Read".to_string(),
                target: agent::model::LabelTarget::Path("src/lib.rs".to_string()),
            },
            args: serde_json::json!({"path": "src/lib.rs"}),
            call_id: call.to_string(),
        }
    }

    fn calling(verb: &str) -> AgentEvent {
        AgentEvent::ToolCalling {
            verb: Some(verb.to_string()),
        }
    }

    /// A second call being written under the same word (`Calling`) with
    /// another verb is another scene: the critter starts its loop again, as
    /// the prototype does, while the word's own age (the light on it) goes
    /// on; a new word begins its scene with the word.
    #[test]
    fn a_call_with_another_verb_starts_the_critters_scene_again() {
        use crate::scene::{Scene, Tool};
        let (read, edit) = (Scene::Calling(Tool::Read), Scene::Calling(Tool::Edit));
        let mut conversation = Conversation::default();
        conversation.set_clock(Clock::Still);
        conversation.begin("q".to_string());
        assert_eq!(conversation.scene_ms(Scene::Reading), 0);
        conversation.advance(Duration::from_millis(400));
        assert_eq!(conversation.scene_ms(Scene::Reading), 400);

        conversation.apply(&calling("Read"));
        assert_eq!(
            conversation.scene_ms(read),
            0,
            "a new word: the scene is as old as the word"
        );
        conversation.advance(Duration::from_millis(1_000));
        assert_eq!(conversation.scene_ms(read), 1_000);
        assert_eq!(
            conversation.scene_ms(read),
            1_000,
            "asking again changes nothing"
        );

        conversation.apply(&calling("Edit"));
        assert_eq!(conversation.phase_ms(), 1_000, "the word's age goes on");
        assert_eq!(conversation.scene_ms(edit), 0, "the pencil's scene begins");
        conversation.advance(Duration::from_millis(500));
        assert_eq!(conversation.scene_ms(edit), 500);
        assert_eq!(conversation.phase_ms(), 1_500);

        // Another word begins its scene with the word.
        conversation.apply(&AgentEvent::TextDelta {
            data: "done".to_string(),
        });
        conversation.advance(Duration::from_millis(100));
        assert_eq!(conversation.scene_ms(Scene::Writing), 100);
    }

    /// The question about reading `path`, named as the run names it.
    fn ask(call: &str, path: &str) -> AgentEvent {
        let args = serde_json::json!({ "path": path });
        AgentEvent::ApprovalRequest {
            approval_id: 1,
            tool_name: "read".to_string(),
            label: agent::capabilities_core::tool_label("read", &args),
            args,
            call_id: call.to_string(),
            session_rule: None,
            findings: Vec::new(),
        }
    }

    /// A gate rewrote the call and its question arrived before the rewrite:
    /// the card, the waiting words and the step all name the call by the
    /// arguments that would run.
    #[test]
    fn a_question_that_overtakes_a_rewrite_is_never_stale() {
        let mut conversation = Conversation::default();
        conversation.begin("q".to_string());
        conversation.apply(&step("c"));
        conversation.apply(&ask("c", "docs/lib.rs"));
        let question = conversation.question.as_ref().expect("asked");
        assert_eq!(question.label.text(), "Read docs/lib.rs");
        assert_eq!(conversation.waiting.as_deref(), Some("Read docs/lib.rs"));
        let started = conversation.transcript.started("c").expect("running");
        assert_eq!(started.label.text(), "Read docs/lib.rs");
        assert_eq!(started.args["path"], "docs/lib.rs");
    }

    /// The words of the Setting nodes the trace draws, in every turn.
    fn settings_drawn(conversation: &Conversation) -> Vec<String> {
        conversation
            .trace()
            .turns
            .iter()
            .flat_map(|turn| turn.nodes.iter().map(move |node| (turn, node)))
            .filter_map(|(turn, node)| match &node.kind {
                agent::turn::trace::NodeKind::Setting(_) => Some(turn.words(node).word),
                _ => None,
            })
            .collect()
    }

    fn kept(session: &str, provider: Option<&str>) -> AgentEvent {
        AgentEvent::SessionSettingKept {
            session_id: session.to_string(),
            name: "effort".to_string(),
            value: "high".to_string(),
            provider: provider.map(|name| agent::ProviderName::new(name).expect("a name")),
        }
    }

    fn changed(session: &str) -> AgentEvent {
        AgentEvent::SessionSettingChanged {
            session_id: session.to_string(),
            name: "mode".to_string(),
            value: "bypass".to_string(),
            was: Some("auto".to_string()),
        }
    }

    fn finish(conversation: &mut Conversation) {
        conversation.apply(&AgentEvent::Done {
            input_tokens: 1,
            output_tokens: 1,
        });
        conversation.apply(&AgentEvent::TurnIdle);
    }

    /// Through the window's own path: the session saved names the session
    /// the trace follows, so another session's setting (an agent keeps one
    /// for each session that chose nothing) is not drawn; after `/clear` it
    /// still is not; and a setting kept for another provider's model is not
    /// this session's.
    #[test]
    fn the_trace_draws_this_sessions_settings_only() {
        let mut conversation = Conversation::default();
        conversation.begin("q".to_string());
        finish(&mut conversation);
        conversation.apply(&AgentEvent::SessionSaved {
            session_id: "mine".to_string(),
        });
        conversation.apply(&changed("theirs"));
        conversation.apply(&kept("theirs", None));
        conversation.apply(&changed("mine"));
        assert_eq!(settings_drawn(&conversation), ["Mode changed"]);

        // `/clear`: the session's boundary, then the conversation cleared.
        conversation.apply(&AgentEvent::SessionReset {
            session_id: "mine".to_string(),
        });
        conversation.apply(&AgentEvent::SessionCleared);
        conversation.begin("again".to_string());
        conversation.apply(&kept("theirs", None));
        assert!(settings_drawn(&conversation).is_empty(), "still not theirs");

        // On a model of provider `a`: a kept effort for `b` is not this
        // session's, one for `a` is.
        let a = agent::ProviderName::new("a").expect("a name");
        conversation.follow(Some("mine"), Some(&a));
        conversation.apply(&kept("mine", Some("b")));
        conversation.apply(&kept("mine", Some("a")));
        assert_eq!(settings_drawn(&conversation), ["Effort kept"]);
    }

    /// A revert and a commit from the Changes tab between turns are the
    /// window's own runs: drawn after the turn, as your own `!cmd` is, and
    /// nothing is said to be unplaced.
    #[test]
    fn a_revert_and_a_commit_between_turns_are_nodes() {
        use crate::review;
        let mut conversation = Conversation::default();
        conversation.begin("q".to_string());
        finish(&mut conversation);
        conversation.window_run("revert-1");
        conversation.apply(&review::revert_started("revert-1", "src/lib.rs"));
        conversation.apply(&review::revert_ended(
            "revert-1",
            agent::capabilities_core::ChangeKind::Modified,
            &Ok(()),
        ));
        conversation.window_run("shell-2");
        conversation.apply(&review::shell_started(
            "shell-2",
            "git commit -m x",
            "commit x",
        ));
        conversation.apply(&review::shell_ended(
            "shell-2",
            Ok(r#"{"code":"ok","summary":"done"}"#.to_string()),
        ));
        let trace = conversation.trace();
        let turn = &trace.turns[0];
        let yours: Vec<String> = turn
            .nodes
            .iter()
            .filter_map(|node| match &node.kind {
                agent::turn::trace::NodeKind::Tool(call) if call.yours => {
                    Some(call.call.id.clone())
                }
                _ => None,
            })
            .collect();
        assert_eq!(yours, ["revert-1", "shell-2"]);
        assert!(
            !turn
                .nodes
                .iter()
                .any(|node| matches!(node.kind, agent::turn::trace::NodeKind::Unplaced(_))),
            "nothing unplaced"
        );
    }

    /// The blocks of the last turn after the person's message.
    fn after_message(conversation: &Conversation) -> Vec<Block> {
        let turns = conversation.turns();
        turns
            .last()
            .unwrap()
            .blocks
            .iter()
            .skip(1)
            .map(|block| (*block).clone())
            .collect()
    }

    #[test]
    fn a_streamed_answer_is_one_text_block_and_the_turn_ends_idle() {
        let mut conversation = Conversation::default();
        conversation.begin("hello".to_string());
        assert!(conversation.running());
        conversation.apply(&text("Hi"));
        conversation.apply(&text(", **there**."));
        conversation.apply(&AgentEvent::Done {
            input_tokens: 2_400,
            output_tokens: 310,
        });
        assert_eq!(
            conversation.apply(&AgentEvent::SessionSaved {
                session_id: "s-1".to_string()
            }),
            Effect::Saved("s-1".to_string())
        );
        conversation.apply(&AgentEvent::TurnIdle);
        assert!(!conversation.running());
        let turns = conversation.turns();
        assert_eq!(turns.len(), 1);
        assert_eq!(turns[0].message, Some("hello"));
        assert!(turns[0].done);
        let blocks = after_message(&conversation);
        assert!(
            matches!(&blocks[0], Block::Text { text } if text == "Hi, **there**."),
            "{blocks:?}"
        );
        assert!(blocks.iter().any(|block| matches!(
            block,
            Block::Stats {
                in_tok: 2_400,
                out_tok: 310,
                ..
            }
        )));
    }

    #[test]
    fn a_failed_step_and_a_failed_run_read_as_the_reducer_says() {
        let mut conversation = Conversation::default();
        conversation.begin("read it".to_string());
        conversation.apply(&step("a"));
        conversation.apply(&AgentEvent::ToolEnd {
            call_id: "a".to_string(),
            result: "{\"code\":\"error\",\"error\":\"no such file\"}".to_string(),
            held: None,
        });
        conversation.apply(&AgentEvent::Error {
            message: "connection refused".to_string(),
            source: AgentErrorSource::Run,
        });
        let blocks = after_message(&conversation);
        assert!(blocks.iter().any(|block| matches!(
            block,
            Block::ToolCall {
                status: ToolStatus::Error,
                ..
            }
        )));
        assert!(blocks
            .iter()
            .any(|block| matches!(block, Block::Failed { .. })));
    }

    #[test]
    fn a_question_names_its_step_and_waits_until_the_turn_moves_on() {
        let mut conversation = Conversation::default();
        conversation.begin("q".to_string());
        conversation.apply(&step("c"));
        conversation.apply(&ask("c", "src/lib.rs"));
        assert_eq!(conversation.waiting.as_deref(), Some("Read src/lib.rs"));
        conversation.apply(&AgentEvent::TurnIdle);
        assert_eq!(conversation.waiting, None);
    }

    /// A saved session whose second turn has a record shows that turn as it
    /// ran (its steps, its time, its graph) and the first, with none, as
    /// your words and the answer; turns are matched to the record by the
    /// run their messages carry.
    #[test]
    fn a_saved_turn_with_a_record_shows_its_steps() {
        use agent::model::Message;

        let mut live = Conversation::default();
        live.begin("first".to_string());
        live.apply(&text("One."));
        live.apply(&AgentEvent::TurnIdle);
        live.begin("second".to_string());
        live.apply(&step("c"));
        live.apply(&AgentEvent::ToolEnd {
            call_id: "c".to_string(),
            result: r#"{"code":"ok","data":{"lines":3}}"#.to_string(),
            held: None,
        });
        live.apply(&text("Two."));
        live.apply(&AgentEvent::TurnIdle);
        let recorded = agent::turn::trace::Recorded::of(live.transcript(), &["r1", "r2"]);
        let run = |message: Message, run: &str| message.stamped(Some(&Arc::from(run)), None);
        let messages = [
            Message::user("first"),
            Message::assistant_text("One."),
            run(Message::user("second"), "r2"),
            run(Message::assistant_text("Two."), "r2"),
        ];
        let turns = saved_turns(&messages);
        assert_eq!(turns[1].run.as_deref(), Some("r2"));
        let mut back = Conversation::default();
        back.replay(turns, &recorded);
        let shown = back.turns();
        assert!(shown[0].saved && !shown[1].saved);
        assert_eq!((shown[0].steps, shown[1].steps), (0, 1));
        assert!(shown[1].elapsed_ms.is_some());
        let trace = back.transcript().trace();
        assert_eq!(trace.turns[0].nodes.len(), 2, "your words and the answer");
        assert!(trace.turns[1].nodes.len() > 2, "{:?}", trace.turns[1].nodes);
        assert!(!trace.turns[1].saved);
    }

    #[test]
    fn a_saved_session_is_replayed_as_settled_turns() {
        use agent::model::Message;

        let messages = [
            Message::system("the prompt"),
            Message::user("what does the bridge do?"),
            Message::assistant_text("It hands calls to the runtime."),
            Message::user("and events?"),
            Message::assistant_text("They come back over a channel."),
        ];
        let turns = saved_turns(&messages);
        assert_eq!(turns.len(), 2);
        let mut conversation = Conversation::default();
        conversation.replay(turns, &agent::turn::trace::Recorded::default());
        assert!(!conversation.running());
        let shown = conversation.turns();
        assert_eq!(shown.len(), 2);
        assert_eq!(shown[0].message, Some("what does the bridge do?"));
        assert!(shown.iter().all(|turn| turn.done));
        assert!(shown[1].blocks.iter().any(|block| matches!(
            block,
            Block::Text { text } if text == "They come back over a channel."
        )));
        // Every replayed turn is the reducer's and says it shows the words
        // only; the images' list keeps one entry to a turn, before and after a
        // live turn begins.
        assert!(shown.iter().all(|turn| turn.saved));
        assert_eq!(conversation.pictures().len(), conversation.turns().len());
        conversation.begin("and now?".to_string());
        assert!(!conversation.turns()[2].saved, "a live turn is not marked");
        assert_eq!(conversation.pictures().len(), conversation.turns().len());
    }

    /// A saved run, as the text it is sent in with the next message.
    fn saved_run(command: &str, output: &str) -> agent::model::Part {
        let run = agent::shell::Run {
            block: agent::shell::local_tool_block(
                agent::turn::LOCAL_RUN,
                serde_json::json!({ "value": command }),
                ToolStatus::Done,
                output,
                None,
            ),
            during_turn: false,
            printed: false,
        };
        agent::model::Part::Text {
            content: run.for_model(1_000).into(),
        }
    }

    /// A `!cmd` saved into a message is no part of what you said: the bubble
    /// holds your words, and the run is the step it was live, after the turn
    /// before and above the message that carried it.
    #[test]
    fn a_saved_run_is_a_step_before_the_message_it_went_with() {
        use agent::model::{Message, Part, Role};

        let messages = [
            Message::user("first?"),
            Message::assistant_text("One."),
            Message::new(
                Role::User,
                vec![
                    Part::Text {
                        content: "what is in src?".into(),
                    },
                    saved_run("ls src", "a.rs\nb.rs"),
                ],
            ),
            Message::assistant_text("Two files."),
        ];
        let turns = saved_turns(&messages);
        assert_eq!(turns[1].said, "what is in src?");
        assert_eq!(turns[1].runs.len(), 1);
        let mut conversation = Conversation::default();
        conversation.replay(turns, &agent::turn::trace::Recorded::default());

        let shown = conversation.turns();
        assert_eq!(shown.len(), 2, "a run is no turn of its own");
        assert_eq!(shown[1].message, Some("what is in src?"));
        let said = |turn: &TurnView<'_>| {
            turn.blocks
                .iter()
                .filter_map(|block| match block {
                    Block::UserBar { text, .. } | Block::Text { text } => Some(text.clone()),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(said(&shown[1]), ["what is in src?", "Two files."]);
        // The step is the first turn's tail, kept with it after its end.
        let step = shown[0].blocks.last().expect("a tail");
        assert!(matches!(
            step,
            Block::ToolCall { name, args, status: ToolStatus::Done, .. }
                if name == agent::turn::LOCAL_RUN && args["value"] == "ls src"
        ));
        assert_eq!(shown[0].body, shown[0].blocks.len() - 1, "not its work");
        assert_eq!(shown[0].steps, 0);
        assert_eq!(conversation.pictures().len(), shown.len());
    }

    /// A run saved into the first message has no turn before it: it is a step
    /// of its own above the message, as it was live.
    #[test]
    fn a_run_saved_into_the_first_message_leads_the_conversation() {
        use agent::model::{Message, Part, Role};

        let messages = [
            Message::new(
                Role::User,
                vec![
                    Part::Text {
                        content: "what is here?".into(),
                    },
                    saved_run("pwd", "/work"),
                ],
            ),
            Message::assistant_text("A project."),
        ];
        let mut conversation = Conversation::default();
        conversation.replay(
            saved_turns(&messages),
            &agent::turn::trace::Recorded::default(),
        );
        let shown = conversation.turns();
        assert_eq!(shown.len(), 2);
        assert_eq!(shown[0].message, None);
        assert!(matches!(
            shown[0].blocks.last(),
            Some(Block::ToolCall { name, .. }) if name == agent::turn::LOCAL_RUN
        ));
        assert_eq!(shown[1].message, Some("what is here?"));
        assert_eq!(conversation.pictures().len(), shown.len());
    }

    /// A user message with an image, as the agent records it
    /// (`Message::user_with_images`, `sdk/agent/src/conversation.rs`).
    fn with_image(text: &str, data: &str) -> agent::model::Message {
        agent::model::Message::user_with_images(
            text,
            vec![agent::model::Part::Image {
                media_type: "image/png".to_string(),
                data: data.into(),
            }],
        )
    }

    #[test]
    fn a_turn_keeps_the_images_its_message_carried() {
        let image = agent::model::Part::Image {
            media_type: "image/png".to_string(),
            data: "AAAA".into(),
        };
        let mut conversation = Conversation::default();
        conversation.begin("plain".to_string());
        conversation.begin_with("see [Image #1]".to_string(), Picture::all(&[image]));
        conversation.begin_unasked();
        let pictures = conversation.pictures();
        assert_eq!(
            pictures.len(),
            conversation.turns().len(),
            "one entry a turn"
        );
        assert!(pictures[0].is_empty());
        assert_eq!(pictures[1].len(), 1);
        assert!(pictures[2].is_empty(), "a turn nobody asked for has none");
        conversation.apply(&AgentEvent::SessionCleared);
        assert!(conversation.pictures().is_empty());
    }

    #[test]
    fn a_saved_message_replays_with_its_images() {
        use agent::model::Message;

        let messages = [
            Message::system("the prompt"),
            with_image("what is wrong in [Image #1]?", "AAAA"),
            Message::assistant_text("The margin."),
            // An image sent alone has no words.
            with_image("", "BBBB"),
            Message::assistant_text("A diagram."),
            Message::user("and now?"),
            Message::assistant_text("Nothing."),
        ];
        let turns = saved_turns(&messages);
        assert_eq!(turns.len(), 3);
        assert_eq!(turns[0].pictures.len(), 1);
        assert_eq!(turns[1].said, "");
        assert_eq!(turns[1].pictures.len(), 1);
        assert!(turns[2].pictures.is_empty());
        let mut conversation = Conversation::default();
        conversation.replay(turns, &agent::turn::trace::Recorded::default());
        let pictures = conversation.pictures();
        assert_eq!(
            pictures.len(),
            conversation.turns().len(),
            "one entry for every turn the reducer has, or a later turn draws another's images"
        );
        assert_eq!(pictures.len(), 3);
        assert_eq!(pictures.iter().map(Vec::len).collect::<Vec<_>>(), [1, 1, 0]);
        assert_ne!(pictures[0][0].hash_now(), pictures[1][0].hash_now());
    }

    /// A session saves an image part with its message and gives it back:
    /// what `/resume` reads is what the agent saved, through the memory
    /// capability's own store.
    #[test]
    fn a_saved_session_gives_its_image_parts_back() {
        use agent::model::Message;

        let home = tempfile::tempdir().unwrap();
        let storage = agent::StorageDirs::at(home.path());
        let memory = capability_memory::MemoryCapability::in_storage(&storage).handle();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let saved = [
            with_image("what is in [Image #1]?", "AAAA"),
            Message::assistant_text("A cat."),
        ];
        let loaded = runtime.block_on(async {
            let id = memory.reserve_session_id(home.path()).await.unwrap();
            memory
                .save_transcript(&id, &saved, "m", &home.path().to_string_lossy())
                .await
                .unwrap();
            memory.load_transcript(&id).await.unwrap()
        });
        let turns = saved_turns(&loaded);
        assert_eq!(turns.len(), 1);
        assert_eq!(turns[0].said, "what is in [Image #1]?");
        assert_eq!(turns[0].pictures.len(), 1);
        assert_eq!(
            turns[0].pictures[0].hash_now(),
            Picture::all(&saved[0].parts)[0].hash_now(),
            "the same image part"
        );
    }

    #[test]
    fn a_question_asked_before_its_step_starts_survives_the_start() {
        let mut conversation = Conversation::default();
        conversation.begin("q".to_string());
        // The real agent asks first, then announces the call.
        conversation.apply(&ask("c", "src/lib.rs"));
        conversation.apply(&step("c"));
        assert_eq!(
            conversation.question.as_ref().map(|q| q.approval_id),
            Some(1)
        );
        assert_eq!(conversation.waiting.as_deref(), Some("Read src/lib.rs"));
        // Another call starting means the turn moved on.
        conversation.apply(&step("d"));
        assert!(conversation.question.is_none());
    }

    #[test]
    fn a_still_clock_times_every_turn_at_nothing() {
        let mut conversation = Conversation::default();
        conversation.set_clock(Clock::Still);
        conversation.begin("q".to_string());
        std::thread::sleep(Duration::from_millis(5));
        conversation.apply(&AgentEvent::Done {
            input_tokens: 10,
            output_tokens: 2,
        });
        let blocks = after_message(&conversation);
        assert!(
            blocks
                .iter()
                .any(|block| matches!(block, Block::Stats { elapsed_ms: 0, .. })),
            "{blocks:?}"
        );
    }
}
