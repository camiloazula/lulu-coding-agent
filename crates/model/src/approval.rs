//! Approval gateway interface.
//!
//! Before dispatching each tool call, `Agent::run_loop` consults an
//! `ApprovalProvider` (if one is configured). The provider returns
//! `Allow` or `Deny(reason)`. A `Deny` short-circuits dispatch — the
//! denied tool's "result" becomes a JSON error string that flows back
//! through the model, so the model sees the rejection and can adapt
//! (e.g. switch strategies, ask the user, or stop).
//!
//! The trait is intentionally mode-agnostic. The decision of *what* mode
//! means — which calls are safe to auto-allow and what an unsafe call does
//! in each mode — lives one layer up (in the `permission` capability's
//! `before_tool` gate). This keeps the model crate free of any UI or policy.

use async_trait::async_trait;
use serde_json::Value;

#[derive(Debug, Clone)]
pub enum ApprovalDecision {
    Allow,
    Deny(String),
}

#[async_trait]
pub trait ApprovalProvider: Send + Sync {
    /// Approve or deny a tool call. `call_id` is the id of the specific call
    /// being gated, so an interactive provider can name the exact call it is
    /// asking about (e.g. correlate a UI prompt with its tool). The result is
    /// awaited inside the agent loop, so the implementation is free to block on
    /// a user prompt, an HTTP call, or any other async work.
    async fn approve(&self, tool_name: &str, args: &Value, call_id: &str) -> ApprovalDecision;
}
