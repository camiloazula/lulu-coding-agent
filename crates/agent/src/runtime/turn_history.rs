use std::sync::Arc;

use model::{Message, Part, Role};

use super::request::request_messages;

/// Run-loop history with an immutable caller-supplied prefix and a mutable
/// current-turn tail.
///
/// Every message appended to the tail is stamped with this run's id and, when
/// the run belongs to a conversation, that conversation's id. The prefix is
/// left exactly as the caller supplied it.
pub(super) struct TurnHistory {
    prefix: Arc<[Message]>,
    tail: Vec<Message>,
    run_id: Arc<str>,
    conversation_id: Option<Arc<str>>,
}

/// What a run hands back: the whole conversation it ended with and the
/// messages it appended (its tail), in order.
pub(super) struct RunMessages {
    pub(super) all: Vec<Message>,
    pub(super) new: Vec<Message>,
}

impl TurnHistory {
    pub(super) fn new(prefix: Vec<Message>, run_id: &str, conversation_id: Option<&str>) -> Self {
        Self {
            prefix: Arc::from(prefix),
            tail: Vec::new(),
            run_id: Arc::from(run_id),
            conversation_id: conversation_id.map(Arc::from),
        }
    }

    pub(super) fn push(&mut self, message: Message) {
        self.tail
            .push(message.stamped(Some(&self.run_id), self.conversation_id.as_ref()));
    }

    pub(super) fn last(&self) -> Option<&Message> {
        self.tail.last().or_else(|| self.prefix.last())
    }

    pub(super) fn last_mut(&mut self) -> Option<&mut Message> {
        self.tail.last_mut()
    }

    pub(super) fn len(&self) -> usize {
        self.prefix.len() + self.tail.len()
    }

    pub(super) fn to_vec(&self) -> Vec<Message> {
        let mut out = Vec::with_capacity(self.len());
        out.extend_from_slice(&self.prefix);
        out.extend_from_slice(&self.tail);
        out
    }

    /// The whole conversation plus this run's appended messages.
    pub(super) fn snapshot(&self) -> RunMessages {
        RunMessages {
            all: self.to_vec(),
            new: self.tail.clone(),
        }
    }

    pub(super) fn request_messages(&self, system_prompt: &str) -> Vec<Message> {
        request_messages(system_prompt, &self.prefix, &self.tail)
    }

    pub(super) fn shed_tail_tool_results(&mut self, keep_recent: usize) -> bool {
        capabilities_core::budget::shed_stale_tool_results(
            capabilities_core::budget::ToolResultShedTarget::TurnTail(&mut self.tail),
            keep_recent,
        )
    }
}

/// Backfill a placeholder into the last message when its parts are empty. An
/// empty-parts assistant message immediately followed by a user message breaks
/// role alternation on some providers (400); a single `(no output)` text part
/// keeps the transcript replayable. A no-op when the message already carries
/// content, so the normal terminal turn (which has answer text) is untouched.
/// Shared by every terminal-retry path (structured-no-call repair, empty-turn
/// nudge, `before_finish` veto).
pub(super) fn backfill_placeholder(history: &mut TurnHistory) {
    if let Some(last) = history.last_mut() {
        if last.parts.is_empty() {
            last.parts.push(Part::Text {
                content: "(no output)".into(),
            });
        }
    }
}

/// Build the user message that pairs EVERY just-pushed `_return_output`-turn
/// `ToolCall` with a `ToolResult` before a structured-repair `continue`: the
/// finish call carries `ret_reason`, sibling real-tool calls are
/// short-circuited as superseded. Without this pairing the assistant turn
/// carries orphaned `tool_use` parts and the next request 400s. Shared by both
/// `_return_output` repair branches (the `before_finish` veto and the
/// invalid-output retry).
pub(super) fn pair_superseded(
    tc_order: &[String],
    ret_id: &str,
    ret_reason: &str,
    finish_tool: &str,
) -> Message {
    let parts: Vec<Part> = tc_order
        .iter()
        .map(|id| {
            let content = if id == ret_id {
                ret_reason.to_string()
            } else {
                format!("skipped: superseded by {finish_tool}")
            };
            Part::ToolResult {
                call_id: id.clone(),
                content: content.into(),
            }
        })
        .collect();
    Message::new(Role::User, parts)
}
