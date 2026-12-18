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
    waited_on, when, Fact, FactTone, Share,
};
use super::{Lanes, NodeId, NodeKind, NodeStatus, TraceNode, TraceTurn, Track};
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

impl TraceTurn {
    /// The facts over a step, or any node, in the detail view: its status,
    /// when it started (by the wall clock at `offset`), how long it took, the
    /// time it waited on you and your answer, the request it belongs to and
    /// the size of its result. Its type is the node's word.
    #[must_use]
    pub fn facts(&self, node: &TraceNode, offset: FixedOffset) -> Vec<Fact> {
        if let NodeKind::Request(_) = node.kind {
            return self.request_facts(node, offset);
        }
        if let NodeKind::End(_) = node.kind {
            return self.turn_facts(offset);
        }
        if let NodeKind::Prompt(prompt) = &node.kind {
            return prompt.facts();
        }
        // What the trace draws beside the chain: its own facts, and when.
        let beside = match &node.kind {
            NodeKind::Nudge(nudge) => Some(nudge.facts(node.request)),
            NodeKind::Setting(change) => Some(change.facts(self.after_end(node))),
            NodeKind::Unplaced(counts) => Some(unplaced(counts)),
            _ => None,
        };
        if let Some(mut facts) = beside {
            if !matches!(node.kind, NodeKind::Unplaced(_)) {
                facts.push(when(self, "When", node.began_ms, offset));
            }
            return facts;
        }
        let running = node.status == NodeStatus::Running;
        let mut facts = Vec::new();
        match &node.kind {
            NodeKind::You => {
                facts.push(when(self, "Sent", 0, offset));
                return facts;
            }
            NodeKind::Text { .. } if self.saved => {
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
            self,
            if point { "When" } else { "Started" },
            node.began_ms,
            offset,
        ));
        if !matches!(node.kind, NodeKind::Text { .. }) && !point {
            facts.push(Fact::new("Took", took(node.elapsed_ms, running)));
        }
        match &node.kind {
            NodeKind::Tool(_) => {
                facts.extend(waited_on(self, node.id).map(|fact| fact.toned(FactTone::Warn)));
                if let Some(asked) = asked_on(self, node.id) {
                    facts.extend(asked_facts(asked));
                }
            }
            NodeKind::Waiting { held, asked } => {
                facts.extend(waited_on(self, *held).map(|fact| fact.toned(FactTone::Warn)));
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
    /// the wall clock at `offset`), how long it took, its tokens in and out,
    /// how much of its input the cache gave, its first token, its thought
    /// and the reason the server stopped it.
    #[must_use]
    pub fn request_facts(&self, node: &TraceNode, offset: FixedOffset) -> Vec<Fact> {
        let NodeKind::Request(request) = &node.kind else {
            return self.facts(node, offset);
        };
        let running = node.status == NodeStatus::Running;
        let not_reported = || Fact::new("", present::NOT_REPORTED).toned(FactTone::Quiet);
        let named = |name: &'static str, fact: Fact| Fact { name, ..fact };
        let mut facts = vec![
            Fact::new("Model", request.model.clone()),
            Fact::new("Status", request_status(node, request.ending)).toned(node.status.tone()),
            when(self, "Started", node.began_ms, offset),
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
    /// clock at `offset`), how long it took, its tokens, its requests and
    /// its calls.
    #[must_use]
    pub fn turn_facts(&self, offset: FixedOffset) -> Vec<Fact> {
        let requests = self
            .nodes
            .iter()
            .filter(|node| matches!(node.kind, NodeKind::Request(_)))
            .count();
        // The model's calls: your own runs are not its.
        let calls = self
            .nodes
            .iter()
            .filter(|node| matches!(&node.kind, NodeKind::Tool(call) if !call.yours))
            .count();
        let nudges = self
            .nodes
            .iter()
            .filter(|node| matches!(node.kind, NodeKind::Nudge(_)))
            .count();
        let changes = self
            .nodes
            .iter()
            .filter(|node| matches!(node.kind, NodeKind::Setting(_)))
            .count();
        let mut facts = vec![
            Fact::new("Status", self.outcome.fact()).toned(self.outcome.tone()),
            when(self, "Started", 0, offset),
            Fact::new("Took", turn_took(self)),
        ];
        if self.tokens_in > 0 || self.tokens_out > 0 {
            facts.push(Fact::new(
                "Tokens in",
                present::tokens(u64::from(self.tokens_in)),
            ));
            facts.push(Fact::new(
                "Tokens out",
                present::tokens(u64::from(self.tokens_out)),
            ));
        }
        // Said beside the totals, which leave these requests out: a total
        // that looked whole would be read as the turn's.
        if self.unreported > 0 {
            facts.push(
                Fact::new("Tokens left out", present::reported_none(self.unreported))
                    .toned(FactTone::Quiet),
            );
        }
        if !self.saved {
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

    /// Where the turn's time went: the model, the tools and waiting on you,
    /// each the time its lane was busy (what ran side by side counts once)
    /// and its share of the turn's time. Nothing for a saved turn, whose
    /// times are not kept, or a turn that took no time.
    #[must_use]
    pub fn shares(&self) -> Vec<Share> {
        let lanes = Lanes::of(self);
        if lanes.span_ms == 0 || self.saved {
            return Vec::new();
        }
        [Track::Model, Track::Tools, Track::Waiting]
            .into_iter()
            .map(|track| {
                let mut spans: Vec<(u64, u64)> = lanes
                    .bars
                    .iter()
                    .filter(|bar| bar.track == track)
                    .map(|bar| (bar.began_ms, bar.ended_ms()))
                    .collect();
                spans.sort_unstable();
                // Calls side by side are one stretch of the lane's time.
                let mut ms = 0;
                let mut reach = 0;
                for (from, to) in spans {
                    let from = from.max(reach);
                    if to > from {
                        ms += to - from;
                    }
                    reach = reach.max(to);
                }
                let percent = (ms.saturating_mul(100) / lanes.span_ms).min(100);
                Share {
                    track,
                    ms,
                    percent: u8::try_from(percent).unwrap_or(100),
                }
            })
            .collect()
    }
}
