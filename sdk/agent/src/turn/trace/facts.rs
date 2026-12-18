//! What a frontend says of one node of the trace beyond its card
//! (`docs/design/app.md` §16, "Reading a node"): the facts over a step in
//! the detail view, a request's and a turn's own facts and where a turn's
//! time went. Every word of them is here or, for the caption a node shows
//! when the pointer rests on it and what a fact is made of, in
//! `caption.rs`, so any frontend that draws the trace says the same.

use chrono::FixedOffset;
use model::StopReason;

use super::caption::{
    asked_facts, broke_facts, cache_read, count, is_point, status, took, turn_took, unplaced,
    waited_on, when, Fact, FactTone,
};
use super::{NodeId, NodeKind, NodeStatus, TraceNode, TraceTurn};
use crate::{present, RequestEnding};

/// How the stream of a request ended, from its status and its own end.
fn request_status(node: &TraceNode, ending: Option<RequestEnding>) -> &'static str {
    match (node.status, ending) {
        (NodeStatus::Running, _) => "Running",
        (_, Some(RequestEnding::Answered)) => "Answered",
        (_, Some(RequestEnding::Failed)) => "Failed",
        (_, Some(RequestEnding::Stopped)) => "Stopped by the run",
        (status, None) => status.fact(),
    }
}

/// The reason the server gave for ending a reply, as a fact says it.
const fn stop_words(stop: &StopReason) -> &'static str {
    match stop {
        StopReason::EndTurn => "End of reply",
        StopReason::ToolUse => "Tool calls",
        StopReason::MaxTokens => "Length limit",
    }
}

/// What a request that is known to run under a turn is called in a fact.
fn request_name(n: u32) -> String {
    format!("Request {n}")
}

/// What the last question on the call `id` said beyond the call, when
/// it was asked about.
fn asked_on(turn: &TraceTurn, id: NodeId) -> Option<&super::Asked> {
    turn.nodes.iter().rev().find_map(|node| match &node.kind {
        NodeKind::Waiting { held, asked } if *held == id => Some(asked),
        _ => None,
    })
}

/// Reads what the detail view says of a turn's nodes, its requests and the
/// turn itself, its times by the wall clock at one offset: a reader, not a
/// record of facts (as `RequestFacts` and `ToolFacts` are).
#[derive(Debug, Clone, Copy)]
pub struct FactReader<'a> {
    turn: &'a TraceTurn,
    offset: FixedOffset,
}

impl<'a> FactReader<'a> {
    /// The reader of `turn`'s facts, its times by the wall clock at
    /// `offset`.
    #[must_use]
    pub const fn at(turn: &'a TraceTurn, offset: FixedOffset) -> Self {
        Self { turn, offset }
    }

    /// The facts over a step, or any node, in the detail view: its status,
    /// when it started (by the wall clock at the reader's offset), how long it took, the
    /// time it waited on you and your answer, the request it belongs to and
    /// the size of its result. Its type is the node's word.
    #[must_use]
    pub fn node(&self, node: &TraceNode) -> Vec<Fact> {
        if let NodeKind::Request(_) = node.kind {
            return self.request(node);
        }
        if let NodeKind::End(_) = node.kind {
            return self.turn();
        }
        if let NodeKind::Prompt(prompt) = &node.kind {
            return prompt.facts();
        }
        // What the trace draws beside the chain: its own facts, and when.
        let beside = match &node.kind {
            NodeKind::Nudge(nudge) => Some(nudge.facts(node.request)),
            NodeKind::Setting(change) => Some(change.facts(self.turn.after_end(node))),
            NodeKind::Unplaced(counts) => Some(unplaced(counts)),
            _ => None,
        };
        if let Some(mut facts) = beside {
            if !matches!(node.kind, NodeKind::Unplaced(_)) {
                facts.push(when(self.turn, "When", node.began_ms, self.offset));
            }
            return facts;
        }
        let running = node.status == NodeStatus::Running;
        let mut facts = Vec::new();
        match &node.kind {
            NodeKind::You => {
                facts.push(when(self.turn, "Sent", 0, self.offset));
                return facts;
            }
            NodeKind::Text { .. } if self.turn.saved => {
                facts.push(Fact::new("Status", present::NOT_KEPT).toned(FactTone::Quiet));
                return facts;
            }
            _ => {}
        }
        // A shed or a cut is a moment: it has no status or time of its own.
        let point = is_point(&node.kind);
        if !point {
            facts.push(status(node.status));
        }
        facts.push(when(
            self.turn,
            if point { "When" } else { "Started" },
            node.began_ms,
            self.offset,
        ));
        if !matches!(node.kind, NodeKind::Text { .. }) && !point {
            facts.push(Fact::new("Took", took(node.elapsed_ms, running)));
        }
        match &node.kind {
            NodeKind::Tool(_) => {
                facts.extend(waited_on(self.turn, node.id).map(|fact| fact.toned(FactTone::Warn)));
                if let Some(asked) = asked_on(self.turn, node.id) {
                    facts.extend(asked_facts(asked));
                }
            }
            NodeKind::Waiting { held, asked } => {
                facts.extend(waited_on(self.turn, *held).map(|fact| fact.toned(FactTone::Warn)));
                facts.extend(asked_facts(asked));
            }
            NodeKind::Fold { calls } => facts.push(Fact::new("Calls", count(calls.len()))),
            _ => {}
        }
        if let Some(n) = node.request {
            facts.push(Fact::new("Request", request_name(n)));
        }
        if let NodeKind::Tool(call) = &node.kind {
            if !call.size.is_empty() {
                facts.push(Fact::new("Result", call.size.clone()));
            }
            if call.yours {
                facts.push(Fact::new("Ran by", "you"));
            }
            facts.extend(call.rewrite.iter().flat_map(super::RewrittenCall::facts));
        }
        if let NodeKind::Context(context) = &node.kind {
            facts.extend(context.facts());
        }
        facts
    }

    /// A request's own facts: its model, how it ended, when it started (by
    /// the wall clock at the reader's offset), how long it took, its tokens in and out,
    /// how much of its input the cache gave, its first token, its thought
    /// and the reason the server stopped it.
    #[must_use]
    pub fn request(&self, node: &TraceNode) -> Vec<Fact> {
        let NodeKind::Request(request) = &node.kind else {
            return self.node(node);
        };
        let running = node.status == NodeStatus::Running;
        let not_reported = || Fact::new("", present::NOT_REPORTED).toned(FactTone::Quiet);
        let named = |name: &'static str, fact: Fact| Fact { name, ..fact };
        let mut facts = vec![
            Fact::new("Model", request.model.clone()),
            Fact::new("Status", request_status(node, request.ending)).toned(node.status.tone()),
            when(self.turn, "Started", node.began_ms, self.offset),
            Fact::new("Took", took(node.elapsed_ms, running)),
        ];
        // What the server reports comes with the request's end: while it
        // runs there is nothing to say of it yet.
        if running {
            if request.thought_ms > 0 {
                facts.push(Fact::new("Thought", present::duration(request.thought_ms)));
            }
            return facts;
        }
        if request.counted() {
            facts.push(Fact::new(
                "Tokens in",
                present::tokens(u64::from(request.usage.input_tokens)),
            ));
            facts.push(if request.output_counted() {
                Fact::new(
                    "Tokens out",
                    present::tokens(u64::from(request.usage.output_tokens)),
                )
            } else {
                // A stream that broke after its first report knows its
                // input, not its output.
                named("Tokens out", not_reported())
            });
        } else {
            facts.push(named("Tokens", not_reported()));
        }
        facts.push(cache_read(request.cache_read_percent));
        facts.push(match request.first_token_ms {
            Some(ms) => Fact::new("First token", present::duration(ms)),
            None => named("First token", not_reported()),
        });
        if request.thought_ms > 0 {
            facts.push(Fact::new("Thought", present::duration(request.thought_ms)));
        }
        match &request.stop {
            Some(stop) => facts.push(Fact::new("Stopped on", stop_words(stop))),
            None => facts.push(named("Stopped on", not_reported())),
        }
        if let Some(broke) = &request.broke {
            facts.extend(broke_facts(broke));
        }
        facts
    }

    /// The turn's own facts: how it ended, when it started (by the wall
    /// clock at the reader's offset), how long it took, its tokens, its requests and
    /// its calls.
    #[must_use]
    pub fn turn(&self) -> Vec<Fact> {
        let requests = self
            .turn
            .nodes
            .iter()
            .filter(|node| matches!(node.kind, NodeKind::Request(_)))
            .count();
        // The model's calls: your own runs are not its.
        let calls = self
            .turn
            .nodes
            .iter()
            .filter(|node| matches!(&node.kind, NodeKind::Tool(call) if !call.yours))
            .count();
        let nudges = self
            .turn
            .nodes
            .iter()
            .filter(|node| matches!(node.kind, NodeKind::Nudge(_)))
            .count();
        let changes = self
            .turn
            .nodes
            .iter()
            .filter(|node| matches!(node.kind, NodeKind::Setting(_)))
            .count();
        let mut facts = vec![
            Fact::new("Status", self.turn.outcome.fact()).toned(self.turn.outcome.tone()),
            when(self.turn, "Started", 0, self.offset),
            Fact::new("Took", turn_took(self.turn)),
        ];
        if self.turn.tokens_in > 0 || self.turn.tokens_out > 0 {
            facts.push(Fact::new(
                "Tokens in",
                present::tokens(u64::from(self.turn.tokens_in)),
            ));
            facts.push(Fact::new(
                "Tokens out",
                present::tokens(u64::from(self.turn.tokens_out)),
            ));
        }
        // Said beside the totals, which leave these requests out: a total
        // that looked whole would be read as the turn's.
        if self.turn.unreported > 0 {
            facts.push(
                Fact::new(
                    "Tokens left out",
                    present::reported_none(self.turn.unreported),
                )
                .toned(FactTone::Quiet),
            );
        }
        if !self.turn.saved {
            facts.push(Fact::new("Requests", count(requests)));
            facts.push(Fact::new("Calls", count(calls)));
            if nudges > 0 {
                facts.push(Fact::new("Nudges", count(nudges)));
            }
        }
        if changes > 0 {
            facts.push(Fact::new("Settings changed", count(changes)));
        }
        facts
    }
}
