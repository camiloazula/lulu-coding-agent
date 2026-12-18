//! The caption a node or a turn shows when the pointer rests on it
//! (`docs/design/app.md` §16, "The caption": its type, its title whole and a
//! few facts, never a payload), and what a caption and a node's facts are
//! made of: [`Fact`] and its tone, [`Caption`], [`Share`], the grouping of a
//! list fact, and the facts every kind of node can show.

use std::time::Duration;

use chrono::FixedOffset;

use super::{Lanes, NodeId, NodeKind, NodeStatus, TraceNode, TraceTurn, Track, TurnStatus};
use crate::present;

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

impl Caption {
    /// The caption of `node`, one of `turn`'s: its type, its title and
    /// the facts that tell whether to open it. Your message's time is read
    /// by the wall clock at `offset`.
    #[must_use]
    pub fn of(turn: &TraceTurn, node: &TraceNode, offset: FixedOffset) -> Self {
        let words = turn.words(node);
        let running = node.status == NodeStatus::Running;
        let mut facts = Vec::new();
        match &node.kind {
            NodeKind::You => facts.push(when(turn, "Sent", 0, offset)),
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
                facts.extend(waited_on(turn, node.id).map(|fact| fact.toned(FactTone::Warn)));
            }
            NodeKind::Fold { calls } => {
                facts.push(status(node.status));
                facts.push(Fact::new("Took", took(node.elapsed_ms, running)));
                facts.push(Fact::new("Calls", count(calls.len())));
                let waited: u64 = turn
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
                facts.push(Fact::new("Took", present::duration(turn.elapsed_ms)));
                facts.push(tokens(turn.tokens_in, turn.tokens_out));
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
            NodeKind::Setting(change) => facts.extend(change.facts(turn.after_end(node))),
            NodeKind::Unplaced(counts) => facts.extend(unplaced(counts)),
            NodeKind::Text { .. } => {}
        }
        facts.truncate(CAPTION_FACTS);
        Self {
            word: words.word,
            title: words.title,
            facts,
        }
    }

    /// The caption of the whole of `turn`, as its block at Far shows it: its
    /// status, its time and its tokens.
    #[must_use]
    pub fn of_turn(turn: &TraceTurn) -> Self {
        Self {
            word: format!("Turn {}", turn.n),
            title: turn
                .nodes
                .iter()
                .find(|node| matches!(node.kind, NodeKind::You))
                .map_or_else(String::new, |you| you.label.clone()),
            facts: vec![
                Fact::new("Status", turn.outcome.fact()).toned(turn.outcome.tone()),
                Fact::new("Took", turn_took(turn)),
                tokens(turn.tokens_in, turn.tokens_out),
            ],
        }
    }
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

    /// Where `turn`'s time went: the model, the tools and waiting on you,
    /// each the time its lane was busy (what ran side by side counts once)
    /// and its share of the turn's time. Nothing for a saved turn, whose
    /// times are not kept, or a turn that took no time.
    #[must_use]
    pub fn of(turn: &TraceTurn) -> Vec<Self> {
        let lanes = Lanes::of(turn);
        if lanes.span_ms == 0 || turn.saved {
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
                Self {
                    track,
                    ms,
                    percent: u8::try_from(percent).unwrap_or(100),
                }
            })
            .collect()
    }
}

/// What could not be placed, a fact a kind.
pub(super) fn unplaced(counts: &[(super::Unplaced, u32)]) -> Vec<Fact> {
    counts
        .iter()
        .map(|(what, n)| Fact::new("Not placed", format!("{} × {n}", what.words())))
        .collect()
}

/// What a question said beyond its call: how far an allow for this session
/// reached (`Allowed from then on` · `cargo test`), then each reason the gate
/// found the call risky, in `warn` (`Risk` · `deletes your home directory ·
/// ~`).
pub(super) fn asked_facts(asked: &super::Asked) -> impl Iterator<Item = Fact> + '_ {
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

pub(super) fn waiting(ms: u64) -> Fact {
    Fact::new("Waited on you", present::duration(ms)).toned(FactTone::Warn)
}

/// A request's tokens as a caption says them; `not reported` where the
/// server sent none, never a count of zero.
pub(super) fn request_tokens(request: &super::RequestFacts) -> Fact {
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

pub(super) fn tokens(input: u32, output: u32) -> Fact {
    Fact::new(
        "Tokens",
        present::tokens_in_out(u64::from(input), u64::from(output)),
    )
}

/// What the stream of a request said when it broke during a tool call: the
/// server's own error, and each call it delivered first, by name and the
/// first line with words in it of its arguments.
pub(super) fn broke_facts(broke: &crate::StreamBreak) -> Vec<Fact> {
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

pub(super) fn cache_read(percent: Option<u8>) -> Fact {
    match percent {
        Some(percent) => Fact::new("Cache read", format!("{percent}%")),
        None => Fact::new("Cache read", present::NOT_REPORTED).toned(FactTone::Quiet),
    }
}

/// Fact `name`: when `ms` into `turn` was by the wall clock, at
/// `offset`. A saved turn kept no time (its `began` is when it was
/// replayed), and says so.
pub(super) fn when(turn: &TraceTurn, name: &'static str, ms: u64, offset: FixedOffset) -> Fact {
    if turn.saved {
        return Fact::new(name, present::NOT_KEPT).toned(FactTone::Quiet);
    }
    Fact::new(
        name,
        present::time_of_day(turn.began + Duration::from_millis(ms), offset),
    )
}

/// The waits on the call `id` of `turn`, and what you answered to the last: `3.1s,
/// allowed`. `None` when it never waited on you.
pub(super) fn waited_on(turn: &TraceTurn, id: NodeId) -> Option<Fact> {
    let waits: Vec<&TraceNode> = turn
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
pub(super) fn asked_on(turn: &TraceTurn, id: NodeId) -> Option<&super::Asked> {
    turn.nodes.iter().rev().find_map(|node| match &node.kind {
        NodeKind::Waiting { held, asked } if *held == id => Some(asked),
        _ => None,
    })
}

/// How long `turn` took, `so far` while it runs; a saved turn kept no time.
pub(super) fn turn_took(turn: &TraceTurn) -> String {
    if turn.saved {
        present::NOT_KEPT.to_string()
    } else {
        took(turn.elapsed_ms, turn.outcome == TurnStatus::Running)
    }
}

/// How long something took, `so far` while it runs.
pub(super) fn took(ms: u64, running: bool) -> String {
    let took = present::duration(ms);
    if running {
        format!("{took} so far")
    } else {
        took
    }
}

/// `count` of something, in a fact: `3`.
pub(super) fn count(count: usize) -> String {
    count.to_string()
}

/// A node that is a moment, not a span: a shed or a cut aside its row.
pub(super) const fn is_point(kind: &NodeKind) -> bool {
    matches!(
        kind,
        NodeKind::Context(super::ContextAside::Shed(_) | super::ContextAside::Cut)
    )
}

/// The status of a node, as a fact.
pub(super) fn status(status: NodeStatus) -> Fact {
    Fact::new("Status", status.fact()).toned(status.tone())
}
