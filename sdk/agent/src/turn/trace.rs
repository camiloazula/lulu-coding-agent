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

mod changes;
mod facts;
mod lanes;
mod record;
mod saved;
mod sent;
mod summary;
mod walk;

use std::time::{Instant, SystemTime};

use model::{StopReason, ToolLabel, Usage};

pub use changes::{
    CallRef, Change, ContextAside, NudgeFacts, Rewrite, Setting, ShedFacts, ToolChange, Unplaced,
};
pub use facts::{
    group_label, list_groups, Caption, Fact, FactTone, ListGroup, Share, CAPTION_FACTS,
};
pub use lanes::{Bar, Lanes, Tone, Track};
pub(super) use record::TraceLog;
use record::{AsideKind, CallLog, PartKind, Placed};
pub(super) use sent::SentLedger;
pub use sent::{
    DiffSection, PageRead, PageTab, PromptFacts, RowFold, RowGroup, SentOrigin, SentPiece,
    SentWith, KEPT_BYTES,
};

pub(in crate::turn) use saved::Restored;
pub use saved::{
    NotKept, RecordWriter, Recorded, ARGS_BYTES, PIECE_BYTES, RECORD_SCHEMA, TURN_MAX_BYTES,
};
pub use summary::{Standing, TurnSummary};
pub use walk::{stop_place, Opens, Stop};

use super::{detail, steps, Block, Transcript, TurnView};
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
pub enum Outcome {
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
    pub outcome: Outcome,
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
            Self::Denied => super::Unfinished::Denied.words(),
            Self::Held => present::STEP_HELD,
            Self::Stopped => super::Unfinished::Stopped.words(),
        }
    }
}

impl From<super::Unfinished> for NodeStatus {
    fn from(why: super::Unfinished) -> Self {
        match why {
            super::Unfinished::Denied => Self::Denied,
            super::Unfinished::Stopped => Self::Stopped,
            super::Unfinished::NoResult => Self::Failed,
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
    pub family: present::Step,
    /// The verb and target its tool declares (the node's label).
    pub label: ToolLabel,
    /// The size its result reports (`112 lines`), once it has ended.
    pub size: String,
    /// How long it waited on you before it ran: not part of its time.
    pub waited_ms: u64,
    /// What the model sent, when a hook rewrote it before it ran.
    pub rewrite: Option<Rewrite>,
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
    End(Outcome),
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
pub struct Cell {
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
    pub cell: Cell,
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
                    Outcome::Running => "Running",
                    Outcome::Done => "Done",
                    Outcome::Cancelled => "Stopped",
                    Outcome::Incomplete => "Stopped early",
                    Outcome::Failed => "Failed",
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
        self.trace_at(self.now())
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
    outcome: Outcome,
    saved: bool,
    elapsed_ms: u64,
    (tokens_in, tokens_out): (u32, u32),
) -> String {
    let mut facts = vec![format!("Turn {n}")];
    if outcome == Outcome::Running {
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
fn outcome(view: &TurnView<'_>) -> Outcome {
    match view.problem {
        _ if !view.done => Outcome::Running,
        None => Outcome::Done,
        Some(Block::Cancelled { .. }) => Outcome::Cancelled,
        Some(Block::Incomplete { .. }) => Outcome::Incomplete,
        Some(_) => Outcome::Failed,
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

/// A turn's clock: when it began, and the instant what still runs is read
/// at (its end once it has ended).
#[derive(Clone, Copy)]
struct Clock {
    began: Instant,
    now: Instant,
}

impl Clock {
    fn at(self, at: Instant) -> u64 {
        ms(self.began, at)
    }

    fn took(self, from: Instant, to: Option<Instant>) -> u64 {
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
struct Layout {
    nodes: Vec<TraceNode>,
    edges: Vec<TraceEdge>,
    /// When each row was first under way, from the turn's start: never
    /// before the row above it.
    rows: Vec<u64>,
    prev: Prev,
}

impl Layout {
    fn new() -> Self {
        Self {
            nodes: Vec::new(),
            edges: Vec::new(),
            rows: Vec::new(),
            prev: Prev::None,
        }
    }

    fn edge(&mut self, from: NodeId, to: NodeId, kind: EdgeKind) {
        self.edges.push(TraceEdge { from, to, kind });
    }

    /// `node` alone on the spine, in a row of its own, joined to the row
    /// before.
    fn spine(&mut self, mut node: TraceNode) {
        node.cell = Cell {
            row: self.rows.len(),
            lane: Lane::Spine,
        };
        let id = node.id;
        match std::mem::replace(&mut self.prev, Prev::Spine(id)) {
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
    fn fan(&mut self, mut calls: Vec<TraceNode>, fold: NodeId, opened_ms: u64) {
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
                cell: Cell {
                    row,
                    lane: Lane::Spine,
                },
                inside: None,
                step: None,
            };
            for (at, call) in calls.iter_mut().enumerate() {
                call.inside = Some(fold);
                call.cell = Cell {
                    row,
                    lane: Lane::Fan { at, of },
                };
            }
            self.nodes.push(node);
            vec![fold]
        } else {
            for (at, call) in calls.iter_mut().enumerate() {
                call.cell = Cell {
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
        if let Prev::Spine(from) = self.prev {
            for to in &shown {
                self.edge(from, *to, EdgeKind::Call);
            }
        }
        self.prev = Prev::Fan(shown);
        self.open_row(opened_ms);
        self.nodes.extend(calls);
    }

    /// The row that was under way at `began_ms`: the last to open by then
    /// (the rows open in order).
    fn row_at(&self, began_ms: u64) -> usize {
        self.rows
            .iter()
            .rposition(|row| *row <= began_ms)
            .unwrap_or(0)
    }

    fn node(&self, id: NodeId) -> Option<&TraceNode> {
        self.nodes.iter().find(|node| node.id == id)
    }

    /// `node` on the spine in a row of its own, joined to nothing: what
    /// happened before the turn's first message, or after its end.
    fn loose(&mut self, mut node: TraceNode) {
        node.cell = Cell {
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
            present::Step::Call(Some(identity)) => {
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

fn plain(id: NodeId, kind: NodeKind, label: String) -> TraceNode {
    TraceNode {
        id,
        kind,
        label,
        began_ms: 0,
        elapsed_ms: 0,
        status: NodeStatus::Done,
        request: None,
        cell: Cell {
            row: 0,
            lane: Lane::Spine,
        },
        inside: None,
        step: None,
    }
}

/// Every step of turn `turn`, whose blocks are `blocks` ([`TurnView::blocks`]),
/// in order, each by the name the trace knows it by, with the block it is
/// at: a call by its [`CallRef`] (the `k`th call of the turn with its id is
/// `nth` `k`), a thought or a rejected draft by its block. A folded run of
/// reads is each of its reads, at the fold's block. The one naming every
/// frontend's detail view, walk and rows share.
#[must_use]
pub fn steps_of<'a>(
    turn: usize,
    blocks: impl IntoIterator<Item = &'a Block>,
) -> Vec<(usize, StepRef, &'a Block)> {
    let mut seen: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
    let mut out = Vec::new();
    for (at, block) in blocks.into_iter().enumerate() {
        for step in detail::steps(std::iter::once(block)) {
            let named = match step.call_id() {
                Some(id) => {
                    let count = seen.entry(id).or_default();
                    let nth = *count;
                    *count += 1;
                    StepRef::Call(CallRef {
                        turn,
                        id: id.to_string(),
                        nth,
                    })
                }
                None => StepRef::Block { turn, at },
            };
            out.push((at, named, step));
        }
    }
    out
}

/// The node of your own `!cmd` run `local`, of turn `turn`: its step is its
/// block once the block is in the turn (`view`).
fn local_node(
    turn: usize,
    local: &record::LocalLog,
    view: &TurnView<'_>,
    clock: Clock,
) -> TraceNode {
    let call = CallRef::new(turn, local.call_id.clone());
    let printed = detail::steps(view.blocks.iter().copied())
        .iter()
        .any(|step| step.call_id() == Some(local.call_id.as_str()));
    let ended_ms = clock.at(local.at);
    TraceNode {
        id: local.id,
        kind: NodeKind::Tool(ToolFacts {
            call: call.clone(),
            family: steps::present_step(&local.name),
            label: local.label.clone(),
            size: local.size.clone(),
            waited_ms: 0,
            rewrite: None,
            held: None,
            yours: true,
        }),
        label: local.label.text(),
        began_ms: ended_ms.saturating_sub(local.elapsed_ms),
        elapsed_ms: local.elapsed_ms,
        status: local.status,
        request: None,
        cell: Cell {
            row: 0,
            lane: Lane::Spine,
        },
        inside: None,
        step: printed.then_some(StepRef::Call(call)),
    }
}

/// What the trace draws beside the chain, placed `placed`, as nodes in the
/// order they happened: changes to the session, compactions and cuts, your
/// own runs. Hooks and the rest of the asides of the turn are not these.
fn beside(
    turn: usize,
    log: &TraceLog,
    view: &TurnView<'_>,
    clock: Clock,
    placed: Placed,
) -> Vec<(Instant, Option<NodeId>, TraceNode)> {
    let mut out = Vec::new();
    for change in log.changes.iter().filter(|change| change.placed == placed) {
        let began_ms = clock.at(change.at);
        out.push((
            change.at,
            None,
            TraceNode {
                began_ms,
                ..plain(
                    change.id,
                    NodeKind::Setting(change.change.clone()),
                    change.change.title(),
                )
            },
        ));
    }
    for aside in log.asides.iter().filter(|aside| aside.placed == placed) {
        out.push((
            aside.began,
            aside.on,
            TraceNode {
                id: aside.id,
                kind: match aside.kind {
                    AsideKind::Hook => NodeKind::Hook,
                    AsideKind::Context => NodeKind::Context(aside.context.clone()),
                },
                label: aside.label.clone(),
                began_ms: clock.at(aside.began),
                elapsed_ms: clock.took(aside.began, aside.ended),
                status: if aside.ended.is_some() {
                    NodeStatus::Done
                } else {
                    NodeStatus::Running
                },
                request: aside.request,
                cell: Cell {
                    row: 0,
                    lane: Lane::Spine,
                },
                inside: None,
                step: None,
            },
        ));
    }
    for local in log.local.iter().filter(|local| local.placed == placed) {
        out.push((local.at, None, local_node(turn, local, view, clock)));
    }
    out.sort_by_key(|(at, ..)| *at);
    out
}

/// What happened before the conversation's first turn, above its message.
fn before(layout: &mut Layout, turn: usize, log: &TraceLog, view: &TurnView<'_>, clock: Clock) {
    for (.., node) in beside(turn, log, view, clock, Placed::Before) {
        layout.loose(TraceNode {
            began_ms: 0,
            ..node
        });
    }
}

/// What happened after the turn ended, before the next began, after its
/// end; then, aside its last row, what could not be placed (`unplaced`).
fn after(
    layout: &mut Layout,
    turn: usize,
    log: &TraceLog,
    view: &TurnView<'_>,
    clock: Clock,
    unplaced: &std::collections::BTreeMap<Unplaced, u32>,
) {
    for (.., node) in beside(turn, log, view, clock, Placed::After) {
        layout.loose(node);
    }
    let events: u32 = unplaced.values().sum();
    if events > 0 {
        let row = layout.rows.len().saturating_sub(1);
        let at = layout
            .nodes
            .iter()
            .filter(|node| node.cell.row == row && matches!(node.cell.lane, Lane::Aside { .. }))
            .count();
        layout.nodes.push(TraceNode {
            cell: Cell {
                row,
                lane: Lane::Aside { at },
            },
            began_ms: layout.rows.last().copied().unwrap_or(0),
            ..plain(
                log.gap,
                NodeKind::Unplaced(unplaced.iter().map(|(what, n)| (*what, *n)).collect()),
                present::unplaced(events),
            )
        });
    }
}

/// A saved turn: your message and the answer, nothing between; what
/// happened before or after it, as for any turn.
fn saved(
    built: &mut TraceTurn,
    turn: usize,
    log: &TraceLog,
    message: Option<&str>,
    view: &TurnView<'_>,
    clock: Clock,
) {
    let mut layout = Layout::new();
    before(&mut layout, turn, log, view, clock);
    if let Some(message) = message {
        layout.spine(plain(log.you, NodeKind::You, first_line_of(message)));
    }
    let answer = view.answer();
    if !answer.trim().is_empty() {
        layout.spine(plain(
            log.end,
            NodeKind::Text { answer: true },
            first_line_of(&answer),
        ));
    }
    after(&mut layout, turn, log, view, clock, &log.unplaced);
    built.nodes = layout.nodes;
    built.edges = layout.edges;
}

/// The node of `call`, of turn `turn`, with the waits on it taken out of its
/// time.
fn call_node(turn: usize, log: &TraceLog, call: &CallLog, clock: Clock) -> TraceNode {
    let waits = || log.waits.iter().filter(|wait| wait.call == call.id);
    let waiting = waits().any(|wait| wait.ended.is_none());
    let waited_ms = waits().map(|wait| clock.took(wait.began, wait.ended)).sum();
    // It runs once it has started and nobody is asked any more.
    let runs_from = waits()
        .filter_map(|wait| wait.ended)
        .fold(call.began, Instant::max);
    let (began_ms, elapsed_ms) = if waiting {
        (clock.at(call.began), 0)
    } else {
        (clock.at(runs_from), clock.took(runs_from, call.ended))
    };
    let status = if waiting {
        NodeStatus::Waiting
    } else if call.held.is_some() {
        NodeStatus::Held
    } else {
        call.status.unwrap_or(NodeStatus::Running)
    };
    let named = CallRef {
        turn,
        id: call.call_id.clone(),
        nth: call.nth,
    };
    TraceNode {
        id: call.id,
        kind: NodeKind::Tool(ToolFacts {
            call: named.clone(),
            family: steps::present_step(&call.name),
            label: call.label.clone(),
            size: call.size.clone(),
            waited_ms,
            rewrite: call.rewrite.clone(),
            held: call.held,
            yours: false,
        }),
        label: call.label.text(),
        began_ms,
        elapsed_ms,
        status,
        request: call.request,
        cell: Cell {
            row: 0,
            lane: Lane::Spine,
        },
        inside: None,
        step: Some(StepRef::Call(named)),
    }
}

/// Which thoughts and drafts open which block of the turn: the `k`th of a
/// kind recorded is the `k`th of that kind the turn holds, when both count
/// the same (blocks dropped past a cap, or taken back, and none is said). A
/// part that carries on the one before it (a thought continued in the next
/// request) opens the same block.
fn step_refs(turn: usize, log: &TraceLog, view: &TurnView<'_>) -> Vec<(NodeId, StepRef)> {
    // The parts of a kind, grouped by the block each group is.
    let groups = |thinking: bool| -> Vec<Vec<&record::PartLog>> {
        let mut groups: Vec<Vec<&record::PartLog>> = Vec::new();
        for part in &log.parts {
            let of_kind = match part.kind {
                PartKind::Thinking => thinking,
                PartKind::Draft { .. } => !thinking,
                PartKind::Text => false,
            };
            if !of_kind {
                continue;
            }
            match groups.last_mut() {
                Some(group) if part.continues => group.push(part),
                _ => groups.push(vec![part]),
            }
        }
        groups.retain(|group| group.iter().any(|part| part.shown));
        groups
    };
    let blocks = |thinking: bool| -> Vec<usize> {
        view.blocks
            .iter()
            .enumerate()
            .filter(|(_, block)| match block {
                Block::Thinking { .. } => thinking && detail::is_step(block),
                Block::RejectedDraft { .. } => !thinking,
                _ => false,
            })
            .map(|(at, _)| at)
            .collect()
    };
    let mut refs = Vec::new();
    for thinking in [true, false] {
        let (groups, blocks) = (groups(thinking), blocks(thinking));
        if groups.len() == blocks.len() {
            for (group, at) in groups.into_iter().zip(blocks) {
                refs.extend(
                    group
                        .into_iter()
                        .map(|part| (part.id, StepRef::Block { turn, at })),
                );
            }
        }
    }
    refs
}

/// A turn this launch ran, from its record.
#[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
fn live(
    built: &mut TraceTurn,
    turn: usize,
    log: &TraceLog,
    message: Option<&str>,
    view: &TurnView<'_>,
    clock: Clock,
) {
    let mut layout = Layout::new();
    let mut unplaced = log.unplaced.clone();
    let refs = step_refs(turn, log, view);
    before(&mut layout, turn, log, view, clock);
    if let Some(message) = message {
        layout.spine(plain(log.you, NodeKind::You, first_line_of(message)));
    }
    let calls_of = |request: Option<u32>| -> Vec<TraceNode> {
        log.calls
            .iter()
            .filter(|call| call.request == request)
            .map(|call| call_node(turn, log, call, clock))
            .collect()
    };
    // When a reply's row of calls was first under way: its first call
    // started or was asked about.
    let opened = |request: Option<u32>| -> u64 {
        let calls = || log.calls.iter().filter(move |call| call.request == request);
        let asked = log
            .waits
            .iter()
            .filter(|wait| calls().any(|call| call.id == wait.call))
            .map(|wait| wait.began);
        calls()
            .map(|call| call.began)
            .chain(asked)
            .min()
            .map_or(0, |at| clock.at(at))
    };
    // Lulu's own messages to the model after `request`, on the spine
    // between it (or its calls) and the next.
    let nudges = |layout: &mut Layout, request: Option<u32>| {
        for nudge in log.nudges.iter().filter(|nudge| nudge.request == request) {
            layout.spine(TraceNode {
                began_ms: clock.at(nudge.at),
                request,
                ..plain(
                    nudge.id,
                    NodeKind::Nudge(nudge.facts.clone()),
                    nudge.facts.kind.title().to_string(),
                )
            });
        }
    };
    // Calls made before any request (a run resumed on them).
    layout.fan(calls_of(None), log.loose_fold, opened(None));
    nudges(&mut layout, None);
    let last = log.requests.last().map(|request| request.id);
    for request in &log.requests {
        let calls = calls_of(Some(request.n));
        let parts: Vec<_> = log
            .parts
            .iter()
            .filter(|part| part.request == Some(request.n))
            .filter(|part| part.shown || matches!(part.kind, PartKind::Draft { .. }))
            .collect();
        let thought_ms = parts
            .iter()
            .filter(|part| part.kind == PartKind::Thinking)
            .map(|part| clock.took(part.began, part.ended))
            .sum();
        let text = first_line_of(&request.head);
        let answer = built.outcome == Outcome::Done
            && Some(request.id) == last
            && calls.is_empty()
            && request.drafted.is_none()
            && !text.is_empty();
        let status = match (request.ending, request.ended, built.outcome) {
            (Some(RequestEnding::Answered), _, _) => NodeStatus::Done,
            (Some(RequestEnding::Failed), _, _) => NodeStatus::Failed,
            (Some(RequestEnding::Stopped), _, _) => NodeStatus::Stopped,
            (None, None, _) => NodeStatus::Running,
            (None, Some(_), Outcome::Cancelled) => NodeStatus::Stopped,
            (None, Some(_), _) => NodeStatus::Failed,
        };
        // What it was sent, where that changed, just before it: found by the
        // request's node, not its number, which a run resumed in the same
        // turn gives again from 1.
        if let Some(prompt) = log
            .prompts
            .iter()
            .find(|prompt| prompt.request == request.id)
        {
            layout.spine(TraceNode {
                id: prompt.id,
                kind: NodeKind::Prompt(prompt.facts.clone()),
                label: prompt.facts.title(),
                began_ms: clock.at(prompt.began),
                elapsed_ms: 0,
                status: NodeStatus::Done,
                request: Some(request.n),
                cell: Cell {
                    row: 0,
                    lane: Lane::Spine,
                },
                inside: None,
                step: None,
            });
        }
        let usage = &request.usage;
        // Unknown, not none, where the server did not report it.
        let cache_read_percent = (request.cache_reported && usage.input_tokens > 0).then(|| {
            let share = u64::from(usage.cache_read_tokens) * 100 / u64::from(usage.input_tokens);
            u8::try_from(share.min(100)).unwrap_or(100)
        });
        layout.spine(TraceNode {
            id: request.id,
            kind: NodeKind::Request(RequestFacts {
                n: request.n,
                ending: request.ending,
                model: request.model.clone(),
                usage: usage.clone(),
                usage_reported: request.counted(),
                cache_read_percent,
                first_token_ms: request.first_token_ms,
                thought_ms,
                text,
                answer,
                stop: request.stop.clone(),
                broke: request.broke.clone(),
            }),
            label: request.model.clone(),
            began_ms: clock.at(request.began),
            elapsed_ms: clock.took(request.began, request.ended),
            status,
            request: Some(request.n),
            // The spine places it.
            cell: Cell {
                row: 0,
                lane: Lane::Spine,
            },
            inside: None,
            step: None,
        });
        let row = layout.rows.len() - 1;
        let mut beside = 0;
        for part in parts {
            let (kind, label) = match &part.kind {
                PartKind::Thinking => (NodeKind::Thinking, first_line_of(&part.head)),
                PartKind::Text => (NodeKind::Text { answer }, first_line_of(&part.head)),
                PartKind::Draft { capability, reason } => (
                    NodeKind::Draft {
                        capability: capability.clone(),
                    },
                    first_line_of(reason),
                ),
            };
            let node = TraceNode {
                id: part.id,
                kind,
                label,
                began_ms: clock.at(part.began),
                elapsed_ms: clock.took(part.began, part.ended),
                status: if part.ended.is_some() {
                    NodeStatus::Done
                } else {
                    NodeStatus::Running
                },
                request: part.request,
                cell: Cell {
                    row,
                    lane: Lane::Beside { at: beside },
                },
                inside: Some(request.id),
                step: refs
                    .iter()
                    .find(|(id, _)| *id == part.id)
                    .map(|(_, step)| step.clone()),
            };
            // A rejected draft is a card of its own, on the spine under its
            // request in the order it streamed them ([`is_own_card`]); the
            // text is the request's title, a thought its mark.
            if is_own_card(part) {
                layout.spine(TraceNode {
                    inside: None,
                    ..node
                });
            } else {
                beside += 1;
                layout.nodes.push(node);
            }
        }
        layout.fan(calls, request.fold, opened(Some(request.n)));
        nudges(&mut layout, Some(request.n));
    }
    // What streamed before any request has no request to ride in. A turn
    // with no request at all came from a source that says no request's
    // boundaries (every run of lulu's says them): it is drawn as it is.
    let parts_before = log
        .parts
        .iter()
        .filter(|part| part.request.is_none() && !log.requests.is_empty());
    for part in parts_before {
        if part.shown || matches!(part.kind, PartKind::Draft { .. }) {
            *unplaced.entry(Unplaced::Part).or_default() += 1;
        }
    }
    // Each wait sits on the edge into the call it held.
    let mut waits = Vec::new();
    for wait in &log.waits {
        let Some(held) = layout.node(wait.call) else {
            *unplaced.entry(Unplaced::Wait).or_default() += 1;
            continue;
        };
        let status = match (wait.ended, wait.allowed) {
            (None, _) => NodeStatus::Waiting,
            (Some(_), Some(true)) => NodeStatus::Done,
            (Some(_), Some(false)) => NodeStatus::Denied,
            (Some(_), None) => NodeStatus::Stopped,
        };
        waits.push(TraceNode {
            id: wait.id,
            kind: NodeKind::Waiting {
                held: held.id,
                asked: Asked {
                    for_session: wait.for_session,
                    rule: wait.rule.clone(),
                    findings: wait.findings.clone(),
                },
            },
            label: held.label.clone(),
            began_ms: clock.at(wait.began),
            elapsed_ms: clock.took(wait.began, wait.ended),
            status,
            request: held.request,
            cell: Cell {
                row: held.cell.row,
                lane: Lane::OnEdge,
            },
            inside: held.inside,
            step: held.step.clone(),
        });
    }
    layout.nodes.extend(waits);
    // What happened during a row, aside it: a hook, a compaction or a cut, a
    // shed on its request's row, a change to the session, your own run.
    let mut per_row: Vec<usize> = vec![0; layout.rows.len().max(1)];
    let mut asides = Vec::new();
    for (_, on, node) in beside(turn, log, view, clock, Placed::During) {
        let row = on
            .and_then(|on| layout.node(on))
            .map_or_else(|| layout.row_at(node.began_ms), |on| on.cell.row);
        let at = per_row[row];
        per_row[row] += 1;
        asides.push(TraceNode {
            cell: Cell {
                row,
                lane: Lane::Aside { at },
            },
            ..node
        });
    }
    layout.nodes.extend(asides);
    if built.outcome != Outcome::Running {
        let label = view.problem.map_or_else(
            || {
                present::footer(
                    built.elapsed_ms,
                    u64::from(built.tokens_in),
                    u64::from(built.tokens_out),
                )
            },
            super::turns::problem_title,
        );
        layout.spine(TraceNode {
            began_ms: built.elapsed_ms,
            status: match built.outcome {
                Outcome::Done => NodeStatus::Done,
                Outcome::Cancelled => NodeStatus::Stopped,
                _ => NodeStatus::Failed,
            },
            ..plain(log.end, NodeKind::End(built.outcome), label)
        });
    }
    after(&mut layout, turn, log, view, clock, &unplaced);
    built.nodes = layout.nodes;
    built.edges = layout.edges;
}
