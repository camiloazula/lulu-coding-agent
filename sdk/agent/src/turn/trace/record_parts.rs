//! The parts of a turn's record ([`super::record`]'s `TraceLog`), one log a
//! kind: requests, Prompt nodes, calls, waits, parts, asides, nudges, changes
//! and your own commands, and where each was placed.

use std::time::Instant;

use model::{StopReason, ToolLabel, Usage};
use serde::{Deserialize, Serialize};

use super::changes::{Change, ContextAside, NudgeFacts, RewrittenCall};
use super::sent_ledger::SentRefs;
use super::{NodeId, NodeStatus, PromptFacts};
use crate::{RequestEnding, StreamBreak};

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

/// Lulu's own message to the model, after request `request`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct NudgeLog<T = Instant> {
    pub(super) id: NodeId,
    pub(super) facts: NudgeFacts,
    pub(super) request: Option<u32>,
    pub(super) at: T,
}

/// A change to the session.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct ChangeLog<T = Instant> {
    pub(super) id: NodeId,
    pub(super) change: Change,
    pub(super) at: T,
    pub(super) placed: Placed,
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
