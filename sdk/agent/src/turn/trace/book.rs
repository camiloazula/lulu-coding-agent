//! What the trace's recorder keeps across a conversation's turns: the ids it
//! has given out, the part the active block is, the session and provider the
//! conversation follows, and the window's own runs.

use std::collections::{HashMap, HashSet};
use std::time::Instant;

use model::ToolLabel;
use serde_json::Value;

use super::changes::RewrittenCall;
use super::record::{grow_head, CallLog, LocalLog, PartKind, PartLog};
use super::{NodeId, NodeStatus};
use crate::turn::{Block, Transcript};
use crate::{present, ApprovalAnswer};

/// The recorder's state that outlives a turn's log ([`super::TraceLog`]).
#[derive(Debug, Default)]
pub(in crate::turn) struct TraceBook {
    /// The last trace node id given out ([`NodeId`]): ids are never given
    /// twice in a conversation.
    pub(in crate::turn) node_ids: u64,
    /// The trace part (a thought, a text) the active block is.
    pub(in crate::turn) active_part: Option<NodeId>,
    /// The session this conversation follows, once an event named it: a
    /// setting of another session of the same agent is not its.
    pub(in crate::turn) session: Option<String>,
    /// The provider of the model the session runs on, when known: a setting
    /// kept for another provider's model is not this session's.
    pub(in crate::turn) provider: Option<model::ProviderName>,
    /// The window's own runs (a revert, a commit from its Changes tab)
    /// started with no turn open, by call id: their tool, label and start,
    /// until their end makes them a node of the trace.
    pub(in crate::turn) window_runs: HashMap<String, (String, ToolLabel, Instant)>,
    /// The calls the frontend said are its own runs
    /// ([`super::super::Transcript::window_run`]) whose start has not come
    /// yet.
    pub(in crate::turn) window_marked: HashSet<String>,
}

impl Transcript {
    pub(super) fn next_node(&mut self) -> NodeId {
        self.book.node_ids += 1;
        NodeId(self.book.node_ids)
    }

    /// The call `call_id` the frontend is about to play with no turn open is
    /// its own run (a revert, a commit from its Changes tab), not the
    /// model's: its start and end make a node of yours after the turn, as
    /// your own `!cmd` does. A start with no turn open that is not said so
    /// stays counted among what could not be placed.
    pub fn window_run(&mut self, call_id: &str) {
        self.book.window_marked.insert(call_id.to_string());
    }

    /// The session this conversation follows, and the provider of the model
    /// it runs on, as the frontend knows them: a setting of another session
    /// of the same agent, or one kept for another provider, is not drawn. A
    /// `None` leaves what was known.
    pub fn follow(&mut self, session: Option<&str>, provider: Option<&model::ProviderName>) {
        if let Some(session) = session {
            self.book.session = Some(session.to_string());
        }
        if let Some(provider) = provider {
            self.book.provider = Some(provider.clone());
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
        let now = self.clock.now();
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
    /// [`crate::input::question::Prompt::settle`] says it for every frontend that
    /// answers through it.
    pub fn answered(&mut self, call_id: &str, answer: ApprovalAnswer) {
        let now = self.clock.now();
        self.answered_at(call_id, answer, now);
    }

    /// The person answered the question on `call_id` (the call `unstarted`
    /// names) with `answer`, at `at`: the turn stops waiting on them
    /// ([`Self::answered_at`]), and a deny settles the call's step as
    /// denied now ([`Self::deny`]), because the stop that follows usually
    /// ends the turn before the call's own end arrives. What every reducer
    /// that hears an answer does: a frontend's
    /// ([`crate::input::question::Prompt::settle`]) and the session layer's record.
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
        let now = self.clock.now();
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
                Some(rewrite) => rewrite.ran = RewrittenCall::shown(ran),
                None => call.rewrite = Some(RewrittenCall::of(label.clone(), args, ran)),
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
        let now = self.clock.now();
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
        let now = self.clock.now();
        let id = self.next_node();
        self.book.active_part = None;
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
        self.book.active_part = Some(id);
    }

    /// The active part streamed `data`.
    pub(in crate::turn) fn trace_part_grew(&mut self, data: &str) {
        let Some(id) = self.book.active_part else {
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
        let now = self.clock.now();
        let Some(id) = self.book.active_part.take() else {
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
