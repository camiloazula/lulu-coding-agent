//! The conversation the window shows: the SDK's turn reducer
//! (`agent::turn::Transcript`, the one every frontend reads) and the little
//! the window adds around it: whether a question waits on you, and the clock
//! the turns are timed by.
//!
//! The reducer decides what a turn is (its blocks, steps, drafts, problems
//! and footer); `views::transcript` only draws its `turns()`. It holds no
//! GPUI type, so its tests run without a window.

use std::time::{Duration, Instant};

use agent::turn::{Block, Live, Transcript, TurnView, UserMessage};
use agent::AgentEvent;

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
    clock: Clock,
    /// The instant a still clock reads, for every turn and event.
    still_at: Option<Instant>,
}

impl Conversation {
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

    /// A new turn for `prompt`, running.
    pub fn begin(&mut self, prompt: String) {
        self.waiting = None;
        let now = self.now();
        self.transcript.begin_at(
            Some(UserMessage {
                text: prompt,
                verb_len: None,
            }),
            now,
        );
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
                self.waiting = None;
                return Effect::None;
            }
            AgentEvent::ApprovalRequest {
                tool_name, call_id, ..
            } => {
                // The step it gates is already shown: name it by its label,
                // never by the tool's id.
                self.waiting = Some(
                    self.step_label(call_id)
                        .unwrap_or_else(|| tool_name.clone()),
                );
                return Effect::None;
            }
            AgentEvent::ToolStart { .. }
            | AgentEvent::ToolEnd { .. }
            | AgentEvent::TurnIdle
            | AgentEvent::Error { .. } => self.waiting = None,
            _ => {}
        }
        let now = self.now();
        let applied = self.transcript.apply_at(event, now);
        // The window keeps every block it is given (the reducer's contract
        // for a consumer that draws the whole conversation).
        for block in self.transcript.take_pending() {
            self.transcript.mark_taken(block);
        }
        if applied.finished {
            self.waiting = None;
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
