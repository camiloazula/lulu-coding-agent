//! One turn of the trace: its nodes and edges, what each card says, and the
//! lookups every reader of a turn goes through.

use std::time::SystemTime;

use super::{
    summary::turn_title, ContextAside, Lane, NodeId, NodeKind, NodeStatus, NodeWords, RequestFacts,
    StepRef, ToolFacts, TraceEdge, TraceNode, TurnStatus,
};
use crate::present;
use crate::turn::detail;

/// One turn of the trace.
#[derive(Debug, Clone)]
pub struct TraceTurn {
    /// Its number, from 1: [`Transcript::turns`]`()[n - 1]` is the same turn.
    ///
    /// [`Transcript::turns`]: crate::turn::Transcript::turns
    pub n: usize,
    /// When it began, by the wall clock ([`Transcript::set_clock_origin`]).
    ///
    /// [`Transcript::set_clock_origin`]: crate::turn::Transcript::set_clock_origin
    pub began: SystemTime,
    /// How long it ran, or has run so far.
    pub elapsed_ms: u64,
    /// Its tokens in and out: the turn's totals once it is done, the sum of
    /// its requests' until then.
    pub tokens_in: u32,
    pub tokens_out: u32,
    /// How many of its requests ended without the server reporting their
    /// tokens: `tokens_in` and `tokens_out` leave them out.
    pub unreported: usize,
    pub outcome: TurnStatus,
    /// It was replayed from a saved session with no record of it, which
    /// keeps your message and the answer only (`present::UNRECORDED`): its
    /// two nodes are all there is.
    pub saved: bool,
    pub nodes: Vec<TraceNode>,
    pub edges: Vec<TraceEdge>,
}

impl TraceTurn {
    /// The title of the turn's frame: `Turn 2 · 18.4s · 41k → 1.1k`, with
    /// `running` for its time while it runs; a saved turn has neither time
    /// nor tokens.
    #[must_use]
    pub fn title(&self) -> String {
        turn_title(
            self.n,
            self.outcome,
            self.saved,
            self.elapsed_ms,
            (self.tokens_in, self.tokens_out),
        )
    }

    /// What the card of `node`, one of this turn's, says.
    #[must_use]
    pub fn words(&self, node: &TraceNode) -> NodeWords {
        let took = Some(present::duration(node.elapsed_ms));
        let (word, title, meta, took) = match &node.kind {
            NodeKind::You => ("You".to_string(), node.label.clone(), None, None),
            NodeKind::Prompt(facts) => (
                "Prompt".to_string(),
                node.label.clone(),
                Some(facts.meta()),
                None,
            ),
            NodeKind::Request(facts) => self.request_words(node, facts, took),
            NodeKind::Thinking => ("Thinking".to_string(), node.label.clone(), None, took),
            NodeKind::Text { answer } => (
                if *answer { "Answer" } else { "Text" }.to_string(),
                node.label.clone(),
                None,
                None,
            ),
            NodeKind::Draft { .. } => ("Draft".to_string(), node.label.clone(), None, took),
            NodeKind::Tool(facts) => Self::tool_words(node, facts, took),
            NodeKind::Fold { calls } => self.fold_words(node, calls, took),
            NodeKind::Waiting { .. } => ("Waiting".to_string(), node.label.clone(), None, took),
            NodeKind::Hook => ("Hook".to_string(), node.label.clone(), None, took),
            NodeKind::Context(ContextAside::Shed(shed)) => (
                "Context".to_string(),
                node.label.clone(),
                Some(format!("{} freed", present::tokens(shed.tokens as u64))),
                None,
            ),
            NodeKind::Context(_) => ("Context".to_string(), node.label.clone(), None, took),
            NodeKind::Nudge(nudge) => (
                nudge.kind.word().to_string(),
                nudge.kind.title().to_string(),
                None,
                None,
            ),
            NodeKind::Setting(change) => (change.word(), change.title(), None, None),
            NodeKind::Unplaced(_) => ("Not placed".to_string(), node.label.clone(), None, None),
            NodeKind::End(outcome) => (
                match outcome {
                    TurnStatus::Running => "Running",
                    TurnStatus::Done => "Done",
                    TurnStatus::Cancelled => "Stopped",
                    TurnStatus::Incomplete => "Stopped early",
                    TurnStatus::Failed => "Failed",
                }
                .to_string(),
                node.label.clone(),
                None,
                None,
            ),
        };
        let thought = match &node.kind {
            NodeKind::Request(facts) if self.thought_in(node.id) => {
                Some(present::duration(facts.thought_ms))
            }
            _ => None,
        };
        NodeWords {
            word,
            title,
            meta,
            took,
            thought,
        }
    }

    /// The word, title, meta and time of the card of `node`, a request
    /// that did what `facts` say.
    fn request_words(
        &self,
        node: &TraceNode,
        facts: &RequestFacts,
        took: Option<String>,
    ) -> (String, String, Option<String>, Option<String>) {
        let meta = facts.counted().then(|| {
            if facts.output_counted() {
                present::tokens_in_out(
                    u64::from(facts.usage.input_tokens),
                    u64::from(facts.usage.output_tokens),
                )
            } else {
                present::tokens_in_only(u64::from(facts.usage.input_tokens))
            }
        });
        // What it said, else what it did: the calls its reply made.
        let calls = self
            .nodes
            .iter()
            .filter(|other| {
                other.request == Some(facts.n) && matches!(other.kind, NodeKind::Tool(_))
            })
            .count();
        let title = if !facts.text.is_empty() {
            facts.text.clone()
        } else if calls > 0 {
            present::called_tools(calls)
        } else if node.status == NodeStatus::Running {
            present::NO_REPLY_YET.to_string()
        } else {
            present::NO_REPLY.to_string()
        };
        ("Model".to_string(), title, meta, took)
    }

    /// The word, title, meta and time of the card of `node`, a call that
    /// is what `facts` say.
    fn tool_words(
        node: &TraceNode,
        facts: &ToolFacts,
        took: Option<String>,
    ) -> (String, String, Option<String>, Option<String>) {
        let target = match &facts.label.target {
            model::LabelTarget::None => String::new(),
            model::LabelTarget::Path(text) | model::LabelTarget::Text(text) => text.clone(),
        };
        let word = if facts.label.verb.is_empty() {
            "Call".to_string()
        } else {
            facts.label.verb.clone()
        };
        let title = if target.is_empty() {
            node.label.clone()
        } else {
            target
        };
        let meta = (!facts.size.is_empty()).then(|| facts.size.clone());
        (word, title, meta, took)
    }

    /// The word, title, meta and time of the card of `node`, a fold of
    /// `calls`.
    fn fold_words(
        &self,
        node: &TraceNode,
        calls: &[NodeId],
        took: Option<String>,
    ) -> (String, String, Option<String>, Option<String>) {
        // The verb its calls share (`Read`), else what they are.
        let held: Vec<&TraceNode> = calls
            .iter()
            .filter_map(|id| self.nodes.iter().find(|node| node.id == *id))
            .collect();
        let verbs: Vec<&str> = held
            .iter()
            .filter_map(|node| match &node.kind {
                NodeKind::Tool(facts) => Some(facts.label.verb.as_str()),
                _ => None,
            })
            .collect();
        let word = match verbs.first() {
            Some(first) if !first.is_empty() && verbs.iter().all(|verb| verb == first) => {
                (*first).to_string()
            }
            _ => "Calls".to_string(),
        };
        // What went wrong among its calls, so a failure or a deny
        // is not hidden in the fold: `1 failed · 2 denied`.
        let counted = |status: NodeStatus| held.iter().filter(|n| n.status == status).count();
        let meta = [
            (NodeStatus::Failed, "failed"),
            (NodeStatus::Denied, "denied"),
            (NodeStatus::Held, "held"),
        ]
        .into_iter()
        .filter_map(|(status, word)| {
            let n = counted(status);
            (n > 0).then(|| format!("{n} {word}"))
        })
        .collect::<Vec<_>>();
        let meta = (!meta.is_empty()).then(|| meta.join(" · "));
        (word, node.label.clone(), meta, took)
    }

    /// Whether a thought with words rides in the request `id`.
    #[must_use]
    pub fn thought_in(&self, id: NodeId) -> bool {
        self.nodes
            .iter()
            .any(|node| node.inside == Some(id) && matches!(node.kind, NodeKind::Thinking))
    }

    /// The calls a request's reply made (`n`), in their order.
    pub fn calls_of(&self, n: u32) -> impl Iterator<Item = &TraceNode> {
        self.nodes
            .iter()
            .filter(move |node| node.request == Some(n) && matches!(node.kind, NodeKind::Tool(_)))
    }

    /// The node of `id`, if this turn holds it.
    #[must_use]
    pub fn node(&self, id: NodeId) -> Option<&TraceNode> {
        self.nodes.iter().find(|node| node.id == id)
    }

    /// The node a step of the detail view (`step`) is: the call itself (not
    /// a wait on it), or the first part of a thought or a draft.
    #[must_use]
    pub fn node_of_step(&self, step: &StepRef) -> Option<&TraceNode> {
        let with = || {
            self.nodes
                .iter()
                .filter(move |node| node.step.as_ref() == Some(step))
        };
        with()
            .find(|node| !matches!(node.kind, NodeKind::Waiting { .. }))
            .or_else(|| with().next())
    }

    /// The row the turn's end is drawn in, once it has ended.
    pub(super) fn end_row(&self) -> Option<usize> {
        self.nodes
            .iter()
            .find(|end| matches!(end.kind, NodeKind::End(_)))
            .map(|end| end.cell.row)
    }

    /// `node` is drawn after the turn's end: it happened between this turn
    /// and the next.
    pub(super) fn after_end(&self, node: &TraceNode) -> bool {
        is_after(self.end_row(), node)
    }

    /// The node `node` is drawn as when nothing is opened: itself, or what
    /// it rides in (a folded call its fold, a request's text its request). A wait
    /// is drawn on its edge however its call is.
    #[must_use]
    pub fn drawn_as(&self, node: &TraceNode) -> NodeId {
        match (&node.kind, node.inside) {
            (NodeKind::Waiting { .. }, _) | (_, None) => node.id,
            (_, Some(container)) => container,
        }
    }

    /// The nodes whose type or title holds `query` (ignoring case), in the
    /// order they are read (row by row, a row from the left), each as the
    /// node it is drawn as ([`Self::drawn_as`]), once. Nothing for an empty
    /// query.
    #[must_use]
    pub fn find(&self, query: &str) -> Vec<NodeId> {
        if query.trim().is_empty() {
            return Vec::new();
        }
        let holds = |text: &str| !detail::occurrences([text], query).is_empty();
        let mut found: Vec<&TraceNode> = self
            .nodes
            .iter()
            .filter(|node| {
                let words = self.words(node);
                // A wait is titled by the call it held: it is found by its
                // word, and the call by its title.
                let waits = matches!(node.kind, NodeKind::Waiting { .. });
                holds(&words.word) || (!waits && holds(&words.title))
            })
            .collect();
        found.sort_by_key(|node| (node.cell.row, reading(node.cell.lane)));
        let mut ids = Vec::new();
        for node in found {
            let id = self.drawn_as(node);
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
        ids
    }
}

/// Where a lane comes in a row as it is read: a wait on the edge into it,
/// then the cards from the left, then what rides beside, then the asides.
const fn reading(lane: Lane) -> (u8, usize) {
    match lane {
        Lane::OnEdge => (0, 0),
        Lane::Spine => (1, 0),
        Lane::Fan { at, .. } => (1, at),
        Lane::Beside { at } => (2, at),
        Lane::Aside { at } => (3, at),
    }
}

/// `node` is drawn past `end_row`, the row of its turn's end.
pub(super) fn is_after(end_row: Option<usize>, node: &TraceNode) -> bool {
    end_row.is_some_and(|row| node.cell.row > row)
}
