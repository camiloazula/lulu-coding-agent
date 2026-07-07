//! Durable history-maintenance capability API.
//!
//! Compaction — rewriting the *durable* conversation when it grows too long —
//! is owned by a capability, not the engine. A capability contributes a
//! [`HistoryMaintainer`] via [`crate::Capability::history_maintainer`] (a
//! typed-resource contributor, exactly parallel to
//! [`crate::Capability::workspace_dirs`]); the engine installs the first `Some`
//! it finds and calls it at safe lifecycle points (manual `/compact`, and after
//! a settled turn).
//!
//! Unlike [`crate::RequestEdit`] — which edits a throwaway per-request working
//! copy and never the durable history — this API mutates the authoritative
//! conversation. The engine stays the transaction boundary: it snapshots
//! history, keeps cancel/shutdown responsive while the maintainer runs, and
//! atomically commits + persists + emits only on success. But every *policy*
//! decision lives in the maintainer, not the engine:
//!
//! - when an [`HistoryMaintenanceTrigger::AutoAfterTurn`] pass is warranted (the
//!   auto-compaction threshold),
//! - whether the rewritten history is acceptable (e.g. it actually shrank),
//! - the wording of a failure,
//! - and no-op behavior.

use std::sync::Arc;

use async_trait::async_trait;
use model::{Message, Model};

/// What prompted a history-maintenance pass. The maintainer keys its threshold
/// policy off this: a [`Self::Manual`] request always attempts a pass, while
/// [`Self::AutoAfterTurn`] is subject to the maintainer's own auto-threshold
/// (it may decline with [`HistoryMaintenanceOutcome::Unchanged`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HistoryMaintenanceTrigger {
    /// The user explicitly asked (e.g. `/compact`). Bypasses the auto-threshold
    /// — a manual pass always attempts to compact.
    Manual,
    /// A turn just settled at an idle boundary. Subject to the maintainer's
    /// auto-threshold: it decides whether the conversation has grown large
    /// enough to warrant a pass.
    AutoAfterTurn,
    // A future `BeforeModelRequest` trigger would let a maintainer reshape
    // durable history right before a model call. The run loop has no safe
    // commit point there yet (durable history is only committed at turn
    // boundaries), so that variant is intentionally omitted until one exists —
    // request-only shaping already goes through `before_request`/`RequestEdit`.
}

/// Read-only run state the engine hands a [`HistoryMaintainer`]. It carries
/// everything a maintainer needs to decide and perform a pass without reaching
/// into the engine: what triggered it, the session identity, the model (for
/// summarization), the authoritative context window, and the engine's
/// request-shaped estimate of current usage (the `/context` gauge's
/// `used_tokens`), against which an auto-threshold is measured.
pub struct HistoryMaintenanceContext {
    /// What prompted this pass.
    pub trigger: HistoryMaintenanceTrigger,
    /// Stable identity of the active conversation/session. Empty if detached.
    pub session_id: Arc<str>,
    /// The active model — used for LLM summarization. Supplied per call so the
    /// maintainer holds no model and needs no rebuild on a `/model` swap.
    pub model: Arc<dyn Model>,
    /// The effective context window (tokens) the engine budgets against — the
    /// model's window, already incorporating any per-model `context_window`
    /// config. `0` when unbounded/unknown; the maintainer must treat that as
    /// "no auto-threshold" (never fire on an unbounded window).
    pub context_window: usize,
    /// The engine's request-shaped estimate of what the next turn will consume
    /// (carried history + system prompt + tool schemas) — the same number the
    /// `/context` gauge shows. An [`HistoryMaintenanceTrigger::AutoAfterTurn`]
    /// threshold is measured against this, not against the raw history size.
    pub used_tokens: usize,
}

/// The result of a [`HistoryMaintainer::maintain`] pass. The engine commits only
/// [`Self::Replace`]; every other variant leaves durable history untouched.
pub enum HistoryMaintenanceOutcome {
    /// No change warranted — below the auto-threshold, too short to compact, or
    /// a genuine no-op. Not an error.
    Unchanged,
    /// Replace durable history with this sequence. The maintainer guarantees it
    /// is a strict improvement (it actually shrank the estimated history) and
    /// preserves transcript invariants (role alternation, `ToolCall`/
    /// `ToolResult` pairing, the recent tail). The engine still refuses a
    /// structurally invalid (e.g. empty) replacement before persisting.
    Replace(Vec<Message>),
    /// This capability cannot perform maintenance right now (e.g. disabled by
    /// config). Distinct from [`Self::Unchanged`] so the engine can tell
    /// "declined to act" from "nothing to do".
    Unavailable,
    /// A pass was attempted but failed, or produced an unacceptable result; the
    /// string is the reason to surface. Durable history is left untouched.
    Failed(String),
}

/// A durable history-maintenance strategy contributed by a capability. Owns all
/// compaction policy: the auto-threshold, whether a result is acceptable, the
/// wording of a failure, and no-op behavior. The engine drives it multiplexed
/// against its control ops (so a long summarization stays cancellable) and
/// commits [`HistoryMaintenanceOutcome::Replace`] atomically.
///
/// Lives in `capabilities-core`, not the engine, so both the engine and the
/// compaction capability can name it without a dependency cycle — exactly as
/// the former low-level `Compactor` did, but one level up: the trigger and
/// validation decisions that used to sit in the engine are now the maintainer's.
#[async_trait]
pub trait HistoryMaintainer: Send + Sync {
    /// Decide and perform a maintenance pass over a snapshot of the durable
    /// conversation. `messages` is owned so the maintainer can rewrite and
    /// return it. Returning [`HistoryMaintenanceOutcome::Replace`] hands the
    /// engine a strictly-better sequence to commit; any other variant leaves
    /// history untouched. The engine runs this future multiplexed against its
    /// control ops, so a slow summarization stays cancellable.
    async fn maintain(
        &self,
        ctx: &HistoryMaintenanceContext,
        messages: Vec<Message>,
    ) -> HistoryMaintenanceOutcome;
}
