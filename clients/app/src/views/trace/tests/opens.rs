//! What each kind of node opens, as the pane knows it: its step, its page or nothing.

use super::*;
use agent::turn::trace::TurnStatus;

use crate::views::pane::StepKey;

/// What each kind of node opens, as the pane knows it: a call its step,
/// a thought its block, the end the turn's page, and your message, a
/// request, a fold, a wait, a hook, a cut and a saved answer a page of
/// their own; a thought with no words, and a request's text, nothing (a
/// request's page is the screenshot suite's, with its facts).
#[test]
fn each_kind_opens_its_step_or_its_page() {
    use agent::turn::trace::{
        Lane, NodeCell, NodeKind, NodeStatus, StepRef, ToolFacts, TraceNode, WalkStop,
    };
    let node = |kind: NodeKind, step: Option<StepRef>| TraceNode {
        id: NodeId(7),
        kind,
        label: String::new(),
        began_ms: 0,
        elapsed_ms: 0,
        status: NodeStatus::Done,
        request: None,
        cell: NodeCell {
            row: 0,
            lane: Lane::Spine,
        },
        inside: None,
        step,
    };
    let turn = TraceTurn {
        n: 3,
        began: std::time::SystemTime::UNIX_EPOCH,
        elapsed_ms: 0,
        tokens_in: 0,
        tokens_out: 0,
        unreported: 0,
        outcome: TurnStatus::Done,
        saved: false,
        nodes: Vec::new(),
        edges: Vec::new(),
    };
    let key = |node: TraceNode| WalkStop::of(&turn, &node).map(|stop| StepKey::of_stop(&stop));
    let call_ref = agent::turn::trace::CallRef::new(2, "c");
    let call = StepRef::Call(call_ref.clone());
    let tool = |family| {
        NodeKind::Tool(ToolFacts {
            call: call_ref.clone(),
            family,
            label: agent::ToolLabel {
                verb: "Run".to_string(),
                target: agent::model::LabelTarget::None,
            },
            size: String::new(),
            waited_ms: 0,
            rewrite: None,
            held: None,
            yours: true,
        })
    };
    assert_eq!(
        key(node(
            tool(agent::present::StepSource::Shell),
            Some(call.clone())
        )),
        Some(StepKey::Call(call_ref.clone()))
    );
    // Your own run whose row is not in the conversation has a page.
    assert_eq!(
        key(node(tool(agent::present::StepSource::Shell), None)),
        Some(StepKey::Node {
            turn: 2,
            id: NodeId(7),
        })
    );
    assert_eq!(
        key(node(
            NodeKind::Draft {
                capability: "grounding".to_string()
            },
            Some(StepRef::Block { turn: 2, at: 4 })
        )),
        Some(StepKey::Block(2, 4))
    );
    assert_eq!(
        key(node(
            NodeKind::Thinking,
            Some(StepRef::Block { turn: 2, at: 4 })
        )),
        None,
        "a thought is read on its request's Thinking tab"
    );
    assert_eq!(
        key(node(NodeKind::End(TurnStatus::Done), None)),
        Some(StepKey::Turn(2))
    );
    let page = Some(StepKey::Node {
        turn: 2,
        id: NodeId(7),
    });
    assert_eq!(
        key(node(
            NodeKind::Waiting {
                held: NodeId(3),
                asked: agent::turn::trace::Asked::default()
            },
            Some(call)
        )),
        page,
        "a wait has a page of its own"
    );
    for kind in [
        NodeKind::You,
        NodeKind::Fold { calls: Vec::new() },
        NodeKind::Hook,
        NodeKind::Context(agent::turn::trace::ContextAside::Cut),
        NodeKind::Nudge(agent::turn::trace::NudgeFacts {
            kind: agent::NudgeKind::EmptyReply,
            text: None,
            calls: Vec::new(),
        }),
        NodeKind::Setting(agent::turn::trace::Change::Kept {
            setting: agent::turn::trace::SettingName::Mode,
            value: "auto".to_string(),
        }),
        NodeKind::Unplaced(Vec::new()),
        NodeKind::Text { answer: true },
    ] {
        assert_eq!(key(node(kind, None)), page);
    }
    let mut text = node(NodeKind::Text { answer: false }, None);
    text.inside = Some(NodeId(1));
    assert_eq!(key(text), None, "a request's text is read on its page");
}
