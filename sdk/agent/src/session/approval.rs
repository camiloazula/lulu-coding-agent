//! The inline approval route: a bridge from the run's approval gateway to the
//! frontend.
//!
//! The runner runs in a background tokio task and calls
//! `ApprovalProvider::approve` whenever a tool needs user confirmation.
//! That call must round-trip to the CLI, which surfaces a TUI prompt and
//! eventually returns a yes/no.
//!
//! Wire shape:
//!   1. `InlineApprovalProvider::approve` allocates a fresh `approval_id`,
//!      registers a `oneshot::Sender<bool>` in `pending` under that id,
//!      and emits `AgentEvent::ApprovalRequest`.
//!   2. The CLI receives the event, prompts the user, sends back
//!      `AgentOp::ApprovalResponse { approval_id, allow }`.
//!   3. The agent's main loop handles the op by looking up the sender
//!      in `pending` and firing it.
//!   4. The provider's `.approve` wakes from the oneshot await with the
//!      bool and returns an `ApprovalDecision`.

use std::sync::{
    atomic::{AtomicU64, Ordering},
    Arc, Mutex, PoisonError,
};

use async_trait::async_trait;
use model::{ApprovalDecision, ApprovalProvider};
use serde_json::Value;
use std::collections::HashMap;
use tokio::sync::{mpsc, oneshot};

use super::events::AgentEvent;

pub(super) type ApprovalSenders = Arc<Mutex<HashMap<u64, oneshot::Sender<bool>>>>;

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
        let (reply_tx, reply_rx) = oneshot::channel::<bool>();

        // Register the reply slot BEFORE emitting the event — otherwise a
        // very fast CLI response could race and hit an empty pending map.
        {
            let mut guard = self.pending.lock().unwrap_or_else(PoisonError::into_inner);
            guard.insert(id, reply_tx);
        }

        let send_result = self
            .event_tx
            .send(AgentEvent::ApprovalRequest {
                approval_id: id,
                tool_name: tool_name.to_string(),
                args: args.clone(),
                call_id: call_id.to_string(),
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
            Ok(true) => ApprovalDecision::Allow,
            Ok(false) => ApprovalDecision::Deny("user denied".into()),
            Err(_) => {
                ApprovalDecision::Deny("approval request dropped before the user answered".into())
            }
        }
    }
}
