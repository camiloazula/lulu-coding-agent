//! Replaying a saved conversation to the client on `session/load`.
//!
//! ACP asks the agent to stream the reopened session's transcript as
//! `session/update` notifications before answering `session/load`, so the
//! editor can render it as if it had watched the turns happen. The mapping
//! is the one a live turn uses: user text as user chunks, assistant text and
//! thinking as agent chunks, each tool call as a call followed by the update
//! that carries its result.

use agent::model::{Message, Part, Role};

use super::server::text_chunk;
use super::{
    translate, AcpState, Client, ConnectionTo, Content, ContentBlock, Result, SessionId,
    SessionUpdate, TextContent, ToolCall, ToolCallContent, ToolCallStatus, ToolCallUpdate,
    ToolCallUpdateFields,
};

/// The updates that replay `messages`, in order. Images are not replayed:
/// the editor keeps its own copy of what the user attached.
pub(super) fn history_updates(messages: &[Message]) -> Vec<SessionUpdate> {
    let mut out = Vec::new();
    for message in messages {
        for part in &message.parts {
            match (&message.role, part) {
                (Role::System, _) | (_, Part::Image { .. }) => {}
                (Role::User, Part::Text { content }) => {
                    out.push(SessionUpdate::UserMessageChunk(text_chunk(
                        content.to_string(),
                    )));
                }
                (Role::User, Part::ToolResult { call_id, content }) => {
                    let status = if agent::capabilities_core::is_error_result(content) {
                        ToolCallStatus::Failed
                    } else {
                        ToolCallStatus::Completed
                    };
                    let summary = translate::tool_result_summary(content);
                    let fields = ToolCallUpdateFields::new().status(status).content(vec![
                        ToolCallContent::Content(Content::new(ContentBlock::Text(
                            TextContent::new(summary),
                        ))),
                    ]);
                    out.push(SessionUpdate::ToolCallUpdate(ToolCallUpdate::new(
                        call_id.clone(),
                        fields,
                    )));
                }
                (Role::Assistant, Part::Text { content }) => {
                    out.push(SessionUpdate::AgentMessageChunk(text_chunk(
                        content.to_string(),
                    )));
                }
                (Role::Assistant, Part::Thinking { content, .. }) => {
                    out.push(SessionUpdate::AgentThoughtChunk(text_chunk(
                        content.to_string(),
                    )));
                }
                (Role::Assistant, Part::ToolCall { id, name, args }) => {
                    out.push(SessionUpdate::ToolCall(
                        // Only the name is kept: a canonical tool's own
                        // label, else the name made readable.
                        ToolCall::new(
                            id.clone(),
                            agent::capabilities_core::tool_label(name, args).text(),
                        )
                        .kind(translate::tool_kind(name))
                        .status(ToolCallStatus::InProgress)
                        .raw_input(args.clone()),
                    ));
                }
                (Role::User, Part::Thinking { .. } | Part::ToolCall { .. })
                | (Role::Assistant, Part::ToolResult { .. }) => {}
            }
        }
    }
    out
}

impl AcpState {
    /// Send the reopened session's transcript to the client.
    pub(super) fn replay_history(
        &self,
        cx: &ConnectionTo<Client>,
        sid: &SessionId,
        messages: &[Message],
    ) -> Result<()> {
        for update in history_updates(messages) {
            self.chunk(cx, sid, update)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_saved_turn_replays_as_the_updates_a_live_turn_sends() {
        let messages = vec![
            Message::system("be brief"),
            Message::user("what does add return?"),
            Message::new(
                Role::Assistant,
                vec![
                    Part::Thinking {
                        content: "look first".into(),
                        signature: String::new(),
                    },
                    Part::ToolCall {
                        id: "call_1".into(),
                        name: "read".into(),
                        args: json!({ "path": "src/lib.rs" }),
                    },
                ],
            ),
            Message::new(
                Role::User,
                vec![Part::ToolResult {
                    call_id: "call_1".into(),
                    content: "{\"summary\":\"FILE src/lib.rs\"}".into(),
                }],
            ),
            Message::new(
                Role::Assistant,
                vec![Part::Text {
                    content: "42".into(),
                }],
            ),
        ];
        let updates = history_updates(&messages);
        let titles: Vec<&str> = updates
            .iter()
            .filter_map(|update| match update {
                SessionUpdate::ToolCall(call) => Some(call.title.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(titles, ["Read src/lib.rs"], "the step's words, not `read`");
        let kinds: Vec<&str> = updates
            .iter()
            .map(|update| match update {
                SessionUpdate::UserMessageChunk(_) => "user",
                SessionUpdate::AgentThoughtChunk(_) => "thought",
                SessionUpdate::ToolCall(_) => "call",
                SessionUpdate::ToolCallUpdate(_) => "result",
                SessionUpdate::AgentMessageChunk(_) => "agent",
                _ => "other",
            })
            .collect();
        assert_eq!(kinds, ["user", "thought", "call", "result", "agent"]);
    }
}
