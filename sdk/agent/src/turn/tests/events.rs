//! The nodes the trace draws beside the model's chain: lulu's
//! own messages to the model, changes to the session (in a turn, after it,
//! before the first), a request shed to fit, a compaction's summary call,
//! your own `!cmd`, a call a hook rewrote, what could not be placed, and a
//! call known by its turn when an engine gives its ids again.
#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]

use super::support::{
    ask_bash, end_ok, request_end, request_start, start_bash, start_read, text_delta, Held,
};
use crate::turn::trace::{
    steps_of, CallRef, Change, ContextAside, Lane, NodeKind, Opens, SettingName, StepRef,
    ToolChange, TraceNode, TraceTurn, Unplaced,
};
use crate::turn::{Block, Progress, ToolStatus};
use crate::{AgentEvent, ModelRef, NudgeKind};

mod gaps;
mod nudges;

fn idle() -> AgentEvent {
    AgentEvent::TurnIdle
}

fn done() -> AgentEvent {
    AgentEvent::Done {
        input_tokens: 10,
        output_tokens: 2,
    }
}

fn nudged(kind: NudgeKind, text: &str) -> AgentEvent {
    AgentEvent::Nudged {
        kind,
        text: Some(text.to_string()),
        calls: Vec::new(),
    }
}

fn model(id: &str) -> Option<ModelRef> {
    format!("omlx:{id}").parse().ok()
}

fn mode(session: &str, was: &str, is: &str) -> AgentEvent {
    AgentEvent::SessionSettingChanged {
        session_id: session.to_string(),
        name: "mode".to_string(),
        value: is.to_string(),
        was: Some(was.to_string()),
    }
}

/// The nodes of `turn` that are `pick`, in their rows' order.
fn all(turn: &TraceTurn, pick: impl Fn(&TraceNode) -> bool) -> Vec<&TraceNode> {
    let mut found: Vec<&TraceNode> = turn.nodes.iter().filter(|node| pick(node)).collect();
    found.sort_by_key(|node| node.cell.row);
    found
}

fn row_of_end(turn: &TraceTurn) -> usize {
    turn.nodes
        .iter()
        .find(|node| matches!(node.kind, NodeKind::End(_)))
        .map(|node| node.cell.row)
        .expect("the end")
}
