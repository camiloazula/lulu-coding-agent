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
//!      an allow for the session would keep.
//!   2. The CLI receives the event, prompts the user, sends back
//!      `AgentOp::ApprovalResponse { approval_id, answer }`.
//!   3. The agent's main loop handles the op by looking up the sender
//!      in `pending` and firing it.
//!   4. The provider's `.approve` wakes from the oneshot await with the
//!      answer and returns an `ApprovalDecision`.

use std::sync::{
    atomic::{AtomicU64, Ordering},
    Arc, Mutex, PoisonError,
};

use async_trait::async_trait;
use capabilities_core::SessionRule;
use model::{ApprovalDecision, ApprovalProvider};
use serde_json::Value;
use std::collections::HashMap;
use tokio::sync::{mpsc, oneshot};

use super::events::AgentEvent;
use super::ops::ApprovalAnswer;

/// An approval waiting for its answer: where the answer goes, and the call it
/// is about (the session layer journals a denied call when the turn stops).
pub(super) struct PendingApproval {
    pub(super) reply: oneshot::Sender<ApprovalAnswer>,
    pub(super) tool_name: String,
    pub(super) args: Value,
}

pub(super) type ApprovalSenders = Arc<Mutex<HashMap<u64, PendingApproval>>>;

pub(super) struct InlineApprovalProvider {
    event_tx: mpsc::Sender<AgentEvent>,
    pending: ApprovalSenders,
    next_id: Arc<AtomicU64>,
}

impl InlineApprovalProvider {
    pub(super) fn new(
        event_tx: mpsc::Sender<AgentEvent>,
        pending: ApprovalSenders,
        next_id: Arc<AtomicU64>,
    ) -> Self {
        Self {
            event_tx,
            pending,
            next_id,
        }
    }
}

#[async_trait]
impl ApprovalProvider for InlineApprovalProvider {
    async fn approve(&self, tool_name: &str, args: &Value, call_id: &str) -> ApprovalDecision {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (reply_tx, reply_rx) = oneshot::channel::<ApprovalAnswer>();

        // Register the reply slot BEFORE emitting the event — otherwise a
        // very fast CLI response could race and hit an empty pending map.
        {
            let mut guard = self.pending.lock().unwrap_or_else(PoisonError::into_inner);
            guard.insert(
                id,
                PendingApproval {
                    reply: reply_tx,
                    tool_name: tool_name.to_string(),
                    args: args.clone(),
                },
            );
        }

        let send_result = self
            .event_tx
            .send(AgentEvent::ApprovalRequest {
                approval_id: id,
                tool_name: tool_name.to_string(),
                args: args.clone(),
                call_id: call_id.to_string(),
                session_rule: SessionRule::for_call(tool_name, args)
                    .map(|rule| rule.words().to_string()),
            })
            .await;
        if send_result.is_err() {
            // CLI has gone away; clean up our pending slot and deny.
            self.pending
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .remove(&id);
            return ApprovalDecision::Deny("approval channel closed (CLI not listening)".into());
        }

        match reply_rx.await {
            Ok(ApprovalAnswer::AllowOnce) => ApprovalDecision::Allow,
            Ok(ApprovalAnswer::AllowForSession) => ApprovalDecision::AllowForSession,
            Ok(ApprovalAnswer::Deny) => ApprovalDecision::Deny("user denied".into()),
            Err(_) => {
                ApprovalDecision::Deny("approval request dropped before the user answered".into())
            }
        }
    }
}
