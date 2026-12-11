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
mod tests {
    #![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    use super::*;

    fn img() -> Part {
        Part::Image {
            media_type: "image/png".into(),
            data: "AAAA".into(),
        }
    }

    #[test]
    fn user_with_images_no_images_matches_user() {
        let a = Message::user_with_images("hello", vec![]);
        let b = Message::user("hello");
        assert_eq!(a.role, Role::User);
        assert_eq!(a.parts.len(), 1);
        assert!(matches!(&a.parts[0], Part::Text { content } if content.as_ref() == "hello"));
        assert_eq!(a.parts.len(), b.parts.len());
    }

    #[test]
    fn user_with_images_text_leads_then_images() {
        let m = Message::user_with_images("describe", vec![img(), img()]);
        assert_eq!(m.parts.len(), 3);
        assert!(matches!(&m.parts[0], Part::Text { content } if content.as_ref() == "describe"));
        assert!(matches!(m.parts[1], Part::Image { .. }));
        assert!(matches!(m.parts[2], Part::Image { .. }));
    }

    #[test]
    fn user_with_images_empty_text_is_image_only() {
        // No empty text part (some vision providers reject it) when only images.
        let m = Message::user_with_images("", vec![img()]);
        assert_eq!(m.parts.len(), 1);
        assert!(matches!(m.parts[0], Part::Image { .. }));
    }

    #[test]
    fn user_with_images_empty_text_no_images_keeps_text_part() {
        let m = Message::user_with_images("", vec![]);
        assert_eq!(m.parts.len(), 1);
        assert!(matches!(&m.parts[0], Part::Text { content } if content.is_empty()));
    }

    #[test]
    fn unstamped_message_keeps_the_original_wire_shape() {
        let json = serde_json::to_value(Message::user("hi")).unwrap();
        assert_eq!(
            json,
            serde_json::json!({"role": "user", "parts": [{"type": "text", "content": "hi"}]})
        );
    }

    #[test]
    fn a_message_saved_before_the_ids_existed_loads_without_them() {
        let message: Message = serde_json::from_value(serde_json::json!({
            "role": "assistant",
            "parts": [{"type": "text", "content": "old"}]
        }))
        .unwrap();
        assert!(message.run_id.is_none());
        assert!(message.conversation_id.is_none());
        assert_eq!(message.text_content(), "old");
    }

    #[test]
    fn stamped_ids_round_trip() {
        let run: Arc<str> = Arc::from("run-1");
        let conversation: Arc<str> = Arc::from("session-1");
        let message = Message::user("hi").stamped(Some(&run), Some(&conversation));
        let back: Message =
            serde_json::from_str(&serde_json::to_string(&message).unwrap()).unwrap();
        assert_eq!(back.run_id.as_deref(), Some("run-1"));
        assert_eq!(back.conversation_id.as_deref(), Some("session-1"));
    }

    #[test]
    fn stamping_with_none_keeps_an_existing_id() {
        let conversation: Arc<str> = Arc::from("session-1");
        let message = Message::user("hi")
            .stamped(None, Some(&conversation))
            .stamped(None, None);
        assert_eq!(message.conversation_id.as_deref(), Some("session-1"));
        assert!(message.run_id.is_none());
    }
}
