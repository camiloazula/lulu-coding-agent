//! How a turn's nodes are laid down in rows, and the clock their times are read on.

use std::time::Instant;

use super::{
    ms, steps, EdgeKind, Lane, NodeCell, NodeId, NodeKind, NodeStatus, TraceEdge, TraceNode,
    FAN_MAX,
};
use crate::present;

/// A turn's clock: when it began, and the instant what still runs is read
/// at (its end once it has ended).
#[derive(Clone, Copy)]
pub(super) struct Clock {
    pub(super) began: Instant,
    pub(super) now: Instant,
}

impl Clock {
    pub(super) fn at(self, at: Instant) -> u64 {
        ms(self.began, at)
    }

    pub(super) fn took(self, from: Instant, to: Option<Instant>) -> u64 {
        ms(from, to.unwrap_or(self.now))
    }
}

/// What the row before the next one left to join it to.
enum Prev {
    None,
    Spine(NodeId),
    Fan(Vec<NodeId>),
}

/// The rows of a turn as they are laid down, top to bottom.
pub(super) struct Layout {
    pub(super) nodes: Vec<TraceNode>,
    pub(super) edges: Vec<TraceEdge>,
    /// When each row was first under way, from the turn's start: never
    /// before the row above it.
    pub(super) rows: Vec<u64>,
    previous: Prev,
}

impl Layout {
    pub(super) fn new() -> Self {
        Self {
            nodes: Vec::new(),
            edges: Vec::new(),
            rows: Vec::new(),
            previous: Prev::None,
        }
    }

    fn edge(&mut self, from: NodeId, to: NodeId, kind: EdgeKind) {
        self.edges.push(TraceEdge { from, to, kind });
    }

    /// `node` alone on the spine, in a row of its own, joined to the row
    /// before.
    pub(super) fn spine(&mut self, mut node: TraceNode) {
        node.cell = NodeCell {
            row: self.rows.len(),
            lane: Lane::Spine,
        };
        let id = node.id;
        match std::mem::replace(&mut self.previous, Prev::Spine(id)) {
            Prev::None => {}
            Prev::Spine(from) => self.edge(from, id, EdgeKind::Next),
            Prev::Fan(from) => {
                for from in from {
                    self.edge(from, id, EdgeKind::Result);
                }
            }
        }
        self.open_row(node.began_ms);
        self.nodes.push(node);
    }

    /// A row begins, under way from `at` (never before the row above).
    fn open_row(&mut self, at: u64) {
        let at = self.rows.last().map_or(at, |above| at.max(*above));
        self.rows.push(at);
    }

    /// The calls of one reply in a row of their own, under the spine node
    /// before them; folded into `fold` past [`FAN_MAX`]. The row is under
    /// way from `opened_ms`: the first call heard of, its question included
    /// (a call's own start is after its answer).
    pub(super) fn fan(&mut self, mut calls: Vec<TraceNode>, fold: NodeId, opened_ms: u64) {
        if calls.is_empty() {
            return;
        }
        let row = self.rows.len();
        let began = calls.iter().map(|call| call.began_ms).min().unwrap_or(0);
        let of = calls.len();
        let shown: Vec<NodeId> = if of > FAN_MAX {
            let ended = calls
                .iter()
                .map(|call| call.began_ms + call.elapsed_ms)
                .max()
                .unwrap_or(began);
            let noun = common_noun(&calls);
            let node = TraceNode {
                id: fold,
                kind: NodeKind::Fold {
                    calls: calls.iter().map(|call| call.id).collect(),
                },
                label: present::folded_calls(of, noun),
                began_ms: began,
                elapsed_ms: ended - began,
                status: fold_status(&calls),
                request: calls[0].request,
                cell: NodeCell {
                    row,
                    lane: Lane::Spine,
                },
                inside: None,
                step: None,
            };
            for (at, call) in calls.iter_mut().enumerate() {
                call.inside = Some(fold);
                call.cell = NodeCell {
                    row,
                    lane: Lane::Fan { at, of },
                };
            }
            self.nodes.push(node);
            vec![fold]
        } else {
            for (at, call) in calls.iter_mut().enumerate() {
                call.cell = NodeCell {
                    row,
                    lane: if of == 1 {
                        Lane::Spine
                    } else {
                        Lane::Fan { at, of }
                    },
                };
            }
            calls.iter().map(|call| call.id).collect()
        };
        if let Prev::Spine(from) = self.previous {
            for to in &shown {
                self.edge(from, *to, EdgeKind::Call);
            }
        }
        self.previous = Prev::Fan(shown);
        self.open_row(opened_ms);
        self.nodes.extend(calls);
    }

    /// The row that was under way at `began_ms`: the last to open by then
    /// (the rows open in order).
    pub(super) fn row_at(&self, began_ms: u64) -> usize {
        self.rows
            .iter()
            .rposition(|row| *row <= began_ms)
            .unwrap_or(0)
    }

    pub(super) fn node(&self, id: NodeId) -> Option<&TraceNode> {
        self.nodes.iter().find(|node| node.id == id)
    }

    /// `node` on the spine in a row of its own, joined to nothing: what
    /// happened before the turn's first message, or after its end.
    pub(super) fn loose(&mut self, mut node: TraceNode) {
        node.cell = NodeCell {
            row: self.rows.len(),
            lane: Lane::Spine,
        };
        self.open_row(node.began_ms);
        self.nodes.push(node);
    }
}

/// The fold noun every call shares, when they are all reads (or all
/// searches).
fn common_noun(calls: &[TraceNode]) -> Option<(&'static str, &'static str)> {
    let verb = |node: &TraceNode| match &node.kind {
        NodeKind::Tool(facts) => match facts.family {
            present::StepSource::Call(Some(identity)) => {
                steps::Verb::of(identity.as_str()).and_then(steps::Verb::fold_noun)
            }
            _ => None,
        },
        _ => None,
    };
    let first = verb(calls.first()?)?;
    calls
        .iter()
        .all(|call| verb(call) == Some(first))
        .then_some(first)
}

/// A fold stands as the most pressing of its calls.
fn fold_status(calls: &[TraceNode]) -> NodeStatus {
    [
        NodeStatus::Waiting,
        NodeStatus::Running,
        NodeStatus::Failed,
        NodeStatus::Denied,
        NodeStatus::Held,
        NodeStatus::Stopped,
    ]
    .into_iter()
    .find(|status| calls.iter().any(|call| call.status == *status))
    .unwrap_or(NodeStatus::Done)
}
