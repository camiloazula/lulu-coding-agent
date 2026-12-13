//! Messages: a conversation message in its wire form.

use std::sync::Arc;

use model::{Message, Part, Role};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// A message's role.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum WireRole {
    System,
    User,
    Assistant,
}

/// One part of a message: the JSON the model layer saves. Unknown fields are refused.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum WirePart {
    Text {
        content: String,
    },
    Thinking {
        content: String,
        /// The provider's signature of the thinking, empty when it has none.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        signature: String,
    },
    ToolCall {
        id: String,
        name: String,
        args: Value,
    },
    ToolResult {
        call_id: String,
        content: String,
    },
    Image {
        media_type: String,
        /// Base64 data.
        data: String,
    },
}

/// One message of a request. Unknown fields are refused.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WireMessage {
    pub role: WireRole,
    pub parts: Vec<WirePart>,
    /// The agent run that appended the message, if it has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<String>,
    /// The conversation the message belongs to, if it has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conversation_id: Option<String>,
}

impl WireMessage {
    /// A message of one text part.
    pub fn text(role: WireRole, text: &str) -> Self {
        Self {
            role,
            parts: vec![WirePart::Text {
                content: text.into(),
            }],
            run_id: None,
            conversation_id: None,
        }
    }
}

impl From<&Message> for WireMessage {
    fn from(message: &Message) -> Self {
        Self {
            role: match message.role {
                Role::System => WireRole::System,
                Role::User => WireRole::User,
                Role::Assistant => WireRole::Assistant,
            },
            parts: message
                .parts
                .iter()
                .map(|part| match part {
                    Part::Text { content } => WirePart::Text {
                        content: content.to_string(),
                    },
                    Part::Thinking { content, signature } => WirePart::Thinking {
                        content: content.to_string(),
                        signature: signature.clone(),
                    },
                    Part::ToolCall { id, name, args } => WirePart::ToolCall {
                        id: id.clone(),
                        name: name.clone(),
                        args: args.clone(),
                    },
                    Part::ToolResult { call_id, content } => WirePart::ToolResult {
                        call_id: call_id.clone(),
                        content: content.to_string(),
                    },
                    Part::Image { media_type, data } => WirePart::Image {
                        media_type: media_type.clone(),
                        data: data.to_string(),
                    },
                })
                .collect(),
            run_id: message.run_id.as_deref().map(str::to_owned),
            conversation_id: message.conversation_id.as_deref().map(str::to_owned),
        }
    }
}

impl From<WireMessage> for Message {
    fn from(message: WireMessage) -> Self {
        Self {
            role: match message.role {
                WireRole::System => Role::System,
                WireRole::User => Role::User,
                WireRole::Assistant => Role::Assistant,
            },
            parts: message
                .parts
                .into_iter()
                .map(|part| match part {
                    WirePart::Text { content } => Part::Text {
                        content: content.into(),
                    },
                    WirePart::Thinking { content, signature } => Part::Thinking {
                        content: content.into(),
                        signature,
                    },
                    WirePart::ToolCall { id, name, args } => Part::ToolCall { id, name, args },
                    WirePart::ToolResult { call_id, content } => Part::ToolResult {
                        call_id,
                        content: content.into(),
                    },
                    WirePart::Image { media_type, data } => Part::Image {
                        media_type,
                        data: data.into(),
                    },
                })
                .collect(),
            run_id: message.run_id.map(Arc::from),
            conversation_id: message.conversation_id.map(Arc::from),
        }
    }
}
