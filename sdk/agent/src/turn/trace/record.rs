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

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::changes::{Change, ContextAside, ShedFacts, Unplaced};
use super::record_events::{changes_of, turns_own, NewNode};
pub(super) use super::record_parts::{
    AsideKind, AsideLog, CallLog, ChangeLog, LocalLog, NudgeLog, PartKind, PartLog, Placed,
    PromptLog, RequestLog, WaitLog,
};
use super::sent_ledger::TakenSent;
use super::{NodeId, NodeStatus};
use crate::turn::{Block, Transcript};
use crate::{present, AgentEvent, RequestEnding};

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

impl<T: Copy> TraceLog<T> {
    /// The same record with every time read through `at`: from the
    /// reducer's clock to milliseconds from the turn's start, as a saved
    /// record keeps it, and back.
    pub(in crate::turn) fn timed<U: Copy>(&self, at: impl Fn(T) -> U) -> TraceLog<U> {
        let at = &at;
        TraceLog {
            you: self.you,
            end: self.end,
            loose_fold: self.loose_fold,
            gap: self.gap,
            requests: self
                .requests
                .iter()
                .map(|request| request.timed(at))
                .collect(),
            calls: self.calls.iter().map(|call| call.timed(at)).collect(),
            waits: self.waits.iter().map(|wait| wait.timed(at)).collect(),
            parts: self.parts.iter().map(|part| part.timed(at)).collect(),
            asides: self.asides.iter().map(|aside| aside.timed(at)).collect(),
            prompts: self.prompts.iter().map(|prompt| prompt.timed(at)).collect(),
            nudges: self.nudges.iter().map(|n| n.timed(at)).collect(),
            changes: self.changes.iter().map(|change| change.timed(at)).collect(),
            local: self
                .local
                .iter()
                .map(|local_step| local_step.timed(at))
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
    pub(in crate::turn) fn own_ids(&self) -> Vec<NodeId> {
        let mut ids = vec![self.you, self.end, self.loose_fold, self.gap];
        for request in &self.requests {
            ids.extend([request.id, request.fold]);
        }
        ids.extend(self.calls.iter().map(|call| call.id));
        ids.extend(self.waits.iter().map(|wait| wait.id));
        ids.extend(self.parts.iter().map(|part| part.id));
        ids.extend(self.asides.iter().map(|aside| aside.id));
        ids.extend(self.prompts.iter().map(|prompt| prompt.id));
        ids.extend(self.nudges.iter().map(|n| n.id));
        ids.extend(self.changes.iter().map(|change| change.id));
        ids.extend(self.local.iter().map(|local_step| local_step.id));
        ids.extend(self.shed.as_ref().map(|(id, ..)| *id));
        ids
    }

    /// Every node id in the record, its own and those it refers to, read
    /// through `own` (one of this turn's) and `sent` (the Prompt node of the
    /// request a piece was first sent with, in turn `turn`): what a record
    /// saved and read back does to its ids. The turns that origins name
    /// are read through `turn`.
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
        for request in &mut self.requests {
            request.renumber(own, sent, turn);
        }
        for call in &mut self.calls {
            call.renumber(own);
        }
        for wait in &mut self.waits {
            wait.renumber(own);
        }
        for part in &mut self.parts {
            part.renumber(own);
        }
        for aside in &mut self.asides {
            aside.renumber(own);
        }
        for prompt in &mut self.prompts {
            prompt.renumber(own, sent, turn);
        }
        for n in &mut self.nudges {
            n.renumber(own);
        }
        for change in &mut self.changes {
            change.renumber(own);
        }
        for local_step in &mut self.local {
            local_step.renumber(own);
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
    pub(in crate::turn) fn tokens(&self) -> (u32, u32) {
        self.totals.unwrap_or_else(|| {
            self.requests.iter().fold((0, 0), |(i, output), request| {
                (
                    i + request.usage.input_tokens,
                    output + request.usage.output_tokens,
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
    pub(in crate::turn) fn waits_on_you(&self) -> bool {
        self.waits.iter().any(|wait| wait.ended.is_none())
    }

    pub(super) fn request_mut(&mut self, n: u32) -> Option<&mut RequestLog> {
        self.requests
            .iter_mut()
            .rev()
            .find(|request| request.n == n)
    }

    pub(super) fn current_mut(&mut self) -> Option<&mut RequestLog> {
        let n = self.current?;
        self.request_mut(n)
    }

    /// The call `call_id` names now: the last the turn heard of with it.
    pub(super) fn call_mut(&mut self, call_id: &str) -> Option<&mut CallLog> {
        self.calls
            .iter_mut()
            .rev()
            .find(|call| call.call_id == call_id)
    }

    /// A new call `call_id`, with what it is numbered among the turn's
    /// calls of that id.
    pub(super) fn push_call(&mut self, mut call: CallLog) {
        call.nth = self
            .calls
            .iter()
            .filter(|other| other.call_id == call.call_id)
            .count();
        self.calls.push(call);
    }

    /// The waits on the call `call_id` names that are still open close at
    /// `at`, answered or not.
    pub(super) fn close_waits(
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

    pub(super) fn close_aside(&mut self, kind: AsideKind, at: Instant) -> Option<&mut AsideLog> {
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
    pub(super) fn settle_shed(&mut self) {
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
pub(super) fn grow_head(head: &mut String, data: &str) {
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

/// What a Context aside is, by the event that made it.
pub(super) fn compaction(summary: Option<&capabilities_core::SummaryCall>) -> ContextAside {
    ContextAside::Compaction {
        summary: summary.cloned(),
    }
}

impl Transcript {
    /// The running turn's record: the last turn's, while it has not ended.
    pub(super) fn log_mut(&mut self) -> Option<&mut TraceLog> {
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
    pub(super) fn record_mut(&mut self) -> (&mut TraceLog, Placed) {
        let placed = match self.marks.last() {
            Some(mark) if mark.ended.is_none() => Placed::During,
            Some(_) => Placed::After,
            None => Placed::Before,
        };
        if let Some(mark) = self.marks.last_mut() {
            (&mut mark.log, placed)
        } else {
            let ids = &mut self.book.node_ids;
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
    pub(in crate::turn) fn trace_event(&mut self, event: &AgentEvent) {
        let now = self.clock.now();
        // The session this conversation follows: a setting of another one
        // (an agent may run several) is not this conversation's.
        if let AgentEvent::SessionSaved { session_id } | AgentEvent::SessionReset { session_id } =
            event
        {
            self.book.session = Some(session_id.clone());
        }
        // What a request was sent is kept whether or not a turn is open, so
        // a later request that refers to it finds it.
        let taken: Option<TakenSent> = match event {
            AgentEvent::RequestStart { n, sent, .. } => Some(self.take_sent(*n, sent)),
            _ => None,
        };
        if let AgentEvent::ModelChanged { is: Some(is), .. } = event {
            self.book.provider = Some(is.provider.clone());
        }
        let changes = changes_of(
            event,
            self.book.session.as_deref(),
            self.book.provider.as_ref(),
        );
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
        let mut active = self.book.active_part;
        let Some(log) = self.log_mut() else {
            return;
        };
        let node = NewNode {
            id,
            fold,
            carried,
            now,
            current: log.current,
        };
        match event {
            AgentEvent::RequestStart { .. } => {
                active = node.request_started(log, event, taken, active);
            }
            AgentEvent::RequestEnd { .. } => node.request_ended(log, event),
            AgentEvent::TextDelta { data } => {
                if let Some(request) = log.current_mut() {
                    grow_head(&mut request.head, data);
                }
            }
            AgentEvent::ApprovalRequest { .. } => node.approval_asked(log, event),
            AgentEvent::DraftRejected { .. } => node.draft_rejected(log, event),
            AgentEvent::HookRunning { .. } => node.hook_ran(log, event),
            AgentEvent::Compacting => node.compacting(log),
            AgentEvent::Compacted { .. } => node.compacted(log, event),
            AgentEvent::PromptCut { expected, reported } => {
                node.cut(log, present::prompt_cut(*expected, *reported));
            }
            AgentEvent::ThinkingCut {
                thought,
                limit,
                recovery,
            } => node.cut(log, present::thinking_cut(*thought, *limit, *recovery)),
            AgentEvent::ThinkingRepeat {
                thought,
                looped,
                recovery,
            } => node.cut(log, present::thinking_repeat(*thought, *looped, *recovery)),
            AgentEvent::RepeatCut { dropped, .. } => node.cut(log, present::repeat_cut(*dropped)),
            AgentEvent::Nudged { .. } => node.nudged(log, event),
            AgentEvent::Shed { .. } => node.shed(log, event),
            AgentEvent::Done {
                input_tokens,
                output_tokens,
            } => log.totals = Some((*input_tokens, *output_tokens)),
            _ => {}
        }
        self.book.active_part = active;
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
            } if self.book.window_marked.remove(call_id) => {
                self.book
                    .window_runs
                    .insert(call_id.clone(), (name.clone(), label.clone(), now));
            }
            AgentEvent::ToolEnd {
                call_id, result, ..
            } if self.book.window_runs.contains_key(call_id) => {
                if let Some((name, label, began)) = self.book.window_runs.remove(call_id) {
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
                if self.book.window_runs.contains_key(call_id) => {}
            event if turns_own(event) => self.between_mut().0.count(Unplaced::OutsideTurn),
            _ => {}
        }
    }
}
