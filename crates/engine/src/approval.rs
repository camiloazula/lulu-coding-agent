//! Engine-side bridge for the agent's approval gateway.
//!
//! The agent runs in a background tokio task and calls
//! `ApprovalProvider::approve` whenever a tool needs user confirmation.
//! That call must round-trip to the CLI, which surfaces a TUI prompt and
//! eventually returns a yes/no.
//!
//! Wire shape:
//!   1. `EngineApprovalProvider::approve` allocates a fresh `approval_id`,
//!      registers a `oneshot::Sender<bool>` in `pending` under that id,
//!      and emits `EngineEvent::ApprovalRequest`.
//!   2. The CLI receives the event, prompts the user, sends back
//!      `EngineOp::ApprovalResponse { approval_id, allow }`.
//!   3. The engine's main loop handles the op by looking up the sender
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

use crate::events::EngineEvent;

pub type ApprovalSenders = Arc<Mutex<HashMap<u64, oneshot::Sender<bool>>>>;

pub struct EngineApprovalProvider {
    event_tx: mpsc::Sender<EngineEvent>,
    pending: ApprovalSenders,
    next_id: Arc<AtomicU64>,
}

impl EngineApprovalProvider {
    pub fn new(
        event_tx: mpsc::Sender<EngineEvent>,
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
impl ApprovalProvider for EngineApprovalProvider {
    async fn approve(&self, tool_name: &str, args: &Value) -> ApprovalDecision {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (reply_tx, reply_rx) = oneshot::channel::<bool>();

        // Register the reply slot BEFORE emitting the event — otherwise a
        // very fast CLI response could race and hit an empty pending map.
        {
            let mut guard = self.pending.lock().unwrap_or_else(PoisonError::into_inner);
            guard.insert(id, reply_tx);
        }

        let summary = args_summary(tool_name, args);
        let send_result = self
            .event_tx
            .send(EngineEvent::ApprovalRequest {
                approval_id: id,
                tool_name: tool_name.to_string(),
                args_summary: summary,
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

/// Short, human-readable summary of a tool call to show in the approval
/// prompt. Mirrors the conventions used by the scrollback tool-call line.
fn args_summary(name: &str, args: &Value) -> String {
    match name {
        "bash" => {
            let cmd = args.get("command").and_then(|v| v.as_str()).unwrap_or("");
            let one_line: String = cmd.lines().next().unwrap_or("").chars().take(120).collect();
            format!("\"{one_line}\"")
        }
        "read" | "write" | "edit" | "watch" => {
            let path = args.get("path").and_then(|v| v.as_str()).unwrap_or("");
            format!("\"{path}\"")
        }
        "use_skill" => {
            // Name the skill being trusted, not its hash — the generic
            // object-summary below renders the alphabetically-first key
            // (`content_hash`), which would leave the user approving blind.
            let name = args.get("skill").and_then(|v| v.as_str()).unwrap_or("");
            let root = args.get("root").and_then(|v| v.as_str()).unwrap_or("");
            let dir = args.get("directory").and_then(|v| v.as_str()).unwrap_or("");
            format!("{root} skill \"{name}\" ({dir})")
        }
        _ => {
            if let Some(p) = args.get("path").and_then(|v| v.as_str()) {
                return format!("\"{p}\"");
            }
            if let Value::Object(m) = args {
                if let Some((k, v)) = m.iter().next() {
                    let vs = match v {
                        Value::String(s) => {
                            let t: String = s.chars().take(60).collect();
                            format!("\"{t}\"")
                        }
                        other => other.to_string(),
                    };
                    return format!("{k}: {vs}");
                }
            }
            String::new()
        }
    }
}
