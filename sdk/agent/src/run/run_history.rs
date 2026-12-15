use std::sync::Arc;

use model::{Message, Part, Role};

use super::guards::poison::{self, Resolve};
use super::request::{request_messages, shed_for_send};
use super::stream::StreamedCall;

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

/// A run's messages, as its `RunOutcome` carries them: the whole
/// conversation it ended with and the messages it appended (its tail), in
/// order.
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

    /// Append lulu's own note to the model, in the user's role: `body` under
    /// the `<lulu_notice kind="…">` label ([`capabilities_core::lulu_notice`]),
    /// so the model can tell it from the user's words. The way the run adds a
    /// user-role note of its own; the user's prompt, the tool results and a
    /// resumed turn's opening message (which leads with its own labelled
    /// note, built in `start_turn`) go through [`Self::push`].
    pub(super) fn push_notice(&mut self, kind: &str, body: &str) {
        self.push(Message::user(capabilities_core::lulu_notice(kind, body)));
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

    /// Whether the conversation carried into the run is the larger part of
    /// it: then compacting the saved conversation can make room, and the
    /// turn's own messages cannot. Measured on the copy the floor measures
    /// (`shed_for_send`), so old tool output that shedding frees anyway does
    /// not make the carried conversation look the larger part. Against the
    /// turn's messages only, not the system prompt and tools: with a large
    /// tool catalog the pass may not make enough room, and the turn then
    /// ends "context full" after one summary call, as it would have without
    /// it.
    pub(super) fn carried_is_larger(&self) -> bool {
        self.carried_outweighs(shed_for_send(self.to_vec()))
    }

    /// [`Self::carried_is_larger`] on the conversation as it was sent, for a
    /// server overflow: lulu thought the request fit, so nothing shed the
    /// carried conversation (a retry sheds only the turn's tail), and the
    /// shed copy would say a pass is not worth it where the retry is the
    /// same request again.
    pub(super) fn carried_is_larger_unshed(&self) -> bool {
        self.carried_outweighs(self.to_vec())
    }

    /// Whether the carried part of `messages` (a copy of this history, the
    /// first `prefix.len()` of them) outweighs the turn's own.
    fn carried_outweighs(&self, messages: Vec<Message>) -> bool {
        let (carried, turn) = messages.split_at(self.prefix.len());
        model::estimate::history_tokens(carried) > model::estimate::history_tokens(turn)
    }

    /// The runs the carried conversation leaves out of `saved`: none when
    /// the run carries `saved` as it is, the unfinished turn's runs when it
    /// carries the view a resumed or retried turn does. `None` when it
    /// carries something else, which cannot be swapped for the compacted
    /// conversation safely.
    pub(super) fn left_out_of(&self, saved: &[Message]) -> Option<Vec<Arc<str>>> {
        let mut left_out: Vec<Arc<str>> = Vec::new();
        for run in saved.iter().filter_map(|message| message.run_id.as_ref()) {
            let carried = self
                .prefix
                .iter()
                .any(|message| message.run_id.as_ref() == Some(run));
            if !carried && !left_out.contains(run) {
                left_out.push(Arc::clone(run));
            }
        }
        let view = without_runs(saved, &left_out);
        (serde_json::to_value(&*self.prefix).ok()? == serde_json::to_value(&view).ok()?)
            .then_some(left_out)
    }

    /// Carry `prefix` instead of the conversation the run started with: the
    /// saved conversation after it was compacted inside the turn. The turn's
    /// own messages stay as they are.
    pub(super) fn replace_carried(&mut self, prefix: Vec<Message>) {
        self.prefix = Arc::from(prefix);
    }

    /// After a batch of results is appended: every earlier `read` of a path
    /// the turn has since changed is superseded, every result a later result
    /// of the same call repeats is stubbed, and every failure older
    /// than the newest results is cut to its code and summary
    /// (`poison`). The carried conversation is left as it was saved.
    pub(super) fn settle_results(&mut self, resolve: Resolve<'_>) {
        poison::supersede_reads(&mut self.tail, resolve);
        poison::supersede_repeats(&mut self.tail);
        poison::cut_failures(&mut self.tail, true);
    }

    /// The first thing shedding takes from the turn's messages
    /// ([`poison::shed_poisoned`]); `false` when there was nothing to take.
    pub(super) fn shed_tail_poisoned(&mut self, resolve: Resolve<'_>) -> bool {
        poison::shed_poisoned(&mut self.tail, resolve)
    }

    /// Stub the bodies of the turn's tool results but the newest `keep_recent`:
    /// the results newly shed. `kind_of` chooses each one's stub, and is where
    /// the caller forgets the call, since the stub invites a re-run
    /// ([`CallMemory::on_shed`](super::tools::call_memory::CallMemory::on_shed)).
    pub(super) fn shed_tail_tool_results(
        &mut self,
        keep_recent: usize,
        kind_of: &mut dyn FnMut(
            &capabilities_core::budget::Shed,
        ) -> capabilities_core::budget::ShedKind,
    ) -> Vec<capabilities_core::budget::Shed> {
        capabilities_core::budget::shed_stale_tool_results(
            capabilities_core::budget::ToolResultShedTarget::TurnTail(&mut self.tail),
            keep_recent,
            kind_of,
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
                content: model::NO_OUTPUT.into(),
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
/// invalid-output retry). Each result is a refusal envelope
/// ([`capabilities_core::error_envelope`]) of the words: the finish call's
/// `ret_reason`, and for a sibling that it was skipped.
pub(super) fn pair_superseded(
    calls: &[StreamedCall],
    ret_id: &str,
    ret_reason: &str,
    finish_tool: &str,
) -> Message {
    let parts: Vec<Part> = calls
        .iter()
        .map(|call| {
            let content = if call.id == ret_id {
                capabilities_core::error_envelope(ret_reason)
            } else {
                // It never ran, so the repeat rule's "the result is the same"
                // is not true of it: the text says it may be sent again.
                capabilities_core::error_envelope(&format!(
                    "not run: `{finish_tool}` was called in the same step. Send this call \
                     again if it is still needed."
                ))
            };
            Part::ToolResult {
                call_id: call.id.clone(),
                content: content.into(),
            }
        })
        .collect();
    Message::new(Role::User, parts)
}

/// `messages` without those any of `runs` saved.
pub(super) fn without_runs(messages: &[Message], runs: &[Arc<str>]) -> Vec<Message> {
    messages
        .iter()
        .filter(|message| {
            !message
                .run_id
                .as_ref()
                .is_some_and(|run| runs.contains(run))
        })
        .cloned()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every call of the assistant turn is answered, in the one refusal shape:
    /// the finish call with the reason, each sibling as skipped.
    #[test]
    fn a_superseded_turn_answers_every_call_with_a_refusal_envelope() {
        let call = |id: &str| StreamedCall::whole(id.into(), "read".into(), "{}".into());
        let calls = [call("a"), call("b")];
        let paired = pair_superseded(
            &calls,
            "b",
            "invalid structured output: x",
            "_return_output",
        );
        let results: Vec<(String, String)> = paired
            .parts
            .iter()
            .map(|part| match part {
                Part::ToolResult { call_id, content } => (call_id.clone(), content.to_string()),
                other => panic!("a result, not {other:?}"),
            })
            .collect();
        assert_eq!(
            results,
            [
                (
                    "a".to_string(),
                    concat!(
                        r#"{"code":"error","error":"not run: `_return_output` was called in "#,
                        r#"the same step. Send this call again if it is still needed."}"#
                    )
                    .to_string()
                ),
                (
                    "b".to_string(),
                    r#"{"code":"error","error":"invalid structured output: x"}"#.to_string()
                ),
            ]
        );
    }
}
