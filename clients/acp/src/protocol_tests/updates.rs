//! Readers of what the editor was sent.

use super::*;

/// The statuses `call_id`'s entry went through, from its `tool_call` and
/// every `tool_call_update` that set one, in order.
pub(super) fn call_statuses(updates: &[SessionUpdate], call_id: &str) -> Vec<serde_json::Value> {
    updates
        .iter()
        .filter_map(|update| match update {
            SessionUpdate::ToolCall(call) if call.tool_call_id.0.as_ref() == call_id => {
                Some(serde_json::to_value(call.status).unwrap())
            }
            SessionUpdate::ToolCallUpdate(update) if update.tool_call_id.0.as_ref() == call_id => {
                update
                    .fields
                    .status
                    .map(|status| serde_json::to_value(status).unwrap())
            }
            _ => None,
        })
        .collect()
}

/// Each chunk's kind, text and message id, in order; `None` for an update
/// that is no chunk.
pub(super) fn chunk_messages(
    updates: &[SessionUpdate],
) -> Vec<(&'static str, String, Option<String>)> {
    updates
        .iter()
        .filter_map(|update| {
            let (kind, chunk) = match update {
                SessionUpdate::UserMessageChunk(chunk) => ("user", chunk),
                SessionUpdate::AgentMessageChunk(chunk) => ("agent", chunk),
                SessionUpdate::AgentThoughtChunk(chunk) => ("thought", chunk),
                _ => return None,
            };
            let text = match &chunk.content {
                ContentBlock::Text(text) => text.text.clone(),
                _ => String::new(),
            };
            Some((
                kind,
                text,
                chunk.message_id.as_ref().map(|id| id.0.to_string()),
            ))
        })
        .collect()
}

pub(super) fn update_kinds(updates: &[SessionUpdate]) -> Vec<&'static str> {
    updates
        .iter()
        .map(|update| match update {
            SessionUpdate::UserMessageChunk(_) => "user",
            SessionUpdate::AgentMessageChunk(_) => "agent",
            SessionUpdate::AgentThoughtChunk(_) => "thought",
            SessionUpdate::ToolCall(_) => "call",
            SessionUpdate::ToolCallUpdate(_) => "call_update",
            SessionUpdate::AvailableCommandsUpdate(_) => "commands",
            _ => "other",
        })
        .collect()
}

/// The current value of option `id` in `options`.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(super) fn option_value(options: &[SessionConfigOption], id: &str) -> serde_json::Value {
    let option = options
        .iter()
        .find(|o| o.id.0.as_ref() == id)
        .unwrap_or_else(|| panic!("{id} option"));
    serde_json::to_value(option).unwrap()["currentValue"].clone()
}

/// The updates that ended each call, by call id, in order.
pub(super) fn call_ends(client: &ClientSide) -> Vec<(String, ToolCallUpdateFields)> {
    client
        .updates
        .iter()
        .filter_map(|update| match update {
            SessionUpdate::ToolCallUpdate(update) => {
                Some((update.tool_call_id.0.to_string(), update.fields.clone()))
            }
            _ => None,
        })
        .collect()
}

/// A content's text, or its diff as `(path, old, new)`.
#[derive(Debug, PartialEq)]
pub(super) enum Shown {
    Text(String),
    Diff(PathBuf, Option<String>, String),
}

pub(super) fn shown(fields: &ToolCallUpdateFields) -> Vec<Shown> {
    fields
        .content
        .iter()
        .flatten()
        .filter_map(|content| match content {
            ToolCallContent::Content(content) => match &content.content {
                ContentBlock::Text(text) => Some(Shown::Text(text.text.clone())),
                _ => None,
            },
            ToolCallContent::Diff(diff) => Some(Shown::Diff(
                diff.path.clone(),
                diff.old_text.clone(),
                diff.new_text.clone(),
            )),
            _ => None,
        })
        .collect()
}

/// The agent messages the editor received, in order.
pub(super) fn agent_messages(client: &ClientSide) -> Vec<String> {
    client
        .updates
        .iter()
        .filter_map(|update| match update {
            SessionUpdate::AgentMessageChunk(chunk) => match &chunk.content {
                ContentBlock::Text(text) => Some(text.text.clone()),
                _ => None,
            },
            _ => None,
        })
        .collect()
}

/// The text of the agent messages a scenario received, joined.
pub(super) fn all_agent_text(client: &ClientSide) -> String {
    agent_messages(client).join("\n")
}

pub(super) fn thought_texts(updates: &[SessionUpdate]) -> Vec<String> {
    updates
        .iter()
        .filter_map(|update| match update {
            SessionUpdate::AgentThoughtChunk(chunk) => match &chunk.content {
                ContentBlock::Text(text) => Some(text.text.clone()),
                _ => None,
            },
            _ => None,
        })
        .collect()
}

pub(super) fn message_texts(updates: &[SessionUpdate]) -> Vec<String> {
    updates
        .iter()
        .filter_map(|update| match update {
            SessionUpdate::AgentMessageChunk(chunk) => match &chunk.content {
                ContentBlock::Text(text) => Some(text.text.clone()),
                _ => None,
            },
            _ => None,
        })
        .collect()
}

/// The (value, label) pairs of the select option `id`.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(super) fn select_choices(options: &[SessionConfigOption], id: &str) -> Vec<(String, String)> {
    let option = options
        .iter()
        .find(|o| o.id.0.as_ref() == id)
        .unwrap_or_else(|| panic!("{id} option"));
    let choices = serde_json::to_value(option).unwrap()["options"].clone();
    choices
        .as_array()
        .unwrap_or_else(|| panic!("{id} choices: {choices}"))
        .iter()
        .map(|choice| {
            (
                choice["value"].as_str().unwrap().to_string(),
                choice["name"].as_str().unwrap().to_string(),
            )
        })
        .collect()
}
