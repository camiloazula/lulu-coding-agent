//! The inline approval route: a bridge from the run's approval gateway to the
//! frontend.
//!
//! The runner runs in a background tokio task and calls
//! `ApprovalProvider::approve` whenever a tool needs user confirmation.
//! That call must round-trip to the CLI, which surfaces a TUI prompt and
//! eventually returns an answer.
//!
//! Wire shape:
//!   1. `InlineApprovalProvider::approve` allocates a fresh `approval_id`,
//!      registers a `oneshot::Sender<ApprovalAnswer>` in `pending` under that
//!      id, and emits `AgentEvent::ApprovalRequest`, naming the session rule
//!      an allow for the session would keep and carrying what made the gate
//!      judge the call risky. A model's turn emits it in its place among the
//!      run's events ([`QuestionQueue`]): after the call's start, and all before.
//!   2. The CLI receives the event, prompts the user, sends back
//!      `AgentOp::ApprovalResponse { approval_id, answer }`.
//!   3. The agent's main loop handles the op by looking up the sender
//!      in `pending` and firing it.
//!   4. The provider's `.approve` wakes from the oneshot await with the
//!      answer and returns an `ApprovalDecision`.

use super::recorder::{EventOut, EventSink};
use super::Agent;
use std::sync::{
    atomic::{AtomicU64, Ordering},
    Arc, Mutex,
};

use async_trait::async_trait;
use capabilities_core::RecoverPoisonedLock;
use capabilities_core::SessionRule;
use model::{ApprovalDecision, ApprovalProvider, RiskFinding, ToolLabel};
use serde_json::Value;
use std::collections::HashMap;
#[cfg(test)]
use tokio::sync::mpsc;
use tokio::sync::oneshot;

use super::events::AgentEvent;
use super::ops::ApprovalAnswer;
use super::turn_task::{QuestionQueue, WaitingQuestions};
use crate::conversation::denial;

pub(super) type ApprovalSenders = Arc<Mutex<HashMap<u64, oneshot::Sender<ApprovalAnswer>>>>;

/// The agent's approval slots: the answers waiting for a person, by id, and
/// where the next id comes from.
pub(super) struct Approvals {
    /// Pending interactive-approval slots. The agent's approval gateway
    /// inserts a `oneshot::Sender<ApprovalAnswer>` under a fresh id, then awaits
    /// the receiver. When the CLI responds with an `ApprovalResponse`
    /// op, the agent looks up the sender here and fires it.
    pub(super) pending: ApprovalSenders,
    /// Agent-lifetime approval id source shared by every per-turn approval
    /// provider, so stale prompt responses cannot collide with a later turn.
    pub(super) next_id: Arc<AtomicU64>,
}

impl Approvals {
    /// Fire the slot waiting on `approval_id` with `answer`. A slot that is
    /// gone is a stale answer, and nothing happens.
    pub(super) fn route(&self, approval_id: u64, answer: ApprovalAnswer) {
        if let Some(sender) = self.pending.lock().recover_poisoned().remove(&approval_id) {
            let _ = sender.send(answer);
        }
    }

    /// Drop every slot: each waiting provider sees its closed oneshot as a
    /// denial.
    pub(super) fn drain(&self) {
        self.pending.lock().recover_poisoned().clear();
    }
}

/// How a question names the call it asks about: the run's own labels, so
/// the card's title is what the step says (`Runner::tool_label`).
pub(super) type CallLabels = Arc<dyn Fn(&str, &Value) -> ToolLabel + Send + Sync>;

pub(super) struct InlineApprovalProvider {
    event_tx: EventSink,
    pending: ApprovalSenders,
    next_id: Arc<AtomicU64>,
    labels: CallLabels,
    /// Who reads the reason of a denial: the model for a turn's calls, a
    /// person for a frontend's own gated action.
    reader: denial::Reader,
    /// The queue a turn's question waits in for its turn behind the run's
    /// events; `None` asks at once (a frontend's own action has no run events).
    queue: Option<QuestionQueue>,
}

impl InlineApprovalProvider {
    /// The channel of a model's turn: a denial reads to the model.
    pub(super) fn new(
        event_tx: impl Into<EventSink>,
        pending: ApprovalSenders,
        next_id: Arc<AtomicU64>,
        labels: CallLabels,
    ) -> Self {
        Self {
            event_tx: event_tx.into(),
            pending,
            next_id,
            labels,
            reader: denial::Reader::Model,
            queue: None,
        }
    }

    /// The channel of a model's turn whose run's events the turn's
    /// forwarder sends on: a question goes out in its place among them.
    pub(super) fn in_turn(mut self, queue: QuestionQueue) -> Self {
        self.queue = Some(queue);
        self
    }

    /// The channel of a frontend's own gated action (its shell run, a
    /// revert): a denial is shown to the person who started it, in short.
    pub(super) fn for_frontend(mut self) -> Self {
        self.reader = denial::Reader::Frontend;
        self
    }
}

#[async_trait]
impl ApprovalProvider for InlineApprovalProvider {
    async fn approve(
        &self,
        tool_name: &str,
        args: &Value,
        call_id: &str,
        risks: &[RiskFinding],
    ) -> ApprovalDecision {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (reply_tx, reply_rx) = oneshot::channel::<ApprovalAnswer>();

        // Register the reply slot BEFORE emitting the event — otherwise a
        // very fast CLI response could race and hit an empty pending map.
        {
            let mut guard = self.pending.lock().recover_poisoned();
            guard.insert(id, reply_tx);
        }

        // What the run sent before the question (the call's start among
        // it) reaches the frontend first, and the record, which hears the
        // answer below, has heard all of it.
        if let Some(queue) = &self.queue {
            queue.wait_for_turn().await;
        }
        let send_result = self
            .event_tx
            .send(AgentEvent::ApprovalRequest {
                approval_id: id,
                tool_name: tool_name.to_string(),
                args: args.clone(),
                // Named here, by the arguments asked about: a rewrite that
                // has not reached the frontend yet cannot leave it stale.
                label: (self.labels)(tool_name, args),
                call_id: call_id.to_string(),
                // A call the gate found risky is allowed once only: no rule
                // covers it, so the question offers none. The one exception
                // is a file call beyond the workspace, covered by its folder
                // (`SessionRule::for_asked`).
                session_rule: SessionRule::for_asked(tool_name, args, risks)
                    .map(|rule| rule.words().to_string()),
                findings: risks.to_vec(),
            })
            .await;
        // Every way the question can end without an allow is a deny, and
        // the words the model reads for each are built in `denial::reason`
        // from the findings the gate had: a person's no, and the three ways
        // nobody could be asked (a frontend with no one to ask, the channel
        // closed, the request dropped) which read the same to the model.
        let nobody = || {
            ApprovalDecision::Deny(denial::reason(
                self.reader,
                denial::ApprovalRefusal::NobodyToAsk,
                tool_name,
                risks,
            ))
        };
        if send_result.is_err() {
            // CLI has gone away; clean up our pending slot and deny.
            self.pending.lock().recover_poisoned().remove(&id);
            return nobody();
        }

        let answer = reply_rx.await;
        // The record of a model's turn hears the answer as a frontend's
        // reducer does; a frontend's own run (a revert, a commit) is not
        // recorded.
        if let (Ok(answer), denial::Reader::Model) = (&answer, self.reader) {
            if !matches!(answer, ApprovalAnswer::Unattended) {
                self.event_tx.answered(
                    call_id,
                    tool_name,
                    &(self.labels)(tool_name, args),
                    args,
                    *answer,
                );
            }
        }
        match answer {
            Ok(ApprovalAnswer::AllowOnce) => ApprovalDecision::Allow,
            Ok(ApprovalAnswer::AllowForSession) => ApprovalDecision::AllowForSession,
            Ok(ApprovalAnswer::Deny) => ApprovalDecision::Deny(denial::reason(
                self.reader,
                denial::ApprovalRefusal::PersonSaidNo,
                tool_name,
                risks,
            )),
            Ok(ApprovalAnswer::Unattended) | Err(_) => nobody(),
        }
    }
}

/// Build the interactive approval channel for a turn: an
/// [`InlineApprovalProvider`] that turns a gate's Ask into
/// `AgentEvent::ApprovalRequest` and waits for the matching op response.
/// Injected onto each turn's [`CapabilityContext`] (the permission
/// capability calls it), so a bundle rebuild needs no re-install — the
/// channel is rebuilt fresh per turn from the agent's stable `event_tx`
/// and pending map. Its questions wait their turn behind the run's events
/// in the [`WaitingQuestions`] it gives with it, which the turn's forwarder
/// serves (`TurnTask::questions`).
pub(super) fn approval_channel(
    agent: &Agent,
    event_tx: &impl EventOut,
) -> (Arc<dyn ApprovalProvider>, WaitingQuestions) {
    let (queue, questions) = QuestionQueue::pair();
    let channel = inline_approval(agent, event_tx).in_turn(queue);
    (Arc::new(channel), questions)
}

/// [`approval_channel`] for a frontend's own gated action (its
/// shell run, a revert), where a denial is shown to the person who
/// started it and not read by the model.
pub(super) fn frontend_approval_channel(
    agent: &Agent,
    event_tx: &impl EventOut,
) -> Arc<dyn ApprovalProvider> {
    Arc::new(inline_approval(agent, event_tx).for_frontend())
}

fn inline_approval(agent: &Agent, event_tx: &impl EventOut) -> InlineApprovalProvider {
    let runner = Arc::clone(&agent.bundle.runner);
    InlineApprovalProvider::new(
        event_tx.sink(),
        agent.approvals.pending.clone(),
        agent.approvals.next_id.clone(),
        Arc::new(move |name, args| runner.tool_label(name, args)),
    )
}

#[cfg(test)]
mod tests;
