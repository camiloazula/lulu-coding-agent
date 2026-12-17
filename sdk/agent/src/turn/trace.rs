//! The trace of a conversation (`docs/design/frontends.md`, "The trace of a
//! conversation"): each turn as typed nodes and the edges between them, with
//! when each began and how long it took, laid out in cells a frontend turns
//! into points.
//!
//! It is a second read of the reducer, beside [`Transcript::turns`], and
//! keeps its rules here once, so any frontend could draw it:
//!
//! - time runs top to bottom: a row is a step in time;
//! - your message, each request and the end sit alone on the spine;
//! - the calls of one reply share the row under their request, side by side
//!   ([`Lane::Fan`]); a reply with one call keeps it on the spine, and more
//!   than [`FAN_MAX`] fold into one [`NodeKind::Fold`] that holds them;
//! - the time between a question and its answer is a [`NodeKind::Waiting`]
//!   on the edge into the call it held, and is not the call's time;
//! - a request's thoughts with words and its rejected drafts sit on the
//!   spine under it, each in a row of its own, in the order it streamed
//!   them (a thought carried on into the next request is one node, where
//!   it began); its text, and a thought with no words, ride inside its node
//!   ([`TraceNode::inside`]);
//! - a slow hook and what was cut or compacted sit aside the row they
//!   happened in, with no edge;
//! - what a request was sent sits just before it on the spine, as a
//!   [`NodeKind::Prompt`], when it differs from what the request before was
//!   sent (or is the conversation's first): its system prompt, its tools,
//!   the blocks added to the system prompt;
//! - lulu's own message to the model (a guard's nudge, [`NodeKind::Nudge`])
//!   sits on the spine between the request that prompted it and the next;
//! - a change to the session ([`NodeKind::Setting`]), a request shed to fit
//!   and a compaction ([`NodeKind::Context`]), and your own `!cmd`, sit
//!   aside the row they happened in while the turn runs; what happens
//!   between turns is drawn after the end of the turn it followed (before
//!   the conversation's first turn: above its message), as the blocks a
//!   frontend adds between turns belong to the turn before them;
//! - what the record could not place is counted, in one quiet aside a turn
//!   ([`NodeKind::Unplaced`]), never dropped in silence;
//! - a call is known by its turn, its id and how many calls of its turn had
//!   that id before it ([`CallRef`]): an engine may give `call_0` in every
//!   reply;
//! - a saved turn is your message and the answer, and says it is saved;
//! - from far away a turn is four lanes of time ([`TraceTurn::lanes`]);
//! - a node read closer is a caption and facts ([`TraceTurn::caption`],
//!   [`TraceTurn::facts`]), and a search finds nodes ([`TraceTurn::find`]);
//! - every place a reader can land on is one sequence, the walk
//!   ([`Trace::walk`], [`TraceTurn::walk`]), which says of each stop the node
//!   drawn for it and what the detail view opens;
//! - a turn in one line, where it stands, its title and your message, is
//!   read without its nodes ([`Transcript::turn_summary`]).
//!
//! The record behind it (`record`) is kept as the events arrive, on the
//! reducer's clock, so a test on a held clock reads fixed times.
//!
//! What streams between a request's `RequestStart` and the next one is that
//! request's, a block left open across them (a reply continued past the
//! length limit) being a part of each. The one exception is text the
//! session's leak filter held back (a piece that might have been a reasoning
//! or tool-call tag): it reaches the reducer when the filter lets it go,
//! which can be after its request's `RequestEnd` (it is still that request's,
//! timed past its end) or, when the run asks again with no call between (a
//! nudge after a stall or a malformed call), after the next `RequestStart`,
//! and then it counts as the next request's. The trace has no way to tell
//! without changing the stream, so it does not.

mod book;
mod caption;
mod changes;
mod facts;
mod lanes;
mod layout;
mod nodes;
mod record;
mod record_body;
mod record_events;
mod record_parts;
mod saved;
mod sent_ledger;
mod sent_page;
mod sent_store;
mod summary;
mod walk;

use std::time::{Instant, SystemTime};

use model::{StopReason, ToolLabel, Usage};

pub(super) use book::TraceBook;
pub use caption::{
    group_label, list_groups, Caption, Fact, FactTone, ListGroup, Share, CAPTION_FACTS,
};
pub use changes::{
    CallRef, Change, ContextAside, NudgeFacts, RewrittenCall, SettingName, ShedFacts, ToolChange,
    Unplaced,
};
pub use lanes::{Bar, BarTone, Lanes, Track};
use layout::Clock;
pub use nodes::steps_of;
use nodes::{live, saved};
use record::PartKind;
pub(super) use record::TraceLog;
pub(super) use sent_ledger::SentLedger;
pub use sent_ledger::{PromptFacts, SentOrigin};
pub use sent_page::{DiffSection, PageRead, PageTab, RowFold, RowGroup, SentPiece, SentWith};
pub use sent_store::KEPT_BYTES;

pub(in crate::turn) use record_body::Restored;
pub use record_body::{NotKept, Recorded, ARGS_BYTES, PIECE_BYTES, RECORD_SCHEMA, TURN_MAX_BYTES};
pub use saved::RecordWriter;
pub use summary::{TurnStanding, TurnSummary};
pub use walk::{stop_place, Opens, WalkStop};

use super::{steps, Block, Transcript, TurnView};
use crate::{present, RequestEnding};

/// A reply's calls stand side by side up to this many; more fold into one
/// node.
pub const FAN_MAX: usize = 5;

/// A node, by an id no other node of the conversation shares: it stays the
/// same as the turn grows.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
#[serde(transparent)]
pub struct NodeId(pub u64);

/// The conversation's trace: its turns, oldest first.
#[derive(Debug, Clone, Default)]
pub struct Trace {
    pub turns: Vec<TraceTurn>,
}

/// How a turn ended, or that it has not.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TurnStatus {
    Running,
    Done,
    /// You stopped it (a cancel, a deny).
    Cancelled,
    /// The model stopped before it finished.
    Incomplete,
    /// It failed, or the agent went away.
    Failed,
}

/// One turn of the trace.
#[derive(Debug, Clone)]
pub struct TraceTurn {
    /// Its number, from 1: [`Transcript::turns`]`()[n - 1]` is the same turn.
    pub n: usize,
    /// When it began, by the wall clock ([`Transcript::set_clock_origin`]).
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

/// Where a node stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NodeStatus {
    Running,
    /// The turn waits on you: a question, or the call it holds.
    Waiting,
    Done,
    /// It failed, or ended without a result.
    Failed,
    /// You denied it.
    Denied,
    /// The run itself refused to run it (a guard, [`crate::Held`]): neither a
    /// failure nor your denial.
    Held,
    /// The turn stopped before it ended.
    Stopped,
}

impl NodeStatus {
    /// The status in words, for a reader of a drawing that shows it as a
    /// glyph or a colour.
    #[must_use]
    pub const fn words(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Waiting => present::WAITING_ON_YOU,
            Self::Done => "done",
            Self::Failed => "failed",
            Self::Denied => super::UnfinishedStep::Denied.words(),
            Self::Held => present::STEP_HELD,
            Self::Stopped => super::UnfinishedStep::Stopped.words(),
        }
    }
}

impl From<super::UnfinishedStep> for NodeStatus {
    fn from(why: super::UnfinishedStep) -> Self {
        match why {
            super::UnfinishedStep::Denied => Self::Denied,
            super::UnfinishedStep::Stopped => Self::Stopped,
            super::UnfinishedStep::NoResult => Self::Failed,
        }
    }
}

/// What a request did, as its node says it.
#[derive(Debug, Clone)]
pub struct RequestFacts {
    /// Its number in the turn, from 1 (`AgentEvent::RequestStart`).
    pub n: u32,
    /// How its stream ended (`AgentEvent::RequestEnd`); `None` while it
    /// runs, or when the turn ended first. The node's status says the same.
    pub ending: Option<RequestEnding>,
    pub model: String,
    /// Its own tokens: in, out, and the input read from and written to the
    /// server's cache. Zero until it ends, and zero (or the run's estimate)
    /// when the server reported none: see `usage_reported`.
    pub usage: Usage,
    /// `usage` is a count (`RequestLog::counted`: the server reported it, or
    /// it is not zero), not the zeros of a request that ended with none.
    pub usage_reported: bool,
    /// How much of its input the server read from its cache, in percent;
    /// `None` when its input, or its cache, is not known (the server reported
    /// no closing usage).
    pub cache_read_percent: Option<u8>,
    /// How long the model took to begin answering.
    pub first_token_ms: Option<u64>,
    /// How long it thought, all its thoughts together.
    pub thought_ms: u64,
    /// The first line of the text it wrote.
    pub text: String,
    /// Its text is the turn's answer.
    pub answer: bool,
    /// The stop reason the server reported.
    pub stop: Option<StopReason>,
    /// What its stream held when it broke during a tool call: the server's
    /// error and the calls it delivered.
    pub broke: Option<crate::StreamBreak>,
}

impl RequestFacts {
    /// Its usage is a count: the server reported it, or the run's estimate
    /// stands in for it (a stream the run stopped). Not so for zeros the
    /// server never sent.
    #[must_use]
    pub fn counted(&self) -> bool {
        self.usage_reported
    }

    /// The tokens it wrote are a count. A stream that broke after the
    /// server's first report (Anthropic's `message_start` sends the input
    /// and a zero output) knows its input and not its output, and zero is
    /// not told apart from unsent.
    #[must_use]
    pub fn output_counted(&self) -> bool {
        self.usage.output_tokens > 0
    }
}

/// What a call is, beyond its words.
#[derive(Debug, Clone)]
pub struct ToolFacts {
    /// The call, by what no other call of the conversation shares.
    pub call: CallRef,
    /// What ran it: the tool's identity, or your own `!cmd`
    /// ([`steps::present_step`]). An icon is picked from this, never from
    /// the tool's name.
    pub family: present::StepSource,
    /// The verb and target its tool declares (the node's label).
    pub label: ToolLabel,
    /// The size its result reports (`112 lines`), once it has ended.
    pub size: String,
    /// How long it waited on you before it ran: not part of its time.
    pub waited_ms: u64,
    /// What the model sent, when a hook rewrote it before it ran.
    pub rewrite: Option<RewrittenCall>,
    /// Which guard of lulu's refused to run it, when one did (its status is
    /// then [`NodeStatus::Held`]).
    pub held: Option<crate::Held>,
    /// You ran it, not the model: your own `!cmd`, or the window's own run
    /// (a revert, a commit from its Changes tab).
    pub yours: bool,
}

/// What a node is: its type, colour and icon come from it.
#[derive(Debug, Clone)]
pub enum NodeKind {
    /// Your message.
    You,
    /// What the request after it was sent, where it differs from the request
    /// before (or is the conversation's first): its system prompt, its tool
    /// set, the blocks added to the system prompt.
    Prompt(PromptFacts),
    Request(RequestFacts),
    /// A thought of its request, riding in it: its card's mark and its
    /// Thinking tab, never a card of its own.
    Thinking,
    /// Text its request wrote; `answer` when it is the turn's answer.
    Text {
        answer: bool,
    },
    /// A reply a capability (or the run) sent back for another pass; the
    /// label is why.
    Draft {
        capability: String,
    },
    Tool(ToolFacts),
    /// More than [`FAN_MAX`] calls of one reply, as one node: `calls` hold
    /// them, each inside it.
    Fold {
        calls: Vec<NodeId>,
    },
    /// The turn stood waiting on you to answer the question about `held`;
    /// `asked` is what made the gate ask and how far your allow reached.
    Waiting {
        held: NodeId,
        asked: Asked,
    },
    /// A capability's hook that ran past 300 ms, by its label.
    Hook,
    /// The conversation was compacted, old tool output was shed from a
    /// request to fit, or something was cut.
    Context(ContextAside),
    /// Lulu spoke to the model on its own to make it go on (a guard's
    /// nudge), between the request that prompted it and the next.
    Nudge(NudgeFacts),
    /// A change to the session: the model, a setting, the tools.
    Setting(Change),
    /// What the turn's trace could not place, counted by kind.
    Unplaced(Vec<(Unplaced, u32)>),
    /// How the turn ended.
    End(TurnStatus),
}

/// What a question on a call said beyond the call, and how far its allow
/// reached: what the trace shows of a wait besides its time.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Asked {
    /// Allowed for this session: every call its rule covers ran from then
    /// on without asking.
    pub for_session: bool,
    /// What an allow for this session covers, in words (`cargo test`):
    /// `None` when no rule could cover the call.
    pub rule: Option<String>,
    /// What made the gate judge the call risky, one finding per reason
    /// (`deletes your home directory` · `~`).
    pub findings: Vec<model::RiskFinding>,
}

/// Where a node sits in its row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lane {
    /// The middle column, alone in its row.
    Spine,
    /// Number `at` from the left of `of` calls side by side, centred on the
    /// spine.
    Fan { at: usize, of: usize },
    /// Beside the request it rides in, to the left of the spine: `at` counts
    /// out from it. Its text and its thoughts; not drawn.
    Beside { at: usize },
    /// To the right of the spine, `at` counting out: something that happened
    /// during the row, not a step of it.
    Aside { at: usize },
    /// On the edge into the node it held ([`NodeKind::Waiting`]).
    OnEdge,
}

/// A node's place: its row (its step in time, from 0) and its lane.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NodeCell {
    pub row: usize,
    pub lane: Lane,
}

/// What opens a node in the detail view: the step's key as the pane knows
/// it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum StepRef {
    /// A call, by what no other call shares ([`CallRef`]).
    Call(CallRef),
    /// A thought or a rejected draft: block `at` of
    /// [`TurnView::blocks`] of turn `turn` (from 0).
    Block { turn: usize, at: usize },
}

/// One node of a turn.
#[derive(Debug, Clone)]
pub struct TraceNode {
    pub id: NodeId,
    pub kind: NodeKind,
    /// The title: the first line of a message, a thought or a text, a call's
    /// verb and target (never its tool's name), the model of a request.
    pub label: String,
    /// When it began, from the turn's start.
    pub began_ms: u64,
    /// How long it took, or has taken so far.
    pub elapsed_ms: u64,
    pub status: NodeStatus,
    /// The request it belongs to: the one that streamed it, or whose reply
    /// made the call. `None` for your message, the end, and what came before
    /// any request.
    pub request: Option<u32>,
    pub cell: NodeCell,
    /// The node it rides in by default: a request for its text and a
    /// thought with no words, a fold for its calls (and the waits on them). Such a node has
    /// no edges of its own; it takes its container's place when opened.
    pub inside: Option<NodeId>,
    /// What opens it in the detail view, when anything does.
    pub step: Option<StepRef>,
}

/// How an edge joins two nodes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EdgeKind {
    /// A request to a call its reply made.
    Call,
    /// A call to the next request (or the end): its result was read.
    Result,
    /// Along the spine: your message to the first request, a request that
    /// made no call to the next, the last to the end.
    Next,
}

/// An edge, out of `from` and into `to`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TraceEdge {
    pub from: NodeId,
    pub to: NodeId,
    pub kind: EdgeKind,
}

/// What a node's card says, in the words every frontend that draws the trace
/// uses: its type in a word, its title, what qualifies it and how long it
/// took.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeWords {
    /// The type: `Model`, `Read`, `Run`, `Waiting`; a call's own verb.
    pub word: String,
    /// What it is about, on one line: your message, the text a request
    /// wrote (else the calls its reply made), a call's target, a fold's
    /// count.
    pub title: String,
    /// What qualifies it, when anything does: a request's tokens in and out,
    /// a call's size, what failed or was denied among a fold's calls.
    pub meta: Option<String>,
    /// How long it took, or has taken so far; `None` for your message, a
    /// text and the end, which take no time of their own.
    pub took: Option<String>,
    /// How long a request thought, when a thought with words rides in it:
    /// the card marks it, and its words are read on the request's Thinking
    /// tab.
    pub thought: Option<String>,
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
    #[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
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
            NodeKind::Request(facts) => {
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
            NodeKind::Thinking => ("Thinking".to_string(), node.label.clone(), None, took),
            NodeKind::Text { answer } => (
                if *answer { "Answer" } else { "Text" }.to_string(),
                node.label.clone(),
                None,
                None,
            ),
            NodeKind::Draft { .. } => ("Draft".to_string(), node.label.clone(), None, took),
            NodeKind::Tool(facts) => {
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
            NodeKind::Fold { calls } => {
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
                let counted =
                    |status: NodeStatus| held.iter().filter(|n| n.status == status).count();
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

    /// Whether a thought with words rides in the request `id`.
    #[must_use]
    pub fn thought_in(&self, id: NodeId) -> bool {
        self.nodes
            .iter()
            .any(|node| node.inside == Some(id) && matches!(node.kind, NodeKind::Thinking))
    }
}

impl Transcript {
    /// The conversation's trace now.
    #[must_use]
    pub fn trace(&self) -> Trace {
        self.trace_at(self.clock.now())
    }

    /// The trace as it stands at `now`: what still runs has run until then.
    #[must_use]
    pub fn trace_at(&self, now: Instant) -> Trace {
        let views = self.turns();
        let turns = views
            .iter()
            .enumerate()
            .map(|(turn, view)| self.trace_of(turn, view, now))
            .collect();
        Trace { turns }
    }

    /// Turn `turn` (from 0) of the trace as it stands at `now`, read without
    /// the others: a reader that keeps the turns that ended reads again only
    /// the one that runs. The same turn [`Self::trace_at`] gives.
    #[must_use]
    pub fn trace_turn_at(&self, turn: usize, now: Instant) -> Option<TraceTurn> {
        let view = self.turn_view(turn)?;
        Some(self.trace_of(turn, &view, now))
    }

    /// Turn `turn`, whose blocks are `view`, at `now`.
    fn trace_of(&self, turn: usize, view: &TurnView<'_>, now: Instant) -> TraceTurn {
        let mark = &self.marks[turn];
        let ended = mark.ended.unwrap_or(now);
        let mut built = TraceTurn {
            n: turn + 1,
            began: mark.wall,
            elapsed_ms: ms(mark.began, ended),
            tokens_in: 0,
            tokens_out: 0,
            unreported: 0,
            outcome: outcome(view),
            saved: mark.saved,
            nodes: Vec::new(),
            edges: Vec::new(),
        };
        let log = &mark.log;
        let clock = Clock {
            began: mark.began,
            now: ended,
        };
        if mark.saved {
            built.elapsed_ms = 0;
            saved(&mut built, turn, log, mark.message.as_deref(), view, clock);
        } else {
            let (tokens_in, tokens_out) = log.tokens();
            built.tokens_in = tokens_in;
            built.tokens_out = tokens_out;
            built.unreported = log.unreported();
            live(&mut built, turn, log, mark.message.as_deref(), view, clock);
        }
        built
    }
}

/// The title of turn `n`: `Turn 2 · 18.4s · 41k → 1.1k`, `running` for its
/// time while it runs, no time for a saved turn, no tokens when it has none.
fn turn_title(
    n: usize,
    outcome: TurnStatus,
    saved: bool,
    elapsed_ms: u64,
    (tokens_in, tokens_out): (u32, u32),
) -> String {
    let mut facts = vec![format!("Turn {n}")];
    if outcome == TurnStatus::Running {
        facts.push("running".to_string());
    } else if !saved {
        facts.push(present::duration(elapsed_ms));
    }
    if tokens_in > 0 || tokens_out > 0 {
        facts.push(present::tokens_in_out(
            u64::from(tokens_in),
            u64::from(tokens_out),
        ));
    }
    facts.join(present::FACT_SEPARATOR)
}

/// How `view` ended.
fn outcome(view: &TurnView<'_>) -> TurnStatus {
    match view.problem {
        _ if !view.done => TurnStatus::Running,
        None => TurnStatus::Done,
        Some(Block::Cancelled { .. }) => TurnStatus::Cancelled,
        Some(Block::Incomplete { .. }) => TurnStatus::Incomplete,
        Some(_) => TurnStatus::Failed,
    }
}

/// Whether `part` is a card of its own: a rejected draft, where it began.
/// The text and the thoughts ride in their request's card: a thought is one
/// call's reasoning, not a step after it, and is read on the request's
/// Thinking tab.
const fn is_own_card<T>(part: &record::PartLog<T>) -> bool {
    matches!(part.kind, PartKind::Draft { .. }) && !part.continues
}

/// The first line of `text` with words in it, as a node's title.
fn first_line_of(text: &str) -> String {
    crate::first_line(text).to_string()
}

fn ms(from: Instant, to: Instant) -> u64 {
    u64::try_from(to.saturating_duration_since(from).as_millis()).unwrap_or(u64::MAX)
}
