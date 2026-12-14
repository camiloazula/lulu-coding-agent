use std::sync::Arc;

use serde::{Deserialize, Serialize};

/// The text an assistant step that said nothing is sent as: the run loop
/// backfills an empty step with it, the `OpenAI` encoder sends a step that was
/// only thinking (which it never replays) as it, and the Anthropic encoder
/// sends a step that was only unsigned thinking (which the API does not take
/// back) as it. Either way the roles of a request keep alternating, which some
/// chat templates require.
pub const NO_OUTPUT: &str = "(no output)";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    System,
    User,
    Assistant,
}

/// `Text`/`Thinking`/`ToolResult`/`Image` payloads are `Arc<str>`, not
/// `String`: a `Message`/`Part` history gets cloned several times per turn
/// (compaction snapshots, context-usage estimation, the session layer→runner turn
/// handoff), and an `Arc<str>` clone is a refcount bump instead of a
/// byte-for-byte copy. Wire format is unaffected — `Arc<str>` (de)serializes
/// identically to `String` (the `rc` `serde` feature is enabled workspace-wide
/// for this).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Part {
    Text {
        content: Arc<str>,
    },
    Thinking {
        content: Arc<str>,
        /// Anthropic extended-thinking signature. Required when the block is
        /// replayed in a tool-use turn; empty for providers that don't sign
        /// thinking (`OpenAI`) and for truncated/stale blocks.
        ///
        /// Provider replay differs: Anthropic can replay only signed thinking
        /// blocks and drops unsigned ones before sending; `OpenAI` has no native
        /// thinking part, and its encoder sends none of a turn's thinking.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        signature: String,
    },
    ToolCall {
        id: String,
        name: String,
        args: serde_json::Value,
    },
    ToolResult {
        call_id: String,
        content: Arc<str>,
    },
    Image {
        media_type: String,
        data: Arc<str>,
    },
}

/// One message of a conversation.
///
/// `run_id` and `conversation_id` say which agent run appended the message and
/// which conversation (session) it belongs to. The run loop stamps every
/// message it appends; a caller-supplied prefix keeps whatever it carried.
/// Both are absent on messages built outside a run (and on transcripts saved
/// before the fields existed), and an absent id is not serialized, so an
/// unstamped message keeps the original wire and file shape.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Message {
    pub role: Role,
    pub parts: Vec<Part>,
    /// The agent run that appended this message.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<Arc<str>>,
    /// The conversation (session) this message belongs to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conversation_id: Option<Arc<str>>,
}

impl Message {
    /// A message with no run or conversation identity yet.
    #[must_use]
    pub fn new(role: Role, parts: Vec<Part>) -> Self {
        Self {
            role,
            parts,
            run_id: None,
            conversation_id: None,
        }
    }

    /// This message stamped with the run that appended it and the
    /// conversation it belongs to. `None` leaves that id as it was.
    #[must_use]
    pub fn stamped(
        mut self,
        run_id: Option<&Arc<str>>,
        conversation_id: Option<&Arc<str>>,
    ) -> Self {
        if let Some(run_id) = run_id {
            self.run_id = Some(run_id.clone());
        }
        if let Some(conversation_id) = conversation_id {
            self.conversation_id = Some(conversation_id.clone());
        }
        self
    }

    pub fn system(text: impl Into<String>) -> Self {
        Self::new(
            Role::System,
            vec![Part::Text {
                content: text.into().into(),
            }],
        )
    }

    pub fn user(text: impl Into<String>) -> Self {
        Self::new(
            Role::User,
            vec![Part::Text {
                content: text.into().into(),
            }],
        )
    }

    /// Build a user message that carries `images` (already-encoded
    /// [`Part::Image`] values) alongside `text`. With no images this is
    /// byte-identical to [`Self::user`] (a single text part). A non-empty
    /// `text` always leads; an empty `text` with images present yields an
    /// image-only message (no empty text part, which some vision providers
    /// reject) — the single source of truth for both the model-facing message
    /// (the run loop) and the persisted transcript (the conversation layer).
    pub fn user_with_images(text: impl Into<String>, images: Vec<Part>) -> Self {
        let text = text.into();
        let mut parts = Vec::with_capacity(1 + images.len());
        if !text.is_empty() || images.is_empty() {
            parts.push(Part::Text {
                content: text.into(),
            });
        }
        parts.extend(images);
        Self::new(Role::User, parts)
    }

    pub fn assistant_text(text: impl Into<String>) -> Self {
        Self::new(
            Role::Assistant,
            vec![Part::Text {
                content: text.into().into(),
            }],
        )
    }

    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    pub fn text_content(&self) -> String {
        self.parts
            .iter()
            .filter_map(|p| {
                if let Part::Text { content } = p {
                    Some(content.as_ref())
                } else {
                    None
                }
            })
            .collect::<Vec<_>>()
            .join("")
    }
}

#[cfg(test)]
mod tests;
