//! The transcript as turns (design spec §9.4).

use std::time::Instant;

use super::support::*;
use crate::turn::{Block, UserMessage};
use crate::{AgentErrorSource, AgentEvent};

mod begin;
mod split;

fn said(text: &str) -> UserMessage {
    UserMessage {
        text: text.to_string(),
        verb_len: None,
    }
}

fn ask(turn: &mut Turn, text: &str) {
    turn.begin_at(Some(said(text)), Instant::now());
}

fn edit(path: &str, before: &str, after: &str) -> [AgentEvent; 2] {
    let args = serde_json::json!({ "path": path });
    [
        AgentEvent::ToolStart {
            name: "edit".to_string(),
            label: capabilities_core::tool_label("edit", &args),
            args,
            call_id: "e1".to_string(),
        },
        AgentEvent::ToolEnd {
            call_id: "e1".to_string(),
            result: serde_json::json!({
                "code": "ok",
                "data": { "path": path, "before": before, "after": after },
            })
            .to_string(),
            held: None,
        },
    ]
}

fn end(turn: &mut Turn) {
    turn.apply(&done());
    turn.apply(&AgentEvent::TurnIdle);
}
