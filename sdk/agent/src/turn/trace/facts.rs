//! What a frontend says of one node of the trace beyond its card
//! (`docs/design/app.md` §16, "Reading a node" and "The caption"): the caption
//! a node shows when the pointer rests on it (its type, its title whole and a
//! few facts, never a payload), the facts over a step in the detail view, a
//! request's and a turn's own facts, where a turn's time went, and which
//! nodes a search finds. Every word of them is here, so any frontend that
//! draws the trace says the same.

use std::time::Duration;

use chrono::FixedOffset;
use model::StopReason;

use super::{NodeId, NodeKind, NodeStatus, Outcome, StepRef, TraceNode, TraceTurn, Track};
use crate::turn::{detail, Block, Transcript};
use crate::{present, RequestEnding};

/// The most facts a caption holds.
pub const CAPTION_FACTS: usize = 4;

/// How a fact's value reads, for a frontend to colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FactTone {
    Plain,
    /// Nothing to say: `not reported`.
    Quiet,
    /// The turn stood waiting on you.
    Warn,
    /// It failed, was denied or was stopped.
    Err,
}

/// One fact: its name and its value, as the caption and the detail view
/// set them side by side.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fact {
    pub name: &'static str,
    pub value: String,
    pub tone: FactTone,
    /// A list too long to read on one line (tool names, calls), one item a
    /// row: `value` then counts them (`32 tools`), which is all a caption
    /// says. Empty for a fact of one value.
    pub items: Vec<String>,
}

/// Items of a list that share a prefix: what they share up to their last
/// `__` (an MCP tool's `mcp__{plugin}__`), empty for none, and what is left
/// of each.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListGroup {
    pub prefix: String,
    pub rests: Vec<String>,
}

impl ListGroup {
    /// The group's name in words: an MCP tool's plugin and server
    /// (`lulu-chrome`, `lulu-playwright · browser`); `None` with no prefix.
    #[must_use]
    pub fn label(&self) -> Option<String> {
        group_label(&self.prefix)
    }
}

/// `items` grouped by their prefix ([`ListGroup`]), each group where its
/// first item stands, its items in their order.
#[must_use]
pub fn list_groups(items: &[String]) -> Vec<ListGroup> {
    let mut groups: Vec<ListGroup> = Vec::new();
    for item in items {
        let (prefix, rest) = item
            .rfind("__")
            .map_or(("", item.as_str()), |at| item.split_at(at + 2));
        // An item that is all prefix (`mcp__x__`) keeps its whole name.
        let (prefix, rest) = if rest.is_empty() {
            ("", item.as_str())
        } else {
            (prefix, rest)
        };
        match groups.iter_mut().find(|group| group.prefix == prefix) {
            Some(group) => group.rests.push(rest.to_string()),
            None => groups.push(ListGroup {
                prefix: prefix.to_string(),
                rests: vec![rest.to_string()],
            }),
        }
    }
    groups
}

/// A prefix in words: `mcp__lulu-chrome__` is `lulu-chrome`, each further
/// `__` a ` · `; `None` for no prefix.
#[must_use]
pub fn group_label(prefix: &str) -> Option<String> {
    let inner = prefix.strip_prefix("mcp__").unwrap_or(prefix);
    let inner = inner.strip_suffix("__").unwrap_or(inner);
    (!inner.is_empty()).then(|| inner.replace("__", present::FACT_SEPARATOR))
}

/// A list of at most this many items, this many characters together, is
/// read on its fact's line; a longer one is a list of its own.
const INLINE_ITEMS: usize = 3;
const INLINE_CHARS: usize = 48;

impl Fact {
    pub(super) fn new(name: &'static str, value: impl Into<String>) -> Self {
        Self {
            name,
            value: value.into(),
            tone: FactTone::Plain,
            items: Vec::new(),
        }
    }

    /// `items` as one fact: on its line, joined, when short; else counted
    /// (`32 tools`, `one` and `many` naming an item) with the items a row
    /// each.
    pub(super) fn list(name: &'static str, items: &[String], one: &str, many: &str) -> Self {
        let joined = items.join(", ");
        if items.len() <= INLINE_ITEMS && joined.chars().count() <= INLINE_CHARS {
            return Self::new(name, joined);
        }
        Self {
            items: items.to_vec(),
            ..Self::new(name, present::count_of(items.len(), one, many))
        }
    }

    pub(super) fn toned(mut self, tone: FactTone) -> Self {
        self.tone = tone;
        self
    }
}

/// What a node's caption says: its type in a word, its title whole, and at
/// most [`CAPTION_FACTS`] facts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Caption {
    pub word: String,
    pub title: String,
    pub facts: Vec<Fact>,
}

/// How much of a turn's time went to one of its lanes: the time the lane was
/// busy (calls side by side count once) and its share of the turn's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Share {
    pub track: Track,
    pub ms: u64,
    /// Percent of the turn's time, 0 to 100.
    pub percent: u8,
}

impl Share {
    /// The lane's name as the share says it.
    #[must_use]
    pub const fn name(&self) -> &'static str {
        match self.track {
            Track::You => "You",
            Track::Model => "Model",
            Track::Tools => "Tools",
            Track::Waiting => "Waiting on you",
        }
    }

    /// The share in words: `62% · 4.1s`.
    #[must_use]
    pub fn words(&self) -> String {
        format!(
            "{}%{}{}",
            self.percent,
            present::FACT_SEPARATOR,
            present::duration(self.ms)
        )
    }
}

impl NodeStatus {
    /// The status as a fact says it: `Done`, `Waiting on you`, `Denied`.
    #[must_use]
    pub const fn fact(self) -> &'static str {
        match self {
            Self::Running => "Running",
            Self::Waiting => "Waiting on you",
            Self::Done => "Done",
            Self::Failed => "Failed",
            Self::Denied => "Denied",
            Self::Held => present::STEP_HELD,
            Self::Stopped => "Stopped",
        }
    }

    const fn tone(self) -> FactTone {
        match self {
            Self::Waiting => FactTone::Warn,
            Self::Failed | Self::Denied | Self::Stopped => FactTone::Err,
            Self::Held => FactTone::Quiet,
            Self::Running | Self::Done => FactTone::Plain,
        }
    }
}

impl Outcome {
    /// How the turn ended, as a fact says it.
    #[must_use]
    pub const fn fact(self) -> &'static str {
        match self {
            Self::Running => "Running",
            Self::Done => "Done",
            Self::Cancelled => "Stopped",
            Self::Incomplete => "Stopped early",
            Self::Failed => "Failed",
        }
    }

    const fn tone(self) -> FactTone {
        match self {
            Self::Running | Self::Done => FactTone::Plain,
            Self::Cancelled | Self::Incomplete | Self::Failed => FactTone::Err,
        }
    }
}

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

/// How long something took, `so far` while it runs.
fn took(ms: u64, running: bool) -> String {
    let took = present::duration(ms);
    if running {
        format!("{took} so far")
    } else {
        took
    }
}

/// `count` of something, in a fact: `3`.
fn count(count: usize) -> String {
    count.to_string()
}

impl TraceTurn {
    /// Fact `name`: when `ms` into the turn was by the wall clock, at
    /// `offset`. A saved turn kept no time (its `began` is when it was
    /// replayed), and says so.
    fn when(&self, name: &'static str, ms: u64, offset: FixedOffset) -> Fact {
        if self.saved {
            return Fact::new(name, present::NOT_KEPT).toned(FactTone::Quiet);
        }
        Fact::new(
            name,
            present::time_of_day(self.began + Duration::from_millis(ms), offset),
        )
    }

    fn running(&self) -> bool {
        self.outcome == Outcome::Running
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

    /// The waits on the call `id`, and what you answered to the last: `3.1s,
    /// allowed`. `None` when it never waited on you.
    fn waited_on(&self, id: NodeId) -> Option<Fact> {
        let waits: Vec<&TraceNode> = self
            .nodes
            .iter()
            .filter(|node| matches!(node.kind, NodeKind::Waiting { held, .. } if held == id))
            .collect();
        let last = waits.last()?;
        let total = waits.iter().map(|wait| wait.elapsed_ms).sum();
        let for_session = matches!(
            &last.kind,
            NodeKind::Waiting { asked, .. } if asked.for_session
        );
        let answer = match last.status {
            NodeStatus::Waiting => return Some(waiting(total)),
            NodeStatus::Done if for_session => "allowed for this session",
            NodeStatus::Done => "allowed",
            NodeStatus::Denied => "denied",
            _ => "no answer",
        };
        Some(Fact::new(
            "Waited on you",
            format!("{}, {answer}", present::duration(total)),
        ))
    }

    /// What the last question on the call `id` said beyond the call, when
    /// it was asked about.
    fn asked_on(&self, id: NodeId) -> Option<&super::Asked> {
        self.nodes.iter().rev().find_map(|node| match &node.kind {
            NodeKind::Waiting { held, asked } if *held == id => Some(asked),
            _ => None,
        })
    }

    /// The caption of `node`, one of this turn's: its type, its title and
    /// the facts that tell whether to open it. Your message's time is read
    /// by the wall clock at `offset`.
    #[must_use]
    pub fn caption(&self, node: &TraceNode, offset: FixedOffset) -> Caption {
        let words = self.words(node);
        let running = node.status == NodeStatus::Running;
        let mut facts = Vec::new();
        match &node.kind {
            NodeKind::You => facts.push(self.when("Sent", 0, offset)),
            NodeKind::Prompt(prompt) => facts.extend(prompt.caption()),
            NodeKind::Request(request) => {
                facts.push(Fact::new("Took", took(node.elapsed_ms, running)));
                // Its tokens and its cache read come with its end.
                if !running {
                    facts.push(request_tokens(request));
                    facts.push(cache_read(request.cache_read_percent));
                }
                if request.thought_ms > 0 {
                    facts.push(Fact::new("Thought", present::duration(request.thought_ms)));
                }
            }
            NodeKind::Tool(call) => {
                facts.push(status(node.status));
                // What lulu did and why, for a call it refused to run.
                facts.extend(call.held.map(|held| Fact::new("Why", held.notice())));
                facts.push(Fact::new("Took", took(node.elapsed_ms, running)));
                if !call.size.is_empty() {
                    facts.push(Fact::new("Result", call.size.clone()));
                }
                facts.extend(
                    self.waited_on(node.id)
                        .map(|fact| fact.toned(FactTone::Warn)),
                );
            }
            NodeKind::Fold { calls } => {
                facts.push(status(node.status));
                facts.push(Fact::new("Took", took(node.elapsed_ms, running)));
                facts.push(Fact::new("Calls", count(calls.len())));
                let waited: u64 = self
                    .nodes
                    .iter()
                    .filter(|wait| {
                        matches!(wait.kind, NodeKind::Waiting { held, .. } if calls.contains(&held))
                    })
                    .map(|wait| wait.elapsed_ms)
                    .sum();
                if waited > 0 {
                    facts.push(waiting(waited));
                }
            }
            NodeKind::Waiting { asked, .. } => {
                facts.push(status(node.status));
                facts.push(waiting(node.elapsed_ms));
                facts.extend(asked_facts(asked));
            }
            NodeKind::End(_) => {
                facts.push(Fact::new("Took", present::duration(self.elapsed_ms)));
                facts.push(tokens(self.tokens_in, self.tokens_out));
            }
            NodeKind::Thinking | NodeKind::Draft { .. } | NodeKind::Hook => {
                facts.push(Fact::new("Took", took(node.elapsed_ms, running)));
            }
            NodeKind::Context(context) => {
                if !is_point(&node.kind) {
                    facts.push(Fact::new("Took", took(node.elapsed_ms, running)));
                }
                facts.extend(context.facts());
            }
            NodeKind::Nudge(nudge) => facts.extend(nudge.facts(node.request)),
            NodeKind::Setting(change) => facts.extend(change.facts(self.after_end(node))),
            NodeKind::Unplaced(counts) => facts.extend(unplaced(counts)),
            NodeKind::Text { .. } => {}
        }
        facts.truncate(CAPTION_FACTS);
        Caption {
            word: words.word,
            title: words.title,
            facts,
        }
    }

    /// The caption of the whole turn, as its block at Far shows it: its
    /// status, its time and its tokens.
    #[must_use]
    pub fn turn_caption(&self) -> Caption {
        Caption {
            word: format!("Turn {}", self.n),
            title: self
                .nodes
                .iter()
                .find(|node| matches!(node.kind, NodeKind::You))
                .map_or_else(String::new, |you| you.label.clone()),
            facts: vec![
                Fact::new("Status", self.outcome.fact()).toned(self.outcome.tone()),
                Fact::new("Took", self.turn_took()),
                tokens(self.tokens_in, self.tokens_out),
            ],
        }
    }

    fn turn_took(&self) -> String {
        if self.saved {
            present::NOT_KEPT.to_string()
        } else {
            took(self.elapsed_ms, self.running())
        }
    }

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
                facts.push(self.when("When", node.began_ms, offset));
            }
            return facts;
        }
        let running = node.status == NodeStatus::Running;
        let mut facts = Vec::new();
        match &node.kind {
            NodeKind::You => {
                facts.push(self.when("Sent", 0, offset));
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
        facts.push(self.when(
            if point { "When" } else { "Started" },
            node.began_ms,
            offset,
        ));
        if !matches!(node.kind, NodeKind::Text { .. }) && !point {
            facts.push(Fact::new("Took", took(node.elapsed_ms, running)));
        }
        match &node.kind {
            NodeKind::Tool(_) => {
                facts.extend(
                    self.waited_on(node.id)
                        .map(|fact| fact.toned(FactTone::Warn)),
                );
                if let Some(asked) = self.asked_on(node.id) {
                    facts.extend(asked_facts(asked));
                }
            }
            NodeKind::Waiting { held, asked } => {
                facts.extend(self.waited_on(*held).map(|fact| fact.toned(FactTone::Warn)));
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
            facts.extend(call.rewrite.iter().flat_map(super::Rewrite::facts));
        }
        if let NodeKind::Context(context) = &node.kind {
            facts.extend(context.facts());
        }
        facts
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
            self.when("Started", node.began_ms, offset),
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
            self.when("Started", 0, offset),
            Fact::new("Took", self.turn_took()),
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
        let lanes = self.lanes();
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
const fn reading(lane: super::Lane) -> (u8, usize) {
    match lane {
        super::Lane::OnEdge => (0, 0),
        super::Lane::Spine => (1, 0),
        super::Lane::Fan { at, .. } => (1, at),
        super::Lane::Beside { at } => (2, at),
        super::Lane::Aside { at } => (3, at),
    }
}

/// A node that is a moment, not a span: a shed or a cut aside its row.
const fn is_point(kind: &NodeKind) -> bool {
    matches!(
        kind,
        NodeKind::Context(super::ContextAside::Shed(_) | super::ContextAside::Cut)
    )
}

/// `node` is drawn past `end_row`, the row of its turn's end.
pub(super) fn is_after(end_row: Option<usize>, node: &TraceNode) -> bool {
    end_row.is_some_and(|row| node.cell.row > row)
}

/// What could not be placed, a fact a kind.
fn unplaced(counts: &[(super::Unplaced, u32)]) -> Vec<Fact> {
    counts
        .iter()
        .map(|(what, n)| Fact::new("Not placed", format!("{} × {n}", what.words())))
        .collect()
}

fn status(status: NodeStatus) -> Fact {
    Fact::new("Status", status.fact()).toned(status.tone())
}

/// What a question said beyond its call: how far an allow for this session
/// reached (`Allowed from then on` · `cargo test`), then each reason the gate
/// found the call risky, in `warn` (`Risk` · `deletes your home directory ·
/// ~`).
fn asked_facts(asked: &super::Asked) -> impl Iterator<Item = Fact> + '_ {
    let rule = asked
        .rule
        .as_ref()
        .filter(|_| asked.for_session)
        .map(|rule| Fact::new("Allowed from then on", rule.clone()));
    let risks = asked.findings.iter().map(|finding| {
        let value = match &finding.target {
            Some(target) => format!("{} · {target}", finding.reason),
            None => finding.reason.clone(),
        };
        Fact::new("Risk", value).toned(FactTone::Warn)
    });
    rule.into_iter().chain(risks)
}

fn waiting(ms: u64) -> Fact {
    Fact::new("Waited on you", present::duration(ms)).toned(FactTone::Warn)
}

/// A request's tokens as a caption says them; `not reported` where the
/// server sent none, never a count of zero.
fn request_tokens(request: &super::RequestFacts) -> Fact {
    if !request.counted() {
        return Fact::new("Tokens", present::NOT_REPORTED).toned(FactTone::Quiet);
    }
    let input = u64::from(request.usage.input_tokens);
    Fact::new(
        "Tokens",
        if request.output_counted() {
            present::tokens_in_out(input, u64::from(request.usage.output_tokens))
        } else {
            present::tokens_in_only(input)
        },
    )
}

fn tokens(input: u32, output: u32) -> Fact {
    Fact::new(
        "Tokens",
        present::tokens_in_out(u64::from(input), u64::from(output)),
    )
}

/// What the stream of a request said when it broke during a tool call: the
/// server's own error, and each call it delivered first, by name and the
/// first line with words in it of its arguments.
fn broke_facts(broke: &crate::StreamBreak) -> Vec<Fact> {
    let mut facts = Vec::new();
    if let Some(code) = &broke.code {
        facts.push(Fact::new("Error code", code.clone()).toned(FactTone::Err));
    }
    facts.push(Fact::new("Error", broke.message.clone()).toned(FactTone::Err));
    if !broke.calls.is_empty() {
        let items: Vec<String> = broke
            .calls
            .iter()
            .map(|call| {
                let first = call
                    .args
                    .lines()
                    .find(|line| !line.trim().is_empty())
                    .unwrap_or_default();
                present::broken_call(&call.name, first.trim(), call.bytes)
            })
            .collect();
        facts.push(Fact::list("Calls delivered", &items, "call", "calls"));
    }
    facts
}

fn cache_read(percent: Option<u8>) -> Fact {
    match percent {
        Some(percent) => Fact::new("Cache read", format!("{percent}%")),
        None => Fact::new("Cache read", present::NOT_REPORTED).toned(FactTone::Quiet),
    }
}

impl Transcript {
    /// The text request `n` of turn `turn` (from 0) wrote, whole: the text
    /// blocks its parts became, a reply continued past the length limit
    /// whole in each request it ran in. `None` when it wrote none, or the
    /// blocks no longer count what the record does (some were dropped past
    /// the cap or taken back); then the first of it the record kept stands
    /// in, cut.
    #[must_use]
    pub fn request_text(&self, turn: usize, n: u32) -> Option<String> {
        let log = &self.marks.get(turn)?.log;
        let request = log.requests.iter().rev().find(|request| request.n == n)?;
        self.request_blocks(turn, n, super::record::PartKind::Text)
            .or_else(|| {
                let head = request.head.trim_end();
                (!head.trim().is_empty()).then(|| head.to_string())
            })
    }

    /// What request `n` of turn `turn` (from 0) thought, whole: the thought
    /// blocks its parts became, a thought carried on past the length limit
    /// whole in each request it ran in. `None` when it thought nothing with
    /// words, or the blocks no longer count what the record does; then the
    /// first line of each of its thoughts the record kept stands in.
    #[must_use]
    pub fn request_thought(&self, turn: usize, n: u32) -> Option<String> {
        let log = &self.marks.get(turn)?.log;
        self.request_blocks(turn, n, super::record::PartKind::Thinking)
            .or_else(|| {
                let heads: Vec<&str> = log
                    .parts
                    .iter()
                    .filter(|part| {
                        part.kind == super::record::PartKind::Thinking
                            && part.request == Some(n)
                            && part.shown
                    })
                    .map(|part| part.head.trim_end())
                    .collect();
                (!heads.is_empty()).then(|| heads.join("\n\n"))
            })
    }

    /// The blocks of `kind` (text or thought) request `n` of turn `turn`
    /// streamed, whole and joined, matched to the record's parts of that
    /// kind; `None` when it streamed none with words, or the blocks no
    /// longer count what the record does.
    fn request_blocks(&self, turn: usize, n: u32, kind: super::record::PartKind) -> Option<String> {
        let view = self.turn_view(turn)?;
        let log = &self.marks.get(turn)?.log;
        // The parts of `kind`, grouped by the block each group is.
        let mut groups: Vec<Vec<&super::record::PartLog>> = Vec::new();
        for part in &log.parts {
            if part.kind != kind {
                continue;
            }
            match groups.last_mut() {
                Some(group) if part.continues => group.push(part),
                _ => groups.push(vec![part]),
            }
        }
        groups.retain(|group| group.iter().any(|part| part.shown));
        let thinking = kind == super::record::PartKind::Thinking;
        let blocks: Vec<&str> = view
            .blocks
            .iter()
            .filter_map(|block| match block {
                Block::Text { text } if !thinking => Some(text.as_str()),
                Block::Thinking { text, .. } if thinking => Some(text.as_str()),
                _ => None,
            })
            .filter(|text| !text.trim().is_empty())
            .collect();
        if groups.len() != blocks.len() {
            return None;
        }
        let texts: Vec<&str> = groups
            .iter()
            .zip(&blocks)
            .filter(|(group, _)| group.iter().any(|part| part.request == Some(n)))
            .map(|(_, text)| text.trim_end())
            .collect();
        (!texts.is_empty()).then(|| texts.join("\n\n"))
    }

    /// The message that began turn `turn` (from 0), whole.
    #[must_use]
    pub fn message_of(&self, turn: usize) -> Option<String> {
        self.marks.get(turn)?.message.clone()
    }

    /// The answer of turn `turn` (from 0), whole: what a saved turn keeps.
    #[must_use]
    pub fn answer_of(&self, turn: usize) -> Option<String> {
        let answer = self.turn_view(turn)?.answer();
        (!answer.trim().is_empty()).then_some(answer)
    }
}
