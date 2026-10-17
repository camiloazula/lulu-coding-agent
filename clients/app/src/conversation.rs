//! The conversation the window shows: your messages, the streamed answers,
//! the steps between them, and the notices and problems the agent reports,
//! in the words `agent::present` gives every frontend (`app.md` §8).
//!
//! It holds no GPUI type, so its tests run without a window. The turn
//! reducer every frontend will share is #452; this is the app's first,
//! smallest copy of what that reducer does.

use agent::present::{self, Problem};
use agent::{AgentErrorSource, AgentEvent};

use crate::clock::Clock;

/// Where a step stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepState {
    Running,
    Done,
    Failed,
}

/// One tool call, as its tool labels it (§9.6): the verb and its target.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    pub call_id: String,
    pub verb: String,
    pub target: String,
    pub state: StepState,
}

/// One thing a turn shows, in the order it happened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Block {
    /// Answer text, streamed; Markdown.
    Answer(String),
    Step(Step),
    /// A line in muted (§9.9).
    Notice(String),
    /// A problem block (§9.10): its title and its cause.
    Problem {
        failed: bool,
        title: String,
        cause: String,
    },
}

/// Your message and everything the agent did for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Turn {
    pub prompt: String,
    pub blocks: Vec<Block>,
    /// `3.1s · ↑ 2.4k ↓ 310` once the model is done.
    pub footer: Option<String>,
}

impl Turn {
    /// The answer text being streamed now: the last block, when it is one.
    fn streaming(&mut self) -> Option<&mut String> {
        match self.blocks.last_mut() {
            Some(Block::Answer(text)) => Some(text),
            _ => None,
        }
    }
}

/// What applying an event asks of the window beyond a redraw.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    None,
    /// The session was saved: the sidebar reads the list again.
    Saved(String),
}

/// The current session's conversation.
#[derive(Debug, Default, Clone)]
pub struct Conversation {
    pub turns: Vec<Turn>,
    /// A turn runs: the send button is Stop.
    pub running: bool,
    /// A question waits on you; the words say what it is about.
    pub waiting: Option<String>,
    started: Option<std::time::Instant>,
    /// Times each turn's footer.
    clock: Clock,
}

impl Conversation {
    /// Time the turns' footers with `clock`.
    pub fn set_clock(&mut self, clock: Clock) {
        self.clock = clock;
    }

    /// A new turn for `prompt`, running.
    pub fn begin(&mut self, prompt: String) {
        self.turns.push(Turn {
            prompt,
            blocks: Vec::new(),
            footer: None,
        });
        self.running = true;
        self.waiting = None;
        self.started = Some(std::time::Instant::now());
    }

    /// Apply one event of the agent's to the last turn.
    pub fn apply(&mut self, event: &AgentEvent) -> Effect {
        if let AgentEvent::SessionSaved { session_id } = event {
            return Effect::Saved(session_id.clone());
        }
        if matches!(event, AgentEvent::SessionCleared) {
            *self = Self {
                clock: self.clock,
                ..Self::default()
            };
            return Effect::None;
        }
        let clock = self.clock;
        let elapsed = self.started.map_or(0, |started| clock.elapsed_ms(started));
        let Some(turn) = self.turns.last_mut() else {
            return Effect::None;
        };
        match event {
            AgentEvent::TextDelta { data } => match turn.streaming() {
                Some(text) => text.push_str(data),
                None => turn.blocks.push(Block::Answer(data.clone())),
            },
            AgentEvent::ToolStart { label, call_id, .. } => {
                self.waiting = None;
                turn.blocks.push(Block::Step(Step {
                    call_id: call_id.clone(),
                    verb: label.verb.clone(),
                    target: target_words(&label.target),
                    state: StepState::Running,
                }));
            }
            AgentEvent::ToolEnd { call_id, result } => {
                self.waiting = None;
                for block in turn.blocks.iter_mut().rev() {
                    if let Block::Step(step) = block {
                        if step.call_id == *call_id {
                            step.state = if agent::capabilities_core::is_error_result(result) {
                                StepState::Failed
                            } else {
                                StepState::Done
                            };
                            break;
                        }
                    }
                }
            }
            AgentEvent::DraftRejected {
                capability,
                reason,
                draft_solid_bytes,
            } => {
                // The draft is all the answer since the last step, or only
                // its end: what came before it is kept (§9.4).
                if let Some(text) = turn.streaming() {
                    match draft_solid_bytes {
                        Some(solid) => drop(present::take_draft(text, *solid)),
                        None => text.clear(),
                    }
                }
                if matches!(turn.blocks.last(), Some(Block::Answer(text)) if text.is_empty()) {
                    turn.blocks.pop();
                }
                turn.blocks.push(Block::Notice(format!(
                    "{capability} rejected this draft: {}",
                    agent::first_line(reason)
                )));
            }
            AgentEvent::TurnIncomplete { ending } => {
                // Unfinished narration is never the answer: the problem
                // stands in its place.
                if matches!(turn.blocks.last(), Some(Block::Answer(_))) {
                    turn.blocks.pop();
                }
                let problem = Problem::incomplete(ending);
                turn.blocks.push(Block::Problem {
                    failed: false,
                    title: problem.title().to_string(),
                    cause: present::sentence(&ending.detail()),
                });
            }
            AgentEvent::PromptCut { expected, reported } => turn
                .blocks
                .push(Block::Notice(present::prompt_cut(*expected, *reported))),
            AgentEvent::ThinkingCut { thought, limit } => turn
                .blocks
                .push(Block::Notice(present::thinking_cut(*thought, *limit))),
            AgentEvent::RepeatCut { dropped, bytes } => {
                if let Some(text) = turn.streaming() {
                    present::drop_tail(text, *bytes);
                }
                turn.blocks
                    .push(Block::Notice(present::repeat_cut(*dropped)));
            }
            AgentEvent::Compacted { before, after, .. } => turn
                .blocks
                .push(Block::Notice(present::compacted(*before, *after))),
            AgentEvent::Done {
                input_tokens,
                output_tokens,
            } => {
                turn.footer = Some(present::footer(
                    elapsed,
                    u64::from(*input_tokens),
                    u64::from(*output_tokens),
                ));
            }
            AgentEvent::Error { message, source } => {
                self.waiting = None;
                match Problem::of_error(*source) {
                    Some(problem) => turn.blocks.push(Block::Problem {
                        failed: true,
                        title: problem.title().to_string(),
                        cause: present::sentence(message),
                    }),
                    None => debug_assert_eq!(*source, AgentErrorSource::Cancel),
                }
            }
            AgentEvent::ApprovalRequest {
                tool_name, call_id, ..
            } => {
                // The step it gates is already shown: name it by its label,
                // never by the tool's id.
                let label = turn.blocks.iter().rev().find_map(|block| match block {
                    Block::Step(step) if step.call_id == *call_id => {
                        Some(format!("{} {}", step.verb, step.target).trim().to_string())
                    }
                    _ => None,
                });
                self.waiting = Some(label.unwrap_or_else(|| tool_name.clone()));
            }
            AgentEvent::TurnIdle => {
                self.running = false;
                self.waiting = None;
                self.started = None;
            }
            // The tray's (`facts`) and the sidebar's, or not drawn yet: the
            // reasoning row and the live line are #454's.
            AgentEvent::ThinkingDelta { .. }
            | AgentEvent::ToolCalling { .. }
            | AgentEvent::UsageUpdate { .. }
            | AgentEvent::Compacting
            | AgentEvent::ContextUsage { .. }
            | AgentEvent::SlashCommandsUpdated { .. }
            | AgentEvent::SessionSettingChanged { .. }
            | AgentEvent::SessionSaved { .. }
            | AgentEvent::SessionCleared => {}
        }
        Effect::None
    }
}

/// A step's target in words: a path as the call gave it, or the text.
fn target_words(target: &agent::model::LabelTarget) -> String {
    match target {
        agent::model::LabelTarget::None => String::new(),
        agent::model::LabelTarget::Path(path) | agent::model::LabelTarget::Text(path) => {
            path.clone()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(data: &str) -> AgentEvent {
        AgentEvent::TextDelta {
            data: data.to_string(),
        }
    }

    #[test]
    fn a_streamed_answer_grows_one_block_and_the_turn_ends_idle() {
        let mut conversation = Conversation::default();
        conversation.begin("hello".to_string());
        assert!(conversation.running);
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
        let turn = &conversation.turns[0];
        assert_eq!(turn.prompt, "hello");
        assert_eq!(turn.blocks, [Block::Answer("Hi, **there**.".to_string())]);
        assert!(turn.footer.as_deref().is_some_and(|f| f.contains("2.4k")));
        assert!(!conversation.running);
    }

    #[test]
    fn a_step_splits_the_answer_and_ends_done_or_failed() {
        let mut conversation = Conversation::default();
        conversation.begin("read it".to_string());
        conversation.apply(&text("Reading."));
        for (call, result) in [
            ("a", "{\"ok\":true}"),
            ("b", "{\"error\":\"no such file\"}"),
        ] {
            conversation.apply(&AgentEvent::ToolStart {
                name: "read".to_string(),
                label: agent::ToolLabel {
                    verb: "Read".to_string(),
                    target: agent::model::LabelTarget::Path("src/lib.rs".to_string()),
                },
                args: serde_json::json!({}),
                call_id: call.to_string(),
            });
            conversation.apply(&AgentEvent::ToolEnd {
                call_id: call.to_string(),
                result: result.to_string(),
            });
        }
        conversation.apply(&text("Done."));
        let blocks = &conversation.turns[0].blocks;
        assert_eq!(blocks.len(), 4);
        assert!(
            matches!(&blocks[1], Block::Step(s) if s.state == StepState::Done && s.target == "src/lib.rs")
        );
        assert!(matches!(&blocks[2], Block::Step(s) if s.state == StepState::Failed));
        assert_eq!(blocks[3], Block::Answer("Done.".to_string()));
    }

    #[test]
    fn a_still_clock_times_every_turn_at_nothing_even_after_a_clear() {
        let mut conversation = Conversation::default();
        conversation.set_clock(Clock::Still);
        conversation.apply(&AgentEvent::SessionCleared);
        conversation.begin("q".to_string());
        std::thread::sleep(std::time::Duration::from_millis(5));
        conversation.apply(&AgentEvent::Done {
            input_tokens: 10,
            output_tokens: 2,
        });
        let footer = conversation.turns[0].footer.clone().unwrap();
        assert!(footer.starts_with("0ms"), "{footer}");
    }

    #[test]
    fn a_rejected_draft_is_taken_back_with_a_notice() {
        let mut conversation = Conversation::default();
        conversation.begin("q".to_string());
        conversation.apply(&text("a draft"));
        conversation.apply(&AgentEvent::DraftRejected {
            capability: "grounding".to_string(),
            reason: "cite the file\nmore".to_string(),
            draft_solid_bytes: None,
        });
        conversation.apply(&text("the answer"));
        assert_eq!(
            conversation.turns[0].blocks,
            [
                Block::Notice("grounding rejected this draft: cite the file".to_string()),
                Block::Answer("the answer".to_string()),
            ]
        );
    }

    #[test]
    fn a_failure_is_a_problem_and_a_cancel_is_not() {
        let mut conversation = Conversation::default();
        conversation.begin("q".to_string());
        conversation.apply(&AgentEvent::Error {
            message: "connection refused".to_string(),
            source: AgentErrorSource::Run,
        });
        conversation.apply(&AgentEvent::Error {
            message: "cancelled".to_string(),
            source: AgentErrorSource::Cancel,
        });
        let blocks = &conversation.turns[0].blocks;
        assert_eq!(blocks.len(), 1, "{blocks:?}");
        assert!(
            matches!(&blocks[0], Block::Problem { failed: true, title, .. } if title == "The turn failed")
        );
    }

    #[test]
    fn a_question_waits_until_the_turn_moves_on() {
        let mut conversation = Conversation::default();
        conversation.begin("q".to_string());
        conversation.apply(&AgentEvent::ApprovalRequest {
            approval_id: 1,
            tool_name: "bash".to_string(),
            args: serde_json::json!({}),
            call_id: "c".to_string(),
            session_rule: None,
        });
        assert_eq!(conversation.waiting.as_deref(), Some("bash"));
        conversation.apply(&AgentEvent::TurnIdle);
        assert_eq!(conversation.waiting, None);
    }
}
