//! Capability lifecycle-hook surface: the types a capability uses to
//! participate in a turn beyond contributing static tools. The hooks
//! themselves are methods on [`crate::Capability`]; this module defines the
//! values they exchange with the agent run loop.
//!
//! The run loop fires these over every loaded capability, in discovery order,
//! at fixed points in a turn (see the `Capability` trait docs). Each is
//! defaulted to a no-op so existing capabilities are unaffected.

use std::sync::Arc;

use async_trait::async_trait;
use model::{ApprovalDecision, ApprovalProvider, Message, Model, ToolDef};
use serde_json::Value;

/// Bounded edit surface handed to [`crate::Capability::before_request`]. It
/// exposes the messages, an appendable system-prompt suffix, and the tool list
/// for *this* request only — never a raw `CompletionRequest` — so a capability
/// can trim/redact history, inject per-turn guidance, or filter tools. The run
/// loop applies the edits to a per-request working copy; the durable
/// conversation is untouched. Capability authors are still responsible for
/// preserving provider transcript invariants (roles and `ToolCall` /
/// `ToolResult` pairing); the run loop validates the working copy before
/// serialization and repairs only mechanically obvious orphaned tool halves.
pub struct RequestEdit<'a> {
    /// The messages for this request (a working copy). Trim or redact in place.
    pub messages: &'a mut Vec<Message>,
    /// Text appended to this request's system prompt. Use for per-turn context
    /// (today's date, a working-set summary) that should not live in history.
    pub system_suffix: &'a mut String,
    /// The tool schemas advertised for this request (a working copy). Filter to
    /// hide tools for this step.
    pub tool_defs: &'a mut Vec<ToolDef>,
    /// The provider-native reasoning-effort value for this request. `None` =
    /// send no effort param (off). Owned by the `thinking` capability, which
    /// sets it in `before_request`; the run loop forwards it onto the
    /// `CompletionRequest`.
    pub thinking: &'a mut Option<String>,
}

/// A capability's verdict on a tool call from [`crate::Capability::before_tool`].
///
/// The run loop combines verdicts across all capabilities: any [`ToolGate::Deny`]
/// short-circuits (first wins); otherwise any [`ToolGate::Allow`] authorizes the
/// call; otherwise (all [`ToolGate::Proceed`]) a read-only tool runs and a
/// writable tool is denied for lack of an authorizing gate (fail-safe).
#[derive(Debug, Clone)]
pub enum ToolGate {
    /// Abstain — this capability takes no position on the call. The default.
    Proceed,
    /// Explicitly authorize the call (e.g. the permission capability allowing a
    /// writable tool). Distinct from `Proceed` so the run loop can tell
    /// "authorized" from "nobody adjudicated".
    Allow,
    /// Block the call; the string is surfaced to the model as the denial reason.
    Deny(String),
}

/// A capability's verdict on the final turn output from
/// [`crate::Capability::before_finish`].
#[derive(Debug, Clone)]
pub enum OutputVerdict {
    /// Let the turn finish with this output.
    Accept,
    /// Reject and send the model back for another pass; the string is the
    /// feedback message. Bounded by a per-run budget in the run loop so a
    /// capability cannot loop the turn forever.
    Retry(String),
}

/// Session-compaction strategy. A capability contributes one via
/// [`crate::Capability::compactor`] and the engine installs it (parallel to
/// the [`crate::Capability::workspace_dirs`] contributor) to rewrite the
/// durable conversation when it grows too long. Lives here, rather than in the
/// engine, so both the engine and the compaction capability can name it without
/// a dependency cycle.
#[async_trait]
pub trait Compactor: Send + Sync {
    /// Compact a conversation, using `model` for any summarization. Returns the
    /// same messages (no-op) or a strictly shorter sequence that preserves the
    /// recent tail and valid tool pairing. The model is supplied per call (not
    /// held by the compactor) so the engine can pass the current model without
    /// rebuilding the strategy on a model swap.
    async fn compact(&self, messages: Vec<Message>, model: Arc<dyn Model>) -> Vec<Message>;
}

/// Fail-safe placeholder approval channel: denies every request. Used as the
/// default [`crate::CapabilityContext::approval`] until a real interactive
/// provider is injected (by the engine, per turn). Denying — never allowing —
/// keeps the gate fail-safe if a wiring step is ever missed.
pub struct DeniedApproval;

#[async_trait]
impl ApprovalProvider for DeniedApproval {
    async fn approve(&self, _tool_name: &str, _args: &Value) -> ApprovalDecision {
        ApprovalDecision::Deny("no approval handler installed".into())
    }
}
