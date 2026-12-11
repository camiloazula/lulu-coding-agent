//! What the reducer records of a turn for its trace, as the events arrive:
//! when each request, call, wait, thought, text and hook began and ended, on
//! the reducer's clock ([`Transcript::apply_at`]). The blocks keep what a
//! turn says; this keeps when, and which request each part belongs to.
//! [`Transcript::trace`] reads the two together.
//!
//! What happens between turns (a model switch, a setting, a rebuild's tools,
//! a `/compact`, your own `!cmd`) is kept with the turn it followed, after
//! its end ([`Placed::After`]); before the conversation's first turn, it is
//! kept until that turn begins, and sits before its message
//! ([`Placed::Before`]). Nothing that has no place is dropped in silence: it
//! is counted by kind ([`Unplaced`]).

use std::collections::BTreeMap;
use std::time::Instant;

use model::{StopReason, ToolLabel, Usage};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::changes::{
    Change, ContextAside, NudgeFacts, Rewrite, Setting, ShedFacts, ToolChange, Unplaced,
};
use super::sent::{SentRefs, Taken};
use super::{NodeId, NodeStatus, PromptFacts};
use crate::turn::{Block, Transcript};
use crate::{present, AgentEvent, ApprovalAnswer, RequestEnding, StreamBreak};

/// How much of a part's text is kept for its first line: past this, or once
/// a line with words in it is whole, the rest is not.
const HEAD_BYTES: usize = 512;

/// One turn's record.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(in crate::turn) struct TraceLog<T = Instant> {
    pub(super) you: NodeId,
    pub(super) end: NodeId,
    /// The fold of calls made before any request (none is a request's).
    pub(super) loose_fold: NodeId,
    /// The aside that counts what could not be placed.
    pub(super) gap: NodeId,
    pub(super) requests: Vec<RequestLog<T>>,
    pub(super) calls: Vec<CallLog<T>>,
    pub(super) waits: Vec<WaitLog<T>>,
    pub(super) parts: Vec<PartLog<T>>,
    pub(super) asides: Vec<AsideLog<T>>,
    /// The Prompt nodes: what a request was sent, where it changed.
    pub(super) prompts: Vec<PromptLog<T>>,
    /// Lulu's own messages to the model.
    pub(super) nudges: Vec<NudgeLog<T>>,
    /// Changes to the session: in the turn, after it, or before the first.
    pub(super) changes: Vec<ChangeLog<T>>,
    /// Your own `!cmd` runs.
    pub(super) local: Vec<LocalLog<T>>,
    /// What the next request had shed to fit, until it starts.
    pub(super) shed: Option<(NodeId, T, ShedFacts)>,
    /// What could not be placed, by kind.
    pub(super) unplaced: BTreeMap<Unplaced, u32>,
    /// The request what streams now belongs to: the last one started. The
    /// calls its reply makes start after its end and are still its own.
    pub(super) current: Option<u32>,
    /// The turn's tokens, in and out, once `Done` says them.
    pub(super) totals: Option<(u32, u32)>,
}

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
    pub(super) rewrite: Option<Rewrite>,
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

impl<T: Copy> TraceLog<T> {
    /// The same record with every time read through `at`: from the
    /// reducer's clock to milliseconds from the turn's start, as a saved
    /// record keeps it, and back.
    #[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    pub(in crate::turn) fn timed<U: Copy>(&self, at: impl Fn(T) -> U) -> TraceLog<U> {
        let at = &at;
        let opt = |time: Option<T>| time.map(at);
        TraceLog {
            you: self.you,
            end: self.end,
            loose_fold: self.loose_fold,
            gap: self.gap,
            requests: self
                .requests
                .iter()
                .map(|r| RequestLog {
                    id: r.id,
                    fold: r.fold,
                    n: r.n,
                    model: r.model.clone(),
                    began: at(r.began),
                    ended: opt(r.ended),
                    ending: r.ending,
                    usage: r.usage.clone(),
                    cache_reported: r.cache_reported,
                    usage_reported: r.usage_reported,
                    first_token_ms: r.first_token_ms,
                    stop: r.stop.clone(),
                    broke: r.broke.clone(),
                    head: r.head.clone(),
                    drafted: opt(r.drafted),
                    sent: r.sent.clone(),
                })
                .collect(),
            calls: self
                .calls
                .iter()
                .map(|c| CallLog {
                    id: c.id,
                    call_id: c.call_id.clone(),
                    nth: c.nth,
                    request: c.request,
                    name: c.name.clone(),
                    label: c.label.clone(),
                    began: at(c.began),
                    ended: opt(c.ended),
                    status: c.status,
                    size: c.size.clone(),
                    rewrite: c.rewrite.clone(),
                    held: c.held,
                })
                .collect(),
            waits: self
                .waits
                .iter()
                .map(|w| WaitLog {
                    id: w.id,
                    call: w.call,
                    began: at(w.began),
                    ended: opt(w.ended),
                    allowed: w.allowed,
                    for_session: w.for_session,
                    rule: w.rule.clone(),
                    findings: w.findings.clone(),
                })
                .collect(),
            parts: self
                .parts
                .iter()
                .map(|p| PartLog {
                    id: p.id,
                    kind: p.kind.clone(),
                    request: p.request,
                    began: at(p.began),
                    ended: opt(p.ended),
                    head: p.head.clone(),
                    shown: p.shown,
                    continues: p.continues,
                })
                .collect(),
            asides: self
                .asides
                .iter()
                .map(|a| AsideLog {
                    id: a.id,
                    kind: a.kind,
                    label: a.label.clone(),
                    request: a.request,
                    began: at(a.began),
                    ended: opt(a.ended),
                    compacting: a.compacting,
                    context: a.context.clone(),
                    on: a.on,
                    placed: a.placed,
                })
                .collect(),
            prompts: self
                .prompts
                .iter()
                .map(|p| PromptLog {
                    id: p.id,
                    request: p.request,
                    began: at(p.began),
                    facts: p.facts.clone(),
                    refs: p.refs.clone(),
                    before: p.before.clone(),
                })
                .collect(),
            nudges: self
                .nudges
                .iter()
                .map(|n| NudgeLog {
                    id: n.id,
                    facts: n.facts.clone(),
                    request: n.request,
                    at: at(n.at),
                })
                .collect(),
            changes: self
                .changes
                .iter()
                .map(|c| ChangeLog {
                    id: c.id,
                    change: c.change.clone(),
                    at: at(c.at),
                    placed: c.placed,
                })
                .collect(),
            local: self
                .local
                .iter()
                .map(|l| LocalLog {
                    id: l.id,
                    call_id: l.call_id.clone(),
                    name: l.name.clone(),
                    label: l.label.clone(),
                    status: l.status,
                    size: l.size.clone(),
                    elapsed_ms: l.elapsed_ms,
                    at: at(l.at),
                    placed: l.placed,
                })
                .collect(),
            shed: self
                .shed
                .as_ref()
                .map(|(id, time, facts)| (*id, at(*time), facts.clone())),
            unplaced: self.unplaced.clone(),
            current: self.current,
            totals: self.totals,
        }
    }

    /// Every node id the record gives out: its own, not those it refers to
    /// in other turns.
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    pub(in crate::turn) fn own_ids(&self) -> Vec<NodeId> {
        let mut ids = vec![self.you, self.end, self.loose_fold, self.gap];
        for r in &self.requests {
            ids.extend([r.id, r.fold]);
        }
        ids.extend(self.calls.iter().map(|c| c.id));
        ids.extend(self.waits.iter().map(|w| w.id));
        ids.extend(self.parts.iter().map(|p| p.id));
        ids.extend(self.asides.iter().map(|a| a.id));
        ids.extend(self.prompts.iter().map(|p| p.id));
        ids.extend(self.nudges.iter().map(|n| n.id));
        ids.extend(self.changes.iter().map(|c| c.id));
        ids.extend(self.local.iter().map(|l| l.id));
        ids.extend(self.shed.as_ref().map(|(id, ..)| *id));
        ids
    }

    /// Every node id in the record, its own and those it refers to, read
    /// through `own` (one of this turn's) and `sent` (the Prompt node of the
    /// request a piece was first sent with, in turn `turn`): what a record
    /// saved and read back does to its ids. The turns that origins name
    /// are read through `turn`.
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    pub(in crate::turn) fn renumber(
        &mut self,
        own: &impl Fn(NodeId) -> NodeId,
        sent: &impl Fn(Option<usize>, NodeId) -> Option<NodeId>,
        turn: &impl Fn(Option<usize>) -> Option<usize>,
    ) {
        for id in [
            &mut self.you,
            &mut self.end,
            &mut self.loose_fold,
            &mut self.gap,
        ] {
            *id = own(*id);
        }
        for r in &mut self.requests {
            r.id = own(r.id);
            r.fold = own(r.fold);
            if let Some(refs) = &mut r.sent {
                refs.renumber(sent, turn);
            }
        }
        for c in &mut self.calls {
            c.id = own(c.id);
        }
        for w in &mut self.waits {
            w.id = own(w.id);
            w.call = own(w.call);
        }
        for p in &mut self.parts {
            p.id = own(p.id);
        }
        for a in &mut self.asides {
            a.id = own(a.id);
            a.on = a.on.map(own);
        }
        for p in &mut self.prompts {
            p.id = own(p.id);
            p.request = own(p.request);
            p.refs.renumber(sent, turn);
            if let Some(before) = &mut p.before {
                before.renumber(sent, turn);
            }
            p.facts.since = p.facts.since.and_then(|(at, n)| match at {
                Some(at) => turn(Some(at)).map(|at| (Some(at), n)),
                None => Some((None, n)),
            });
        }
        for n in &mut self.nudges {
            n.id = own(n.id);
        }
        for c in &mut self.changes {
            c.id = own(c.id);
        }
        for l in &mut self.local {
            l.id = own(l.id);
        }
        if let Some((id, ..)) = &mut self.shed {
            *id = own(*id);
        }
    }
}

impl TraceLog {
    pub(in crate::turn) fn new(ids: &mut u64) -> Self {
        let mut next = || {
            *ids += 1;
            NodeId(*ids)
        };
        Self {
            you: next(),
            end: next(),
            loose_fold: next(),
            gap: next(),
            requests: Vec::new(),
            calls: Vec::new(),
            waits: Vec::new(),
            parts: Vec::new(),
            asides: Vec::new(),
            prompts: Vec::new(),
            nudges: Vec::new(),
            changes: Vec::new(),
            local: Vec::new(),
            shed: None,
            unplaced: BTreeMap::new(),
            current: None,
            totals: None,
        }
    }

    /// The turn's tokens, in and out: what `Done` said, else the sum of its
    /// requests' so far.
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    pub(super) fn tokens(&self) -> (u32, u32) {
        self.totals.unwrap_or_else(|| {
            self.requests.iter().fold((0, 0), |(i, o), request| {
                (
                    i + request.usage.input_tokens,
                    o + request.usage.output_tokens,
                )
            })
        })
    }

    /// How many of the turn's requests streamed, and ended, without the
    /// server reporting their tokens: the turn's tokens leave them out. A
    /// request still running, one the run stopped (which counts what it
    /// spent) and one refused before any stream began (an overflow, an HTTP
    /// error: it has no first token) are not.
    pub(super) fn unreported(&self) -> usize {
        self.requests
            .iter()
            .filter(|request| {
                matches!(
                    request.ending,
                    Some(RequestEnding::Answered | RequestEnding::Failed)
                )
            })
            .filter(|request| request.first_token_ms.is_some())
            .filter(|request| !request.counted())
            .count()
    }

    /// A question waits on you: a wait not yet answered.
    pub(super) fn waits_on_you(&self) -> bool {
        self.waits.iter().any(|wait| wait.ended.is_none())
    }

    fn request_mut(&mut self, n: u32) -> Option<&mut RequestLog> {
        self.requests
            .iter_mut()
            .rev()
            .find(|request| request.n == n)
    }

    fn current_mut(&mut self) -> Option<&mut RequestLog> {
        let n = self.current?;
        self.request_mut(n)
    }

    /// The call `call_id` names now: the last the turn heard of with it.
    fn call_mut(&mut self, call_id: &str) -> Option<&mut CallLog> {
        self.calls
            .iter_mut()
            .rev()
            .find(|call| call.call_id == call_id)
    }

    /// A new call `call_id`, with what it is numbered among the turn's
    /// calls of that id.
    fn push_call(&mut self, mut call: CallLog) {
        call.nth = self
            .calls
            .iter()
            .filter(|other| other.call_id == call.call_id)
            .count();
        self.calls.push(call);
    }

    /// The waits on the call `call_id` names that are still open close at
    /// `at`, answered or not.
    fn close_waits(
        &mut self,
        call_id: &str,
        at: Instant,
        allowed: Option<bool>,
        for_session: bool,
    ) {
        let Some(call) = self.call_mut(call_id).map(|call| call.id) else {
            return;
        };
        for wait in &mut self.waits {
            if wait.call == call && wait.ended.is_none() {
                wait.ended = Some(at);
                wait.allowed = allowed;
                wait.for_session = for_session;
            }
        }
    }

    fn close_aside(&mut self, kind: AsideKind, at: Instant) -> Option<&mut AsideLog> {
        let aside = self
            .asides
            .iter_mut()
            .rev()
            .find(|aside| aside.kind == kind && aside.ended.is_none())?;
        aside.ended = Some(at);
        Some(aside)
    }

    /// One more of `what` could not be placed.
    pub(super) fn count(&mut self, what: Unplaced) {
        *self.unplaced.entry(what).or_default() += 1;
    }

    /// A shed whose request never started sits aside at its own time.
    fn settle_shed(&mut self) {
        if let Some((id, at, facts)) = self.shed.take() {
            self.asides.push(AsideLog {
                id,
                kind: AsideKind::Context,
                label: present::shed(facts.results),
                request: self.current,
                began: at,
                ended: Some(at),
                compacting: false,
                context: ContextAside::Shed(facts),
                on: None,
                placed: Placed::During,
            });
        }
    }

    /// Everything still open ends at `at`: the turn is over.
    pub(in crate::turn) fn close(&mut self, at: Instant) {
        self.settle_shed();
        for request in &mut self.requests {
            request.ended.get_or_insert(at);
        }
        for call in &mut self.calls {
            call.ended.get_or_insert(at);
            call.status.get_or_insert(NodeStatus::Stopped);
        }
        for wait in &mut self.waits {
            wait.ended.get_or_insert(at);
        }
        for part in &mut self.parts {
            part.ended.get_or_insert(at);
        }
        for aside in &mut self.asides {
            aside.ended.get_or_insert(at);
        }
    }

    /// What the conversation recorded before its first turn joins it: the
    /// turn this log is.
    pub(in crate::turn) fn take_early(&mut self, early: Self) {
        self.changes.extend(early.changes);
        self.asides.extend(early.asides);
        self.local.extend(early.local);
        for (what, count) in early.unplaced {
            *self.unplaced.entry(what).or_default() += count;
        }
    }
}

/// Add `data` to `head` until it holds a whole line with words in it, and
/// never past [`HEAD_BYTES`] (cut where a character ends).
fn grow_head(head: &mut String, data: &str) {
    let whole = head.len() >= HEAD_BYTES
        || head
            .split_inclusive('\n')
            .any(|line| line.ends_with('\n') && !line.trim().is_empty());
    if whole {
        return;
    }
    let mut end = data.len().min(HEAD_BYTES - head.len());
    while !data.is_char_boundary(end) {
        end -= 1;
    }
    head.push_str(&data[..end]);
}

/// The changes to the session `event` says, for a conversation following
/// `session` (`None`: any): a model or a setting, a kept default, the tools
/// a rebuild added, removed and changed. Nothing for any other event, or a
/// setting of another session's.
fn changes_of(
    event: &AgentEvent,
    session: Option<&str>,
    provider: Option<&model::ProviderName>,
) -> Vec<Change> {
    let ours = |id: &str| session.is_none_or(|session| session == id);
    match event {
        AgentEvent::ModelChanged { was, is } => vec![Change::Model {
            was: was.clone(),
            is: is.clone(),
        }],
        AgentEvent::ToolsChanged {
            added,
            removed,
            changed,
        } => [
            (ToolChange::Added, added),
            (ToolChange::Removed, removed),
            (ToolChange::Changed, changed),
        ]
        .into_iter()
        .filter(|(_, names)| !names.is_empty())
        .map(|(how, names)| Change::Tools {
            how,
            names: names.clone(),
        })
        .collect(),
        AgentEvent::SessionSettingChanged {
            session_id,
            name,
            value,
            was,
        } if ours(session_id) => vec![Change::Setting {
            setting: Setting::named(name),
            was: was.clone(),
            is: value.clone(),
        }],
        // A setting kept for another provider (an effort, the thinking
        // switch) is not what this session runs at, as the app's tray says.
        AgentEvent::SessionSettingKept {
            session_id,
            name,
            value,
            provider: kept_for,
        } if ours(session_id) && (kept_for.is_none() || kept_for.as_ref() == provider) => {
            vec![Change::Kept {
                setting: Setting::named(name),
                value: value.clone(),
            }]
        }
        _ => Vec::new(),
    }
}

/// An event only a turn sends: one that arrives with no turn open has no
/// place, and is counted ([`Unplaced::OutsideTurn`]).
const fn turns_own(event: &AgentEvent) -> bool {
    matches!(
        event,
        AgentEvent::TextDelta { .. }
            | AgentEvent::ThinkingDelta { .. }
            | AgentEvent::ToolStart { .. }
            | AgentEvent::ToolArgsRewritten { .. }
            | AgentEvent::ToolCalling { .. }
            | AgentEvent::StreamQuiet { .. }
            | AgentEvent::ToolProgress { .. }
            | AgentEvent::ToolEnd { .. }
            | AgentEvent::DraftRejected { .. }
            | AgentEvent::TurnIncomplete { .. }
            | AgentEvent::RequestStart { .. }
            | AgentEvent::RequestEnd { .. }
            | AgentEvent::HookRunning { label: Some(_) }
            | AgentEvent::Nudged { .. }
            | AgentEvent::Shed { .. }
            | AgentEvent::Compacting
            | AgentEvent::PromptCut { .. }
            | AgentEvent::ThinkingCut { .. }
            | AgentEvent::ThinkingRepeat { .. }
            | AgentEvent::RepeatCut { .. }
    )
}

/// What a Context aside is, by the event that made it.
fn compaction(summary: Option<&capabilities_core::SummaryCall>) -> ContextAside {
    ContextAside::Compaction {
        summary: summary.cloned(),
    }
}

impl Transcript {
    pub(super) fn next_node(&mut self) -> NodeId {
        self.node_ids += 1;
        NodeId(self.node_ids)
    }

    /// The running turn's record: the last turn's, while it has not ended.
    fn log_mut(&mut self) -> Option<&mut TraceLog> {
        self.marks
            .last_mut()
            .filter(|mark| mark.ended.is_none())
            .map(|mark| &mut mark.log)
    }

    /// Where what happens with no turn open is kept, and how it is placed:
    /// after the last turn, or before the first.
    fn between_mut(&mut self) -> (&mut TraceLog, Placed) {
        let (log, placed) = self.record_mut();
        (
            log,
            if placed == Placed::During {
                Placed::After
            } else {
                placed
            },
        )
    }

    /// The record what happens now goes to: the running turn's, else the
    /// one kept between turns (after the last turn, or before the first).
    fn record_mut(&mut self) -> (&mut TraceLog, Placed) {
        let placed = match self.marks.last() {
            Some(mark) if mark.ended.is_none() => Placed::During,
            Some(_) => Placed::After,
            None => Placed::Before,
        };
        if let Some(mark) = self.marks.last_mut() {
            (&mut mark.log, placed)
        } else {
            let ids = &mut self.node_ids;
            (self.early.get_or_insert_with(|| TraceLog::new(ids)), placed)
        }
    }

    /// One more of `what` could not be placed, in the turn that runs or the
    /// one kept between turns.
    pub(in crate::turn) fn count_unplaced(&mut self, what: Unplaced) {
        self.record_mut().0.count(what);
    }

    /// Record what `event` says of the turn's time beyond its blocks: a
    /// request's boundaries, a question, a rejected draft, a hook, a cut, a
    /// nudge, a change to the session. The calls, thoughts and text are
    /// recorded where their blocks are made, so a call settled already is
    /// passed over as it is there.
    #[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
    pub(in crate::turn) fn trace_event(&mut self, event: &AgentEvent) {
        let now = self.now();
        // The session this conversation follows: a setting of another one
        // (an agent may run several) is not this conversation's.
        if let AgentEvent::SessionSaved { session_id } | AgentEvent::SessionReset { session_id } =
            event
        {
            self.session = Some(session_id.clone());
        }
        // What a request was sent is kept whether or not a turn is open, so
        // a later request that refers to it finds it.
        let mut taken: Option<Taken> = match event {
            AgentEvent::RequestStart { n, sent, .. } => Some(self.take_sent(*n, sent)),
            _ => None,
        };
        if let AgentEvent::ModelChanged { is: Some(is), .. } = event {
            self.provider = Some(is.provider.clone());
        }
        let changes = changes_of(event, self.session.as_deref(), self.provider.as_ref());
        if self.log_mut().is_none() {
            self.trace_between(event, changes, now);
            return;
        }
        for change in changes {
            let id = self.next_node();
            if let Some(log) = self.log_mut() {
                log.changes.push(ChangeLog {
                    id,
                    change,
                    at: now,
                    placed: Placed::During,
                });
            }
        }
        // The events that make a node take their ids (a request three: its
        // own, its fold's and the part it carries on); the rest take none.
        let makes_node = matches!(
            event,
            AgentEvent::RequestStart { .. }
                | AgentEvent::ApprovalRequest { .. }
                | AgentEvent::DraftRejected { .. }
                | AgentEvent::HookRunning { label: Some(_) }
                | AgentEvent::Compacting
                | AgentEvent::Compacted { .. }
                | AgentEvent::PromptCut { .. }
                | AgentEvent::ThinkingCut { .. }
                | AgentEvent::ThinkingRepeat { .. }
                | AgentEvent::RepeatCut { .. }
                | AgentEvent::Nudged { .. }
                | AgentEvent::Shed { .. }
        );
        let (id, fold, carried) = if makes_node {
            (self.next_node(), self.next_node(), self.next_node())
        } else {
            (NodeId(0), NodeId(0), NodeId(0))
        };
        let mut active = self.active_part;
        let Some(log) = self.log_mut() else {
            return;
        };
        let current = log.current;
        let point = |kind: AsideKind, label: String| AsideLog {
            id,
            kind,
            label,
            request: current,
            began: now,
            ended: Some(now),
            compacting: false,
            context: ContextAside::Cut,
            on: None,
            placed: Placed::During,
        };
        match event {
            AgentEvent::RequestStart { n, model, .. } => {
                // A request left open (its end lost) ends where the next
                // begins.
                if let Some(open) = log.current_mut().filter(|open| open.ended.is_none()) {
                    open.ended = Some(now);
                }
                log.requests.push(RequestLog {
                    id,
                    fold,
                    n: *n,
                    model: model.clone(),
                    began: now,
                    ended: None,
                    ending: None,
                    usage: Usage::default(),
                    cache_reported: false,
                    usage_reported: false,
                    first_token_ms: None,
                    stop: None,
                    broke: None,
                    head: String::new(),
                    drafted: None,
                    sent: taken.as_ref().map(|taken| taken.refs.clone()),
                });
                if let Some(prompt) = taken.take().and_then(|taken| taken.prompt) {
                    log.prompts.push(PromptLog {
                        id: prompt.id,
                        request: id,
                        began: now,
                        facts: prompt.facts,
                        refs: prompt.refs,
                        before: prompt.before,
                    });
                }
                // What it had shed to fit sits on its row.
                match log.shed.take() {
                    Some((shed, _, facts)) if facts.request == *n => {
                        log.asides.push(AsideLog {
                            id: shed,
                            kind: AsideKind::Context,
                            label: present::shed(facts.results),
                            request: Some(*n),
                            began: now,
                            ended: Some(now),
                            compacting: false,
                            context: ContextAside::Shed(facts),
                            on: Some(id),
                            placed: Placed::During,
                        });
                    }
                    other => {
                        log.shed = other;
                        log.settle_shed();
                    }
                }
                log.current = Some(*n);
                // A block still open (a reply cut at the length limit, which
                // this request continues) is a part of each request: the
                // part so far ends here, and the rest is this one's.
                let open = active
                    .and_then(|open| log.parts.iter_mut().rev().find(|part| part.id == open))
                    .filter(|part| part.ended.is_none());
                if let Some(part) = open {
                    part.ended = Some(now);
                    let kind = part.kind.clone();
                    log.parts.push(PartLog {
                        id: carried,
                        kind,
                        request: Some(*n),
                        began: now,
                        ended: None,
                        head: String::new(),
                        shown: false,
                        continues: true,
                    });
                    active = Some(carried);
                }
            }
            AgentEvent::RequestEnd {
                n,
                ending,
                usage,
                cache_reported,
                usage_reported,
                first_token_ms,
                stop,
                broke,
            } => {
                if let Some(request) = log.request_mut(*n) {
                    request.ended = Some(now);
                    request.ending = Some(*ending);
                    request.usage = usage.clone();
                    request.cache_reported = *cache_reported;
                    request.usage_reported = *usage_reported;
                    request.first_token_ms = *first_token_ms;
                    request.stop.clone_from(stop);
                    request.broke.clone_from(broke);
                }
            }
            AgentEvent::TextDelta { data } => {
                if let Some(request) = log.current_mut() {
                    grow_head(&mut request.head, data);
                }
            }
            AgentEvent::ApprovalRequest {
                call_id,
                tool_name,
                label,
                session_rule,
                findings,
                ..
            } => {
                // The question may come before the call's start: the call is
                // heard of here, and its start times it.
                if log
                    .call_mut(call_id)
                    .is_none_or(|call| call.ended.is_some())
                {
                    log.push_call(CallLog {
                        id: fold,
                        call_id: call_id.clone(),
                        nth: 0,
                        request: current,
                        name: tool_name.clone(),
                        label: label.clone(),
                        began: now,
                        ended: None,
                        status: None,
                        size: String::new(),
                        rewrite: None,
                        held: None,
                    });
                }
                if let Some(call) = log.call_mut(call_id).filter(|call| call.ended.is_none()) {
                    let call = call.id;
                    log.waits.push(WaitLog {
                        id,
                        call,
                        began: now,
                        ended: None,
                        allowed: None,
                        for_session: false,
                        rule: session_rule.clone(),
                        findings: findings.clone(),
                    });
                }
            }
            AgentEvent::DraftRejected {
                capability,
                reason,
                draft_solid_bytes,
            } => {
                if let Some(request) = log.current_mut() {
                    request.drafted = Some(now);
                }
                // The text that was the draft is the draft's, as the blocks
                // make it one `RejectedDraft`: the text since the last call
                // (the whole reply), or with a count only this stream's, the
                // current request's (what came before it stands).
                let since = log.calls.iter().map(|call| call.began).max();
                let drafted = |part: &PartLog| {
                    part.kind == PartKind::Text
                        && since.is_none_or(|since| part.began >= since)
                        && (draft_solid_bytes.is_none() || part.request == current)
                };
                let began = log
                    .parts
                    .iter()
                    .filter(|part| drafted(part))
                    .map(|part| part.began)
                    .min()
                    .unwrap_or(now);
                log.parts.retain(|part| !drafted(part));
                log.parts.push(PartLog {
                    id,
                    kind: PartKind::Draft {
                        capability: capability.clone(),
                        reason: reason.clone(),
                    },
                    request: current,
                    began,
                    ended: Some(now),
                    head: String::new(),
                    shown: true,
                    continues: false,
                });
            }
            AgentEvent::HookRunning { label } => {
                // One hook's word at a time, as the live line shows it: a new
                // one ends the last.
                log.close_aside(AsideKind::Hook, now);
                if let Some(label) = label {
                    log.asides.push(AsideLog {
                        ended: None,
                        ..point(AsideKind::Hook, label.clone())
                    });
                }
            }
            AgentEvent::Compacting => log.asides.push(AsideLog {
                ended: None,
                compacting: true,
                context: compaction(None),
                ..point(AsideKind::Context, present::COMPACTING.to_string())
            }),
            AgentEvent::Compacted {
                before,
                after,
                summary,
                ..
            } => {
                let words = present::compacted(*before, *after);
                match log
                    .close_aside(AsideKind::Context, now)
                    .filter(|aside| aside.compacting)
                {
                    Some(aside) => {
                        aside.label = words;
                        aside.compacting = false;
                        aside.context = compaction(summary.as_ref());
                    }
                    None => log.asides.push(AsideLog {
                        context: compaction(summary.as_ref()),
                        ..point(AsideKind::Context, words)
                    }),
                }
            }
            AgentEvent::PromptCut { expected, reported } => log.asides.push(point(
                AsideKind::Context,
                present::prompt_cut(*expected, *reported),
            )),
            AgentEvent::ThinkingCut {
                thought,
                limit,
                recovery,
            } => log.asides.push(point(
                AsideKind::Context,
                present::thinking_cut(*thought, *limit, *recovery),
            )),
            AgentEvent::ThinkingRepeat {
                thought,
                looped,
                recovery,
            } => log.asides.push(point(
                AsideKind::Context,
                present::thinking_repeat(*thought, *looped, *recovery),
            )),
            AgentEvent::RepeatCut { dropped, .. } => log
                .asides
                .push(point(AsideKind::Context, present::repeat_cut(*dropped))),
            AgentEvent::Nudged { kind, text, calls } => log.nudges.push(NudgeLog {
                id,
                facts: NudgeFacts {
                    kind: *kind,
                    text: text.clone(),
                    calls: calls.clone(),
                },
                request: current,
                at: now,
            }),
            AgentEvent::Shed {
                n,
                results,
                tokens,
                calls,
            } => {
                // The request built again (after a compaction) says it again:
                // the last stands.
                let id = log.shed.take().map_or(id, |(was, ..)| was);
                log.shed = Some((
                    id,
                    now,
                    ShedFacts {
                        request: *n,
                        results: *results,
                        tokens: *tokens,
                        calls: calls.clone(),
                    },
                ));
            }
            AgentEvent::Done {
                input_tokens,
                output_tokens,
            } => log.totals = Some((*input_tokens, *output_tokens)),
            _ => {}
        }
        self.active_part = active;
    }

    /// `event` came with no turn open: a change to the session, or a
    /// `/compact`, is kept with the turn before (after its end), or before
    /// the first turn; a turn's own event has no place and is counted;
    /// anything else (the gauge, a save, the command list) is the
    /// conversation's, not a turn's.
    fn trace_between(&mut self, event: &AgentEvent, changes: Vec<Change>, now: Instant) {
        for change in changes {
            let id = self.next_node();
            let (log, placed) = self.between_mut();
            log.changes.push(ChangeLog {
                id,
                change,
                at: now,
                placed,
            });
        }
        match event {
            AgentEvent::Compacted {
                before,
                after,
                summary,
                ..
            } => {
                let id = self.next_node();
                let (log, placed) = self.between_mut();
                log.asides.push(AsideLog {
                    id,
                    kind: AsideKind::Context,
                    label: present::compacted(*before, *after),
                    request: None,
                    began: now,
                    ended: Some(now),
                    compacting: false,
                    context: compaction(summary.as_ref()),
                    on: None,
                    placed,
                });
            }
            // The window's own run (a revert, a commit from its Changes
            // tab), as the frontend said: drawn as your own `!cmd` is, once
            // it ends. A start nobody said is the window's has no place.
            AgentEvent::ToolStart {
                call_id,
                name,
                label,
                ..
            } if self.window_marked.remove(call_id) => {
                self.window_runs
                    .insert(call_id.clone(), (name.clone(), label.clone(), now));
            }
            AgentEvent::ToolEnd {
                call_id, result, ..
            } if self.window_runs.contains_key(call_id) => {
                if let Some((name, label, began)) = self.window_runs.remove(call_id) {
                    let status =
                        if super::super::status_of(result) == super::super::ToolStatus::Done {
                            super::super::ToolStatus::Done
                        } else {
                            super::super::ToolStatus::Error
                        };
                    let elapsed = u64::try_from(now.saturating_duration_since(began).as_millis())
                        .unwrap_or(u64::MAX);
                    self.ran_locally(&Block::ToolCall {
                        call_id: call_id.clone(),
                        name,
                        label,
                        args: Value::Null,
                        status,
                        result: Some(result.clone()),
                        progress: crate::turn::Progress::default(),
                        elapsed_ms: Some(elapsed),
                    });
                }
            }
            AgentEvent::ToolProgress { call_id, .. }
            | AgentEvent::ToolArgsRewritten { call_id, .. }
                if self.window_runs.contains_key(call_id) => {}
            event if turns_own(event) => self.between_mut().0.count(Unplaced::OutsideTurn),
            _ => {}
        }
    }

    /// The call `call_id` the frontend is about to play with no turn open is
    /// its own run (a revert, a commit from its Changes tab), not the
    /// model's: its start and end make a node of yours after the turn, as
    /// your own `!cmd` does. A start with no turn open that is not said so
    /// stays counted among what could not be placed.
    pub fn window_run(&mut self, call_id: &str) {
        self.window_marked.insert(call_id.to_string());
    }

    /// The session this conversation follows, and the provider of the model
    /// it runs on, as the frontend knows them: a setting of another session
    /// of the same agent, or one kept for another provider, is not drawn. A
    /// `None` leaves what was known.
    pub fn follow(&mut self, session: Option<&str>, provider: Option<&model::ProviderName>) {
        if let Some(session) = session {
            self.session = Some(session.to_string());
        }
        if let Some(provider) = provider {
            self.provider = Some(provider.clone());
        }
    }

    /// Your own `!cmd` ended as `block`: it joins the turn that runs (aside
    /// the row it ended in), or the turn before (after its end), or the
    /// first turn (before its message). Its step is the block, once the
    /// block is in the conversation (a run skipped never is).
    pub fn ran_locally(&mut self, block: &Block) {
        let Block::ToolCall {
            call_id,
            name,
            label,
            status,
            result,
            elapsed_ms,
            ..
        } = block
        else {
            return;
        };
        let now = self.now();
        let id = self.next_node();
        let failed = *status != super::super::ToolStatus::Done;
        let size = present::size(
            super::super::steps::present_step(name),
            failed,
            result.as_deref().unwrap_or_default(),
        )
        .unwrap_or_default();
        let (log, placed) = self.record_mut();
        log.local.push(LocalLog {
            id,
            call_id: call_id.clone(),
            name: name.clone(),
            label: label.clone(),
            status: if failed {
                NodeStatus::Failed
            } else {
                NodeStatus::Done
            },
            size,
            elapsed_ms: elapsed_ms.unwrap_or(0),
            at: now,
            placed,
        });
    }

    /// The person answered the question on `call_id` with `answer`: the
    /// turn stops waiting on them now, and the call's own time starts.
    /// [`crate::question::Prompt::settle`] says it for every frontend that
    /// answers through it.
    pub fn answered(&mut self, call_id: &str, answer: ApprovalAnswer) {
        let now = self.now();
        self.answered_at(call_id, answer, now);
    }

    /// The person answered the question on `call_id` (the call `unstarted`
    /// names) with `answer`, at `at`: the turn stops waiting on them
    /// ([`Self::answered_at`]), and a deny settles the call's step as
    /// denied now ([`Self::deny`]), because the stop that follows usually
    /// ends the turn before the call's own end arrives. What every reducer
    /// that hears an answer does: a frontend's
    /// ([`crate::question::Prompt::settle`]) and the session layer's record.
    pub fn answer_question(
        &mut self,
        call_id: &str,
        answer: ApprovalAnswer,
        unstarted: super::super::Unstarted,
        at: Instant,
    ) {
        self.answered_at(call_id, answer, at);
        if !allows(answer) {
            self.deny(call_id, Some(unstarted));
        }
    }

    /// [`Self::answered`] at `at`.
    pub fn answered_at(&mut self, call_id: &str, answer: ApprovalAnswer, at: Instant) {
        if let Some(log) = self.log_mut() {
            log.close_waits(
                call_id,
                at,
                Some(allows(answer)),
                answer == ApprovalAnswer::AllowForSession,
            );
        }
    }

    /// A call started (its `ToolStart`, not for a call settled already).
    pub(in crate::turn) fn trace_call_started(
        &mut self,
        call_id: &str,
        name: &str,
        label: &ToolLabel,
    ) {
        let now = self.now();
        let id = self.next_node();
        let Some(log) = self.log_mut() else {
            return;
        };
        let current = log.current;
        match log.call_mut(call_id) {
            // Heard of by its question first: it starts now.
            Some(call) if call.ended.is_none() => {
                call.began = now;
                call.name = name.to_string();
                call.label = label.clone();
            }
            // A new call, or one that gives an ended call's id again.
            _ => log.push_call(CallLog {
                id,
                call_id: call_id.to_string(),
                nth: 0,
                request: current,
                name: name.to_string(),
                label: label.clone(),
                began: now,
                ended: None,
                status: None,
                size: String::new(),
                rewrite: None,
                held: None,
            }),
        }
    }

    /// A gate renamed a running call (a rewrite, or its question).
    pub(in crate::turn) fn trace_call_renamed(&mut self, call_id: &str, label: &ToolLabel) {
        if let Some(call) = self
            .log_mut()
            .and_then(|log| log.call_mut(call_id))
            .filter(|call| call.ended.is_none())
        {
            call.label = label.clone();
        }
    }

    /// A hook rewrote the arguments of the running call `call_id`, which the
    /// model sent as `label` and `args`, to `ran`. The model's are the first
    /// heard; a later rewrite moves what ran.
    pub(in crate::turn) fn trace_call_rewritten(
        &mut self,
        call_id: &str,
        label: &ToolLabel,
        args: &Value,
        ran: &Value,
    ) {
        if let Some(call) = self
            .log_mut()
            .and_then(|log| log.call_mut(call_id))
            .filter(|call| call.ended.is_none())
        {
            match &mut call.rewrite {
                Some(rewrite) => rewrite.ran = Rewrite::shown(ran),
                None => call.rewrite = Some(Rewrite::of(label.clone(), args, ran)),
            }
        }
    }

    /// A call ended `status`, with `result` when it has one; `held` says
    /// which guard of the run refused it, when one did (its `status` is then
    /// [`NodeStatus::Held`], kept in the log as a failure beside the kind).
    /// One the record has not heard of is taken from `unstarted` (a call
    /// denied before its start), timed from `since`.
    pub(in crate::turn) fn trace_call_ended(
        &mut self,
        call_id: &str,
        status: NodeStatus,
        result: Option<&str>,
        held: Option<crate::Held>,
        unstarted: Option<(&str, &ToolLabel, Option<Instant>)>,
    ) {
        let now = self.now();
        let id = self.next_node();
        let Some(log) = self.log_mut() else {
            return;
        };
        log.close_waits(call_id, now, None, false);
        if log
            .call_mut(call_id)
            .is_none_or(|call| call.ended.is_some())
        {
            let Some((name, label, since)) = unstarted else {
                return;
            };
            let current = log.current;
            log.push_call(CallLog {
                id,
                call_id: call_id.to_string(),
                nth: 0,
                request: current,
                name: name.to_string(),
                label: label.clone(),
                began: since.unwrap_or(now),
                ended: None,
                status: None,
                size: String::new(),
                rewrite: None,
                held: None,
            });
        }
        if let Some(call) = log.call_mut(call_id).filter(|call| call.ended.is_none()) {
            call.ended = Some(now);
            // A held call is a failure to a reader that does not know the
            // kind: the record keeps that, and the kind beside it.
            call.status = Some(if held.is_some() {
                NodeStatus::Failed
            } else {
                status
            });
            call.held = held;
            call.size = present::size(
                super::super::steps::present_step(&call.name),
                status != NodeStatus::Done,
                result.unwrap_or_default(),
            )
            .unwrap_or_default();
        }
    }

    /// A thought or a text block opens: a part of the current request,
    /// whose id the active block keeps until it settles.
    pub(in crate::turn) fn trace_part_began(&mut self, thinking: bool) {
        let now = self.now();
        let id = self.next_node();
        self.active_part = None;
        let Some(log) = self.log_mut() else {
            return;
        };
        let request = log.current;
        log.parts.push(PartLog {
            id,
            kind: if thinking {
                PartKind::Thinking
            } else {
                PartKind::Text
            },
            request,
            began: now,
            ended: None,
            head: String::new(),
            shown: false,
            continues: false,
        });
        self.active_part = Some(id);
    }

    /// The active part streamed `data`.
    pub(in crate::turn) fn trace_part_grew(&mut self, data: &str) {
        let Some(id) = self.active_part else {
            return;
        };
        if let Some(part) = self
            .log_mut()
            .and_then(|log| log.parts.iter_mut().rev().find(|part| part.id == id))
        {
            part.shown |= !data.trim().is_empty();
            grow_head(&mut part.head, data);
        }
    }

    /// The active part settled (its block was flushed).
    pub(in crate::turn) fn trace_part_ended(&mut self) {
        let now = self.now();
        let Some(id) = self.active_part.take() else {
            return;
        };
        if let Some(part) = self
            .log_mut()
            .and_then(|log| log.parts.iter_mut().rev().find(|part| part.id == id))
        {
            part.ended.get_or_insert(now);
        }
    }
}

/// Whether `answer` lets the call run: an allow, once or for the session.
/// Nobody to ask (`Unattended`) denies it as a no does.
const fn allows(answer: ApprovalAnswer) -> bool {
    matches!(
        answer,
        ApprovalAnswer::AllowOnce | ApprovalAnswer::AllowForSession
    )
}
