//! The conversation the window shows: the SDK's turn reducer
//! (`agent::turn::Transcript`, the one every frontend reads) and the little
//! the window adds around it: whether a question waits on you, and the clock
//! the turns are timed by.
//!
//! The reducer decides what a turn is (its blocks, steps, drafts, problems
//! and footer); `views::transcript` only draws its `turns()`. It holds no
//! GPUI type, so its tests run without a window.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use agent::question::{Choice, Prompt};
use agent::turn::{Block, Live, Transcript, TurnView, UserMessage};
use agent::{AgentEvent, AgentOp};

use crate::clock::Clock;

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
    }

    /// The instant an event happens at, as the clock reads it.
    fn now(&self) -> Instant {
        self.still_at.unwrap_or_else(Instant::now)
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
        self.leave_question();
        self.stopped = false;
        self.remember_first(&prompt);
        self.has_turn = true;
        let now = self.now();
        self.transcript.begin_at(
            Some(UserMessage {
                text: prompt,
                verb_len: None,
            }),
            now,
        );
    }

    /// A turn nobody asked for (`/retry`: the last question again), running.
    pub fn begin_unasked(&mut self) {
        self.leave_question();
        self.has_turn = true;
        let now = self.now();
        self.transcript.begin_at(None, now);
    }

    /// Put a saved session's turns into the conversation, settled: each is
    /// what you said and the answer it was saved with (a session saves each
    /// turn as that pair and nothing between: `sessions.md`). Nothing runs.
    pub fn replay(&mut self, turns: impl IntoIterator<Item = (String, String)>) {
        for (message, answer) in turns {
            self.has_turn = true;
            self.remember_first(&message);
            let now = self.now();
            self.transcript.begin_at(
                Some(UserMessage {
                    text: message,
                    verb_len: None,
                }),
                now,
            );
            if !answer.trim().is_empty() {
                self.transcript.push(Block::Text { text: answer });
            }
            self.transcript.finish();
            self.take_all();
        }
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
            self.transcript.begin_at(None, now);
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
            prompt.answer(choice, &mut self.transcript)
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

    /// The last answer, as `/copy` takes it: the reducer's reply, what the
    /// model wrote since its last tool call, across a thought or a notice.
    pub fn last_answer(&self) -> &str {
        self.transcript.reply()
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
            AgentEvent::SessionSaved { session_id } => return Effect::Saved(session_id.clone()),
            AgentEvent::SessionCleared => {
                self.transcript.clear();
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
                call_id,
                session_rule,
            } => {
                // The step it gates is already shown: name it by its label,
                // never by the tool's id.
                self.waiting = Some(
                    self.step_label(call_id)
                        .unwrap_or_else(|| tool_name.clone()),
                );
                let mut prompt = Prompt::new(
                    *approval_id,
                    tool_name.clone(),
                    args.clone(),
                    session_rule.clone(),
                    &self.workspace,
                )
                .with_call_id(call_id.clone());
                if let Some(started) = self.transcript.started(call_id) {
                    prompt = prompt.with_label(started.label.clone());
                }
                self.question = Some(prompt);
                return Effect::None;
            }
            // The agent asks before it starts a call it gates: the step the
            // question is about starting is not the turn moving on.
            AgentEvent::ToolStart { call_id, label, .. }
                if self
                    .question
                    .as_ref()
                    .is_some_and(|q| q.call_id.as_deref() == Some(call_id.as_str())) =>
            {
                if let Some(prompt) = &mut self.question {
                    prompt.label = label.clone();
                }
                self.waiting = Some(
                    format!("{} {}", label.verb, target_words(&label.target))
                        .trim()
                        .to_string(),
                );
            }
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

    /// The step `call_id` names, in words: its verb and its target.
    fn step_label(&self, call_id: &str) -> Option<String> {
        let turns = self.transcript.turns();
        let blocks = &turns.last()?.blocks;
        blocks.iter().rev().find_map(|block| match block {
            Block::ToolCall {
                call_id: id, label, ..
            } if id == call_id => Some(
                format!("{} {}", label.verb, target_words(&label.target))
                    .trim()
                    .to_string(),
            ),
            _ => None,
        })
    }
}

/// The turns a saved transcript holds, as what you said and the answer: a
/// user message begins one, and the assistant's text after it is its answer.
/// Messages that are neither (the system's, a tool's) are not a turn.
pub fn saved_turns(messages: &[agent::model::Message]) -> Vec<(String, String)> {
    use agent::model::{Part, Role};

    let text_of = |message: &agent::model::Message| {
        message
            .parts
            .iter()
            .filter_map(|part| match part {
                Part::Text { content } => Some(content.as_ref()),
                _ => None,
            })
            .collect::<Vec<&str>>()
            .join("\n")
    };
    let mut turns: Vec<(String, String)> = Vec::new();
    for message in messages {
        match message.role {
            Role::User => {
                let said = text_of(message);
                if !said.trim().is_empty() {
                    turns.push((said, String::new()));
                }
            }
            Role::Assistant => {
                if let Some((_, answer)) = turns.last_mut() {
                    let more = text_of(message);
                    if !more.trim().is_empty() {
                        if !answer.is_empty() {
                            answer.push_str("\n\n");
                        }
                        answer.push_str(&more);
                    }
                }
            }
            _ => {}
        }
    }
    turns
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
            result: "{\"error\":\"no such file\"}".to_string(),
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
        conversation.apply(&AgentEvent::ApprovalRequest {
            approval_id: 1,
            tool_name: "read".to_string(),
            args: serde_json::json!({}),
            call_id: "c".to_string(),
            session_rule: None,
        });
        assert_eq!(conversation.waiting.as_deref(), Some("Read src/lib.rs"));
        conversation.apply(&AgentEvent::TurnIdle);
        assert_eq!(conversation.waiting, None);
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
        conversation.replay(turns);
        assert!(!conversation.running());
        let shown = conversation.turns();
        assert_eq!(shown.len(), 2);
        assert_eq!(shown[0].message, Some("what does the bridge do?"));
        assert!(shown.iter().all(|turn| turn.done));
        assert!(shown[1].blocks.iter().any(|block| matches!(
            block,
            Block::Text { text } if text == "They come back over a channel."
        )));
    }

    #[test]
    fn a_question_asked_before_its_step_starts_survives_the_start() {
        let mut conversation = Conversation::default();
        conversation.begin("q".to_string());
        // The real agent asks first, then announces the call.
        conversation.apply(&AgentEvent::ApprovalRequest {
            approval_id: 1,
            tool_name: "read".to_string(),
            args: serde_json::json!({}),
            call_id: "c".to_string(),
            session_rule: None,
        });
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
