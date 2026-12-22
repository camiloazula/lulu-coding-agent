//! What the reducer's tests share: a transcript that remembers whether an
//! event made its consumer draw again, the events a turn is made of, and a
//! stand-in for a consumer that takes what settles (the TUI prints it).
use std::ops::{Deref, DerefMut};
use std::time::{Duration, Instant, SystemTime};

use crate::turn::trace::Trace;
use crate::turn::{Applied, Block, Transcript, UserMessage};
use crate::{present, AgentErrorSource, AgentEvent};

/// A transcript with a turn begun, and whether any event reached into blocks
/// the consumer had taken.
pub(super) struct Turn {
    transcript: Transcript,
    pub(super) reprinted: bool,
}

impl Turn {
    pub(super) fn apply(&mut self, event: &AgentEvent) -> Applied {
        let applied = self.transcript.apply(event);
        self.reprinted |= applied.reprint;
        applied
    }
}

impl Deref for Turn {
    type Target = Transcript;

    fn deref(&self) -> &Transcript {
        &self.transcript
    }
}

impl DerefMut for Turn {
    fn deref_mut(&mut self) -> &mut Transcript {
        &mut self.transcript
    }
}

/// A transcript in the middle of a turn.
pub(super) fn turn() -> Turn {
    let mut transcript = Transcript::new();
    transcript.begin(None);
    Turn {
        transcript,
        reprinted: false,
    }
}

/// A transcript outside a turn.
pub(super) fn idle() -> Turn {
    Turn {
        transcript: Transcript::new(),
        reprinted: false,
    }
}

/// A consumer that prints as the TUI does: it takes every settled block, and
/// peels the active text at its last paragraph break.
pub(super) fn print(turn: &mut Turn) {
    for block in turn.take_pending() {
        turn.mark_taken(block);
    }
    let split = match &turn.active_block {
        Some(Block::Text { text }) => text.rfind("\n\n").map(|at| at + 2),
        _ => None,
    };
    if let Some(stable) = split.and_then(|at| turn.take_text_front(at)) {
        if !stable.trim().is_empty() {
            turn.mark_taken(Block::Text { text: stable });
        }
    }
}

/// Everything shown, taken and settled, oldest first.
pub(super) fn shown_blocks(turn: &Turn) -> Vec<&Block> {
    turn.transcript_cells
        .iter()
        .map(|cell| &cell.block)
        .chain(turn.pending_blocks.iter())
        .collect()
}

pub(super) fn text_delta(data: &str) -> AgentEvent {
    AgentEvent::TextDelta {
        data: data.to_string(),
    }
}

pub(super) fn thinking(data: &str) -> AgentEvent {
    AgentEvent::ThinkingDelta {
        data: data.to_string(),
    }
}

/// A capability's rejection of the whole reply.
pub(super) fn draft_rejected() -> AgentEvent {
    AgentEvent::DraftRejected {
        capability: "grounding".to_string(),
        reason: "unsupported claim\nquote the search".to_string(),
        draft_solid_bytes: None,
    }
}

/// The run's rejection of the one stream it stopped for thinking too long:
/// `draft`, the end of the text held, is the draft.
pub(super) fn stream_rejected(draft: &str) -> AgentEvent {
    AgentEvent::DraftRejected {
        capability: "lulu".to_string(),
        reason: "the reply was stopped while the model was still thinking".to_string(),
        draft_solid_bytes: Some(present::solid_bytes(draft)),
    }
}

pub(super) fn start_bash(call_id: &str) -> AgentEvent {
    let args = serde_json::json!({ "command": "echo hi" });
    AgentEvent::ToolStart {
        name: "bash".to_string(),
        label: capabilities_core::tool_label("bash", &args),
        args,
        call_id: call_id.to_string(),
    }
}

pub(super) fn done() -> AgentEvent {
    AgentEvent::Done {
        input_tokens: 1,
        output_tokens: 1,
    }
}

pub(super) fn stopped() -> AgentEvent {
    AgentEvent::Error {
        source: AgentErrorSource::Cancel,
        message: "Cancelled".to_string(),
    }
}

pub(super) fn ask_bash(call_id: &str) -> AgentEvent {
    AgentEvent::ApprovalRequest {
        approval_id: 7,
        call_id: call_id.to_string(),
        tool_name: "bash".to_string(),
        args: serde_json::json!({ "command": "echo hi" }),
        label: capabilities_core::tool_label("bash", &serde_json::json!({ "command": "echo hi" })),
        session_rule: None,
        findings: Vec::new(),
    }
}

/// The steps the turn left: each call's status and the words under it.
pub(super) fn steps(turn: &Turn) -> Vec<(String, crate::turn::ToolStatus, Option<String>)> {
    turn.pending_blocks
        .iter()
        .chain(turn.active_block.iter())
        .chain(turn.running_steps.iter())
        .filter_map(|block| match block {
            Block::ToolCall {
                call_id,
                status,
                result,
                ..
            } => Some((call_id.clone(), *status, result.clone())),
            _ => None,
        })
        .collect()
}

/// A transcript on a held clock, for what the reducer times: every event
/// lands a given number of milliseconds after the clock's start, which the
/// wall clock reads as [`wall`].
pub(super) struct Held {
    pub(super) transcript: Transcript,
    t0: Instant,
}

/// The wall-clock time a [`Held`] clock starts at.
pub(super) fn wall() -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_secs(1_764_431_089)
}

impl Held {
    pub(super) fn new() -> Self {
        let t0 = Instant::now();
        let mut transcript = Transcript::new();
        transcript.set_clock_origin(t0, wall());
        Self { transcript, t0 }
    }

    pub(super) fn at(&self, ms: u64) -> Instant {
        self.t0 + Duration::from_millis(ms)
    }

    /// Begin a turn with `message`, `ms` in.
    pub(super) fn begin(&mut self, ms: u64, message: &str) {
        let at = self.at(ms);
        self.transcript.begin_at(
            Some(UserMessage {
                text: message.to_string(),
                verb_len: None,
            }),
            at,
        );
    }

    /// `event`, `ms` in.
    pub(super) fn on(&mut self, ms: u64, event: &AgentEvent) {
        let at = self.at(ms);
        self.transcript.apply_at(event, at);
    }

    /// The trace as it stands `ms` in.
    pub(super) fn trace(&self, ms: u64) -> Trace {
        self.transcript.trace_at(self.at(ms))
    }
}

pub(super) fn request_start(n: u32) -> AgentEvent {
    AgentEvent::RequestStart {
        n,
        model: "nemotron".to_string(),
        sent: std::sync::Arc::new(crate::conversation::sent::RequestSent::of_system(
            "You are lulu.",
        )),
    }
}

/// Request `n` ends, having read `input` tokens (`cached` of them from the
/// cache) and written `output`, its first token `first_token_ms` in.
pub(super) fn request_end(
    n: u32,
    input: u32,
    output: u32,
    cached: u32,
    first_token_ms: u64,
) -> AgentEvent {
    AgentEvent::RequestEnd {
        n,
        ending: crate::RequestEnding::Answered,
        cache_reported: true,
        usage_reported: true,
        usage: model::Usage {
            input_tokens: input,
            output_tokens: output,
            cache_read_tokens: cached,
            cache_creation_tokens: 0,
        },
        first_token_ms: Some(first_token_ms),
        stop: Some(model::StopReason::EndTurn),
        broke: None,
        watch: None,
    }
}

pub(super) fn start_read(call_id: &str, path: &str) -> AgentEvent {
    let args = serde_json::json!({ "path": path });
    AgentEvent::ToolStart {
        name: "read".to_string(),
        label: capabilities_core::tool_label("read", &args),
        args,
        call_id: call_id.to_string(),
    }
}

/// `call_id` ends with a result that is not a failure.
pub(super) fn end_ok(call_id: &str) -> AgentEvent {
    AgentEvent::ToolEnd {
        call_id: call_id.to_string(),
        result: r#"{"code":"ok","data":{"content":"a\nb\n"}}"#.to_string(),
        held: None,
    }
}
