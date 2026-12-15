//! Which message a chunk belongs to (`messageId`, stable in ACP v1): every
//! user, agent and thought chunk lulu sends carries one, and the chunks of
//! one message share it, so an editor can tell the answer from the notice
//! or the footer next to it (and copy the answer alone) without leaning on
//! blank lines and order.
//!
//! lulu sends most messages as one chunk: an answer's segment, a notice, a
//! problem, a command's reply, the footer. Each such chunk is a message of its
//! own and gets a new id when it is sent ([`Messages::stamp`]). A thought
//! streams in pieces: the pieces of one thinking block share the id it began
//! with ([`Messages::streamed_thought`]), until anything else the editor
//! shows in the thread (another chunk, a tool call) is sent. A replayed
//! session gives its messages ids of its own, from the turn they belong to
//! (`history`), which `stamp` keeps.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex as StdMutex;

use agent::capabilities_core::RecoverPoisonedLock;
use agent_client_protocol::schema::v1::MessageId;

use super::{SessionId, SessionUpdate};

/// The ids of the messages a server sends live.
#[derive(Default)]
pub(super) struct Messages {
    next: AtomicU64,
    /// The thought streaming now, by its thread: its next piece joins it.
    streaming: StdMutex<Option<(SessionId, MessageId)>>,
}

impl Messages {
    /// An id no other message of this server shares: `lulu-message-<n>`.
    pub(super) fn fresh(&self) -> MessageId {
        let n = self.next.fetch_add(1, Ordering::Relaxed) + 1;
        MessageId::new(format!("lulu-message-{n}"))
    }

    /// The message a piece of a streamed thought in thread `session_id` belongs to:
    /// the thought streaming there, or a new one when nothing streams, or
    /// when the piece `starts` a thinking block of its own.
    pub(super) fn streamed_thought(&self, session_id: &SessionId, starts: bool) -> MessageId {
        let mut streaming = self.streaming.lock().recover_poisoned();
        match &*streaming {
            Some((thread, id)) if !starts && thread == session_id => id.clone(),
            _ => {
                let id = self.fresh();
                *streaming = Some((session_id.clone(), id.clone()));
                id
            }
        }
    }

    /// `update`, about to go to thread `session_id`, with its message: a chunk with
    /// none is a message of its own. Anything the thread shows but a piece of
    /// the thought streaming there ends that thought.
    pub(super) fn stamp(&self, session_id: &SessionId, mut update: SessionUpdate) -> SessionUpdate {
        let chunk = match &mut update {
            SessionUpdate::UserMessageChunk(chunk)
            | SessionUpdate::AgentMessageChunk(chunk)
            | SessionUpdate::AgentThoughtChunk(chunk) => Some(chunk),
            SessionUpdate::ToolCall(_) | SessionUpdate::ToolCallUpdate(_) => None,
            // The thread's settings and commands: no part of what it shows.
            _ => return update,
        };
        let mut streaming = self.streaming.lock().recover_poisoned();
        let continues = matches!(
            (&*streaming, chunk.as_ref().and_then(|chunk| chunk.message_id.as_ref())),
            (Some((thread, open)), Some(id)) if thread == session_id && open == id
        );
        if !continues {
            *streaming = None;
        }
        if let Some(chunk) = chunk {
            if chunk.message_id.is_none() {
                chunk.message_id = Some(self.fresh());
            }
        }
        update
    }
}

#[cfg(test)]
mod tests {
    use super::super::server::text_chunk;
    use super::super::{ToolCall, ToolCallStatus};
    use super::*;

    fn id_of(update: &SessionUpdate) -> Option<MessageId> {
        match update {
            SessionUpdate::UserMessageChunk(chunk)
            | SessionUpdate::AgentMessageChunk(chunk)
            | SessionUpdate::AgentThoughtChunk(chunk) => chunk.message_id.clone(),
            _ => None,
        }
    }

    fn thought(messages: &Messages, session_id: &SessionId, starts: bool) -> SessionUpdate {
        let id = messages.streamed_thought(session_id, starts);
        messages.stamp(
            session_id,
            SessionUpdate::AgentThoughtChunk(text_chunk("…").message_id(id)),
        )
    }

    /// Each chunk sent whole is a message of its own; the pieces of a
    /// streamed thought share one until something else is shown.
    #[test]
    fn a_thoughts_pieces_share_a_message_and_every_other_chunk_has_its_own() {
        let messages = Messages::default();
        let session_id = SessionId::from("t");
        let answer = messages.stamp(
            &session_id,
            SessionUpdate::AgentMessageChunk(text_chunk("Let me look.")),
        );
        let first = thought(&messages, &session_id, true);
        let second = thought(&messages, &session_id, false);
        assert_eq!(id_of(&first), id_of(&second), "one thought");
        assert_ne!(id_of(&answer), id_of(&first));
        // A call ends the thought: the next piece is another message.
        messages.stamp(
            &session_id,
            SessionUpdate::ToolCall(
                ToolCall::new("c", "Read a.rs").status(ToolCallStatus::Pending),
            ),
        );
        let after = thought(&messages, &session_id, false);
        assert_ne!(id_of(&after), id_of(&first));
        // So does a chunk of another message, and a thinking block that
        // starts.
        let footer = messages.stamp(
            &session_id,
            SessionUpdate::AgentThoughtChunk(text_chunk("1 step · 2.0s")),
        );
        assert_ne!(id_of(&footer), id_of(&after));
        let next = thought(&messages, &session_id, false);
        assert_ne!(id_of(&next), id_of(&after));
        assert_ne!(id_of(&thought(&messages, &session_id, true)), id_of(&next));
        // An id given already is kept.
        let kept = messages.stamp(
            &session_id,
            SessionUpdate::UserMessageChunk(text_chunk("hi").message_id("lulu-saved-r1-you")),
        );
        assert_eq!(id_of(&kept), Some(MessageId::new("lulu-saved-r1-you")));
    }
}
