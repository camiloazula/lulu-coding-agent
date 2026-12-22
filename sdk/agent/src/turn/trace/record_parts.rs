//! The parts of a turn's record ([`super::record`]'s `TraceLog`), one log a
//! kind: requests, Prompt nodes, calls, waits, parts, asides, nudges, changes
//! and your own commands, and where each was placed.

use std::time::Instant;

use model::{StopReason, ToolLabel, Usage};
use serde::{Deserialize, Serialize};

use super::changes::{Change, ContextAside, NudgeFacts, RewrittenCall};
use super::sent_ledger::SentRefs;
use super::{NodeId, NodeStatus, PromptFacts};
use crate::{RequestEnding, StreamBreak, WatchReport};

/// When something the trace draws beside the chain happened, against its
/// turn.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Placed {
    /// Before the conversation's first turn: above its message.
    Before,
    /// While the turn ran: aside the row it happened in.
    During,
    /// After the turn ended, before the next began: after its end.
    After,
}

/// `Some` of what the field holds when it reads as a `T`, `None` when it
/// does not.
fn lenient<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::de::DeserializeOwned,
{
    let value = Option::<serde_json::Value>::deserialize(deserializer)?;
    Ok(value.and_then(|value| serde_json::from_value(value).ok()))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct RequestLog<T = Instant> {
    pub(super) id: NodeId,
    /// The fold its reply's calls make when there are more than
    /// [`super::FAN_MAX`].
    pub(super) fold: NodeId,
    pub(super) n: u32,
    pub(super) model: String,
    pub(super) began: T,
    pub(super) ended: Option<T>,
    /// How it ended, when its own `RequestEnd` said (not the turn's end).
    pub(super) ending: Option<RequestEnding>,
    pub(super) usage: Usage,
    /// The server reported the cache counts in `usage`.
    pub(super) cache_reported: bool,
    /// The server reported the request's tokens: `usage` is a count. Not so
    /// for a request that ended without one, whose `usage` is zero (or the
    /// run's estimate). A record written before this field reads `false`:
    /// see [`Self::counted`].
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(super) usage_reported: bool,
    pub(super) first_token_ms: Option<u64>,
    pub(super) stop: Option<StopReason>,
    /// What its stream held when it broke during a tool call.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) broke: Option<StreamBreak>,
    /// What the repeat watches saw of its stream. A report that does not
    /// read (another build's rules, a damaged line) reads as none: what was
    /// seen is for a reader to take, never the turn's to lose.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "lenient"
    )]
    pub(super) watch: Option<Box<WatchReport>>,
    /// The start of the text it streamed.
    pub(super) head: String,
    /// When a capability or the run last sent its text back.
    pub(super) drafted: Option<T>,
    /// What it was sent, by version.
    pub(super) sent: Option<SentRefs>,
}

impl<T> RequestLog<T> {
    /// Its usage is a count: the server reported it, or it is not zero (the
    /// run's estimate for a stream it stopped, or a record written before
    /// `usage_reported` existed, whose answered requests carry real counts
    /// and whose failed ones carry zeros). The one predicate every reader
    /// asks.
    pub(super) fn counted(&self) -> bool {
        self.usage_reported || self.usage.input_tokens > 0 || self.usage.output_tokens > 0
    }
}

impl<T: Copy> RequestLog<T> {
    /// The same request with every time read through `at`
    /// ([`super::TraceLog::timed`]).
    pub(super) fn timed<U: Copy>(&self, at: &impl Fn(T) -> U) -> RequestLog<U> {
        RequestLog {
            id: self.id,
            fold: self.fold,
            n: self.n,
            model: self.model.clone(),
            began: at(self.began),
            ended: map_time(at, self.ended),
            ending: self.ending,
            usage: self.usage.clone(),
            cache_reported: self.cache_reported,
            usage_reported: self.usage_reported,
            first_token_ms: self.first_token_ms,
            stop: self.stop.clone(),
            broke: self.broke.clone(),
            watch: self.watch.clone(),
            head: self.head.clone(),
            drafted: map_time(at, self.drafted),
            sent: self.sent.clone(),
        }
    }

    /// Its node ids read through `own`, and those it refers to as
    /// [`super::TraceLog::renumber`] reads them.
    pub(super) fn renumber(
        &mut self,
        own: &impl Fn(NodeId) -> NodeId,
        sent: &impl Fn(Option<usize>, NodeId) -> Option<NodeId>,
        turn: &impl Fn(Option<usize>) -> Option<usize>,
    ) {
        self.id = own(self.id);
        self.fold = own(self.fold);
        if let Some(refs) = &mut self.sent {
            refs.renumber(sent, turn);
        }
    }
}

/// A Prompt node: a request was sent another system prompt, tool set or
/// blocks than the request before it (or is the conversation's first).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct PromptLog<T = Instant> {
    pub(super) id: NodeId,
    /// The request it was sent with, by its node.
    pub(super) request: NodeId,
    pub(super) began: T,
    pub(super) facts: PromptFacts,
    /// What the request was sent, and what the request before it was.
    pub(super) refs: SentRefs,
    pub(super) before: Option<SentRefs>,
}

impl<T: Copy> PromptLog<T> {
    /// The same Prompt node with every time read through `at`
    /// ([`super::TraceLog::timed`]).
    pub(super) fn timed<U: Copy>(&self, at: &impl Fn(T) -> U) -> PromptLog<U> {
        PromptLog {
            id: self.id,
            request: self.request,
            began: at(self.began),
            facts: self.facts.clone(),
            refs: self.refs.clone(),
            before: self.before.clone(),
        }
    }

    /// Its node ids read through `own`, and those it refers to as
    /// [`super::TraceLog::renumber`] reads them.
    pub(super) fn renumber(
        &mut self,
        own: &impl Fn(NodeId) -> NodeId,
        sent: &impl Fn(Option<usize>, NodeId) -> Option<NodeId>,
        turn: &impl Fn(Option<usize>) -> Option<usize>,
    ) {
        self.id = own(self.id);
        self.request = own(self.request);
        self.refs.renumber(sent, turn);
        if let Some(before) = &mut self.before {
            before.renumber(sent, turn);
        }
        self.facts.since = self.facts.since.and_then(|(at, n)| match at {
            Some(at) => turn(Some(at)).map(|at| (Some(at), n)),
            None => Some((None, n)),
        });
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct CallLog<T = Instant> {
    pub(super) id: NodeId,
    pub(super) call_id: String,
    /// How many calls of the turn had its id before it.
    pub(super) nth: usize,
    pub(super) request: Option<u32>,
    pub(super) name: String,
    pub(super) label: ToolLabel,
    /// When it started, or was first heard of (its question).
    pub(super) began: T,
    pub(super) ended: Option<T>,
    /// How it ended, once it has.
    pub(super) status: Option<NodeStatus>,
    /// The size its result reports (`112 lines`), once it has ended.
    pub(super) size: String,
    /// What the model sent, when a hook rewrote it before it ran.
    pub(super) rewrite: Option<RewrittenCall>,
    /// The guard of lulu's that refused to run it, when one did. Its
    /// `status` is then `Failed` (what a record without this field reads
    /// as), and the node says [`NodeStatus::Held`].
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "crate::held::lenient"
    )]
    pub(super) held: Option<crate::Held>,
}

impl<T: Copy> CallLog<T> {
    /// The same call with every time read through `at`
    /// ([`super::TraceLog::timed`]).
    pub(super) fn timed<U: Copy>(&self, at: &impl Fn(T) -> U) -> CallLog<U> {
        CallLog {
            id: self.id,
            call_id: self.call_id.clone(),
            nth: self.nth,
            request: self.request,
            name: self.name.clone(),
            label: self.label.clone(),
            began: at(self.began),
            ended: map_time(at, self.ended),
            status: self.status,
            size: self.size.clone(),
            rewrite: self.rewrite.clone(),
            held: self.held,
        }
    }

    /// Its node ids read through `own`, and those it refers to as
    /// [`super::TraceLog::renumber`] reads them.
    pub(super) fn renumber(&mut self, own: &impl Fn(NodeId) -> NodeId) {
        self.id = own(self.id);
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct WaitLog<T = Instant> {
    pub(super) id: NodeId,
    /// The call it held, by its node.
    pub(super) call: NodeId,
    pub(super) began: T,
    pub(super) ended: Option<T>,
    /// What the person answered: `Some(true)` an allow, `Some(false)` a
    /// deny, `None` while it is open or when it closed unanswered (the call
    /// or the turn ended first).
    pub(super) allowed: Option<bool>,
    /// Allowed for this session, not once: every call its rule covers
    /// runs from then on without asking.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(super) for_session: bool,
    /// What an allow for this session covers, in words (`cargo test`): the
    /// question's `session_rule`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) rule: Option<String>,
    /// What made the gate judge the call risky, one finding per reason.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) findings: Vec<model::RiskFinding>,
}

impl<T: Copy> WaitLog<T> {
    /// The same wait with every time read through `at`
    /// ([`super::TraceLog::timed`]).
    pub(super) fn timed<U: Copy>(&self, at: &impl Fn(T) -> U) -> WaitLog<U> {
        WaitLog {
            id: self.id,
            call: self.call,
            began: at(self.began),
            ended: map_time(at, self.ended),
            allowed: self.allowed,
            for_session: self.for_session,
            rule: self.rule.clone(),
            findings: self.findings.clone(),
        }
    }

    /// Its node ids read through `own`, and those it refers to as
    /// [`super::TraceLog::renumber`] reads them.
    pub(super) fn renumber(&mut self, own: &impl Fn(NodeId) -> NodeId) {
        self.id = own(self.id);
        self.call = own(self.call);
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum PartKind {
    Thinking,
    Text,
    Draft { capability: String, reason: String },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct PartLog<T = Instant> {
    pub(super) id: NodeId,
    pub(super) kind: PartKind,
    pub(super) request: Option<u32>,
    pub(super) began: T,
    pub(super) ended: Option<T>,
    pub(super) head: String,
    /// It has words in it, not only whitespace: a thought that is a step of
    /// the detail view ([`crate::turn::detail::is_step`]).
    pub(super) shown: bool,
    /// It carries on the block of the part before it, which a reply
    /// continued in the next request (past the length limit) left open.
    pub(super) continues: bool,
}

impl<T: Copy> PartLog<T> {
    /// The same part with every time read through `at`
    /// ([`super::TraceLog::timed`]).
    pub(super) fn timed<U: Copy>(&self, at: &impl Fn(T) -> U) -> PartLog<U> {
        PartLog {
            id: self.id,
            kind: self.kind.clone(),
            request: self.request,
            began: at(self.began),
            ended: map_time(at, self.ended),
            head: self.head.clone(),
            shown: self.shown,
            continues: self.continues,
        }
    }

    /// Its node ids read through `own`, and those it refers to as
    /// [`super::TraceLog::renumber`] reads them.
    pub(super) fn renumber(&mut self, own: &impl Fn(NodeId) -> NodeId) {
        self.id = own(self.id);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum AsideKind {
    Hook,
    Context,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct AsideLog<T = Instant> {
    pub(super) id: NodeId,
    pub(super) kind: AsideKind,
    pub(super) label: String,
    pub(super) request: Option<u32>,
    pub(super) began: T,
    pub(super) ended: Option<T>,
    /// A compaction still running: its `Compacted` gives its words.
    pub(super) compacting: bool,
    /// What a Context aside is.
    pub(super) context: ContextAside,
    /// The node whose row it sits on, rather than the row its time is in:
    /// a shed's request.
    pub(super) on: Option<NodeId>,
    pub(super) placed: Placed,
}

impl<T: Copy> AsideLog<T> {
    /// The same aside with every time read through `at`
    /// ([`super::TraceLog::timed`]).
    pub(super) fn timed<U: Copy>(&self, at: &impl Fn(T) -> U) -> AsideLog<U> {
        AsideLog {
            id: self.id,
            kind: self.kind,
            label: self.label.clone(),
            request: self.request,
            began: at(self.began),
            ended: map_time(at, self.ended),
            compacting: self.compacting,
            context: self.context.clone(),
            on: self.on,
            placed: self.placed,
        }
    }

    /// Its node ids read through `own`, and those it refers to as
    /// [`super::TraceLog::renumber`] reads them.
    pub(super) fn renumber(&mut self, own: &impl Fn(NodeId) -> NodeId) {
        self.id = own(self.id);
        self.on = self.on.map(own);
    }
}

/// Lulu's own message to the model, after request `request`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct NudgeLog<T = Instant> {
    pub(super) id: NodeId,
    pub(super) facts: NudgeFacts,
    pub(super) request: Option<u32>,
    pub(super) at: T,
}

impl<T: Copy> NudgeLog<T> {
    /// The same nudge with every time read through `at`
    /// ([`super::TraceLog::timed`]).
    pub(super) fn timed<U: Copy>(&self, at: &impl Fn(T) -> U) -> NudgeLog<U> {
        NudgeLog {
            id: self.id,
            facts: self.facts.clone(),
            request: self.request,
            at: at(self.at),
        }
    }

    /// Its node ids read through `own`, and those it refers to as
    /// [`super::TraceLog::renumber`] reads them.
    pub(super) fn renumber(&mut self, own: &impl Fn(NodeId) -> NodeId) {
        self.id = own(self.id);
    }
}

/// A change to the session.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct ChangeLog<T = Instant> {
    pub(super) id: NodeId,
    pub(super) change: Change,
    pub(super) at: T,
    pub(super) placed: Placed,
}

impl<T: Copy> ChangeLog<T> {
    /// The same change with every time read through `at`
    /// ([`super::TraceLog::timed`]).
    pub(super) fn timed<U: Copy>(&self, at: &impl Fn(T) -> U) -> ChangeLog<U> {
        ChangeLog {
            id: self.id,
            change: self.change.clone(),
            at: at(self.at),
            placed: self.placed,
        }
    }

    /// Its node ids read through `own`, and those it refers to as
    /// [`super::TraceLog::renumber`] reads them.
    pub(super) fn renumber(&mut self, own: &impl Fn(NodeId) -> NodeId) {
        self.id = own(self.id);
    }
}

/// Your own `!cmd`, as it ended.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct LocalLog<T = Instant> {
    pub(super) id: NodeId,
    /// The id of its step (its own: no other run shares it).
    pub(super) call_id: String,
    pub(super) name: String,
    pub(super) label: ToolLabel,
    pub(super) status: NodeStatus,
    pub(super) size: String,
    pub(super) elapsed_ms: u64,
    /// When it ended.
    pub(super) at: T,
    pub(super) placed: Placed,
}

impl<T: Copy> LocalLog<T> {
    /// The same run of your own with every time read through `at`
    /// ([`super::TraceLog::timed`]).
    pub(super) fn timed<U: Copy>(&self, at: &impl Fn(T) -> U) -> LocalLog<U> {
        LocalLog {
            id: self.id,
            call_id: self.call_id.clone(),
            name: self.name.clone(),
            label: self.label.clone(),
            status: self.status,
            size: self.size.clone(),
            elapsed_ms: self.elapsed_ms,
            at: at(self.at),
            placed: self.placed,
        }
    }

    /// Its node ids read through `own`, and those it refers to as
    /// [`super::TraceLog::renumber`] reads them.
    pub(super) fn renumber(&mut self, own: &impl Fn(NodeId) -> NodeId) {
        self.id = own(self.id);
    }
}

/// `time` read through `at`, when there is one.
fn map_time<T, U>(at: &impl Fn(T) -> U, time: Option<T>) -> Option<U> {
    time.map(at)
}
