//! Neutral command feedback blocks shared by slash and event handling.

use crate::app::App;
use crate::panels::CommandResultTone;
use crate::turn::{local_tool_block, ToolStatus, TurnBlock};

pub(crate) fn sys_msg(app: &mut App, text: impl Into<String>) {
    app.conversation
        .pending_blocks
        .push(TurnBlock::System { text: text.into() });
}

pub(crate) fn error_msg(app: &mut App, text: impl Into<String>) {
    app.conversation
        .pending_blocks
        .push(TurnBlock::Error { text: text.into() });
}

pub(crate) fn command_output(
    app: &mut App,
    name: impl Into<String>,
    value: Option<&str>,
    tone: CommandResultTone,
    message: impl Into<String>,
) {
    let status = match tone {
        CommandResultTone::Info => ToolStatus::Info,
        CommandResultTone::Success => ToolStatus::Done,
        CommandResultTone::Warning => ToolStatus::Warning,
        CommandResultTone::Error => ToolStatus::Error,
    };
    let args = value.map_or(
        serde_json::Value::Null,
        |value| serde_json::json!({ "value": value }),
    );
    app.conversation
        .pending_blocks
        .push(local_tool_block(name, args, status, message, None));
}
