//! Durable history-maintenance capability API.
//!
//! Compaction — rewriting the *durable* conversation when it grows too long —
//! is owned by a capability, not the engine. A capability contributes a
//! [`HistoryMaintainer`] via [`crate::Capability::history_maintainer`] (a
//! typed-resource contributor, like [`crate::Capability::workspace_dirs`]);
//! bundle assembly enforces a single contributor, which the engine triggers at
//! safe lifecycle points (manual `/compact`, and after a settled turn).
//!
//! Unlike [`crate::RequestEdit`] — which edits a throwaway per-request working
//! copy and never the durable history — this API rewrites the authoritative
//! conversation. That conversation lives in one place: the session-memory
//! store ([`crate::SessionMemory`]). The maintainer reads the transcript from
//! that store, rewrites it, and saves it back; the engine holds no copy. The
//! engine only builds the [`HistoryMaintenanceContext`], keeps cancel/shutdown
//! responsive while the pass runs, and relays the outcome to frontends. Every
//! *policy* decision lives in the maintainer:
//!
//! - when an [`HistoryMaintenanceTrigger::AutoAfterTurn`] pass is warranted (the
//!   auto-compaction threshold),
//! - whether the rewritten history is acceptable (e.g. it actually shrank and
//!   is not empty),
//! - the wording of a failure,
//! - and no-op behavior.

use std::sync::Arc;

use async_trait::async_trait;
use model::Model;

use crate::SessionMemory;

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

/// Run state the engine hands a [`HistoryMaintainer`]. It carries everything a
/// maintainer needs to decide and perform a pass without reaching into the
/// engine: what triggered it, which session to maintain and the store that
/// holds it, the model (for summarization), the authoritative context window,
/// and the engine's request-shaped estimate of current usage (the `/context`
/// gauge's `used_tokens`), against which an auto-threshold is measured.
///
/// Every field is owned, so the maintenance future borrows this context and
/// never the engine.
pub struct HistoryMaintenanceContext {
    /// What prompted this pass.
    pub trigger: HistoryMaintenanceTrigger,
    /// Stable identity of the active conversation/session. Empty if detached,
    /// in which case there is nothing to maintain.
    pub session_id: Arc<str>,
    /// The session-memory store holding the conversation. The maintainer loads
    /// the transcript for [`Self::session_id`] from it and saves the rewrite
    /// back to it.
    pub memory: Arc<dyn SessionMemory>,
    /// The model label recorded with a saved transcript.
    pub model_label: Arc<str>,
    /// The workspace root recorded with a saved transcript.
    pub cwd: Arc<str>,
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

/// The result of a [`HistoryMaintainer::maintain`] pass. Only
/// [`Self::Replaced`] means the store changed; every other variant leaves the
/// saved conversation untouched.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HistoryMaintenanceOutcome {
    /// No change warranted — below the auto-threshold, too short to compact,
    /// nothing saved yet under the session, or a genuine no-op. Not an error.
    Unchanged,
    /// The store now holds a rewritten conversation: `before` messages became
    /// `after`. The maintainer guarantees the rewrite is a strict improvement
    /// (it actually shrank the estimated history), is not empty, and preserves
    /// transcript invariants (role alternation, `ToolCall`/`ToolResult`
    /// pairing, the recent tail).
    Replaced { before: usize, after: usize },
    /// This capability cannot perform maintenance right now (e.g. disabled by
    /// config). Distinct from [`Self::Unchanged`] so the engine can tell
    /// "declined to act" from "nothing to do".
    Unavailable,
    /// A pass was attempted but failed, or produced an unacceptable result; the
    /// string is the reason to surface. The saved conversation is untouched.
    Failed(String),
}

/// A durable history-maintenance strategy contributed by a capability. Owns all
/// compaction policy — the auto-threshold, whether a result is acceptable, the
/// wording of a failure, and no-op behavior — and the read-modify-write against
/// the session-memory store. The engine drives it multiplexed against its
/// control ops (so a long summarization stays cancellable) and relays the
/// outcome.
///
/// Lives in `capabilities-core`, not the engine, so both the engine and the
/// compaction capability can name it without a dependency cycle.
#[async_trait]
pub trait HistoryMaintainer: Send + Sync {
    /// Decide and perform a maintenance pass over the conversation saved under
    /// `ctx.session_id` in `ctx.memory`. A pass that is accepted saves the
    /// rewrite to the store before returning
    /// [`HistoryMaintenanceOutcome::Replaced`]. The engine may drop this future
    /// on cancel or shutdown, so an implementation must never leave a partly
    /// written transcript: save once, with the store's atomic replace.
    async fn maintain(&self, ctx: &HistoryMaintenanceContext) -> HistoryMaintenanceOutcome;
}
