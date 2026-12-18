//! The trace: recorded events in on a held clock, typed nodes, cells and
//! edges out (`docs/design/frontends.md`, "The trace of a conversation", and
//! `docs/design/app.md` §16, "The layout").

use std::path::Path;
use std::time::Duration;

use super::support::{
    ask_bash, done, end_ok, request_end, request_start, start_bash, start_read, stopped,
    text_delta, thinking, wall, Held,
};
use crate::input::question::{ApprovalChoice, Prompt};
use crate::turn::trace::{
    CallRef, EdgeKind, Lane, NodeCell, NodeId, NodeKind, NodeStatus, Opens, StepRef, TraceEdge,
    TraceNode, TraceTurn, TurnStatus, WalkStop,
};
use crate::turn::Block;
use crate::AgentEvent;

mod drafts;
mod folds;
mod requests;

fn idle() -> AgentEvent {
    AgentEvent::TurnIdle
}

fn totals(input: u32, output: u32) -> AgentEvent {
    AgentEvent::Done {
        input_tokens: input,
        output_tokens: output,
    }
}

/// The node of `turn` that `pick` says, the only one.
fn only(turn: &TraceTurn, pick: impl Fn(&TraceNode) -> bool) -> &TraceNode {
    let found: Vec<&TraceNode> = turn.nodes.iter().filter(|node| pick(node)).collect();
    assert_eq!(found.len(), 1, "{:#?}", turn.nodes);
    found[0]
}

fn request(turn: &TraceTurn, n: u32) -> &TraceNode {
    only(
        turn,
        |node| matches!(&node.kind, NodeKind::Request(facts) if facts.n == n),
    )
}

fn call<'a>(turn: &'a TraceTurn, call_id: &str) -> &'a TraceNode {
    only(
        turn,
        |node| matches!(&node.kind, NodeKind::Tool(facts) if facts.call.id == call_id),
    )
}

/// The turn's Prompt node, the only one: its first request is the
/// conversation's.
fn prompt(turn: &TraceTurn) -> &TraceNode {
    only(turn, |node| matches!(node.kind, NodeKind::Prompt(_)))
}

fn you(turn: &TraceTurn) -> &TraceNode {
    only(turn, |node| matches!(node.kind, NodeKind::You))
}

fn end(turn: &TraceTurn) -> &TraceNode {
    only(turn, |node| matches!(node.kind, NodeKind::End(_)))
}

fn edge(from: NodeId, to: NodeId, kind: EdgeKind) -> TraceEdge {
    TraceEdge { from, to, kind }
}

fn spine(row: usize) -> NodeCell {
    NodeCell {
        row,
        lane: Lane::Spine,
    }
}
