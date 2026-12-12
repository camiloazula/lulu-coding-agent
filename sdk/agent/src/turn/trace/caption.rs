//! What a caption and a node's facts are made of: [`Fact`] and its tone,
//! [`Caption`], [`Share`], the grouping of a list fact, and the facts every
//! kind of node can show.

use super::Track;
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
