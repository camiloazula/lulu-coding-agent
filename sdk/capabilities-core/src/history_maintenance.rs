//! Durable history-maintenance capability API.
//!
//! Compaction — rewriting the *durable* conversation when it grows too long —
//! is owned by a capability, not the agent. A capability contributes a
//! [`HistoryMaintainer`] via [`crate::Capability::history_maintainer`] (a
//! typed-resource contributor, like [`crate::Capability::workspace_dirs`]);
//! bundle assembly enforces a single contributor, which the agent triggers at
//! safe lifecycle points (manual `/compact`, and after a settled turn).
//!
//! Unlike [`crate::RequestEdit`] — which edits a throwaway per-request working
//! copy and never the durable history — this API rewrites the authoritative
//! conversation. That conversation lives in one place: the session-memory
//! store ([`crate::SessionMemory`]). The maintainer reads the transcript from
//! that store, rewrites it, and saves it back; the agent holds no copy. The
//! agent only builds the [`HistoryMaintenanceContext`], keeps cancel/shutdown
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
/// policy off this: [`Self::Manual`] and [`Self::InTurn`] always attempt a
/// pass, while [`Self::AutoAfterTurn`] is subject to the maintainer's own
/// auto-threshold (it may decline with [`HistoryMaintenanceOutcome::Unchanged`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HistoryMaintenanceTrigger {
    /// The user explicitly asked (e.g. `/compact`). Bypasses the auto-threshold
    /// — a manual pass always attempts to compact.
    Manual,
    /// A turn just settled at an idle boundary. Subject to the maintainer's
    /// auto-threshold: it decides whether the conversation has grown large
    /// enough to warrant a pass.
    AutoAfterTurn,
    /// A turn's next request would be refused "context full", and the
    /// conversation saved before the turn is the larger part of it. Bypasses
    /// the auto-threshold. Only the saved conversation is rewritten: it is
    /// committed, while the turn in progress lives in the run and is saved
    /// after it, as for any turn.
    InTurn,
}

/// Run state the agent hands a [`HistoryMaintainer`]. It carries everything a
/// maintainer needs to decide and perform a pass without reaching into the
/// agent: what triggered it, which session to maintain and the store that
/// holds it, the model (for summarization), the authoritative context window,
/// and the agent's request-shaped estimate of current usage (the `/context`
/// gauge's `used_tokens`), against which an auto-threshold is measured.
///
/// Every field is owned, so the maintenance future borrows this context and
/// never the agent.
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
    /// The model's limits the agent budgets against: its window (already
    /// incorporating any per-model `context_window` config), a separate
    /// input limit (an engine's, or one learned from an out-of-memory
    /// refusal) and its output cap. An unknown window means "no
    /// auto-threshold": the maintainer never fires on an unbounded window.
    pub limits: model::ModelLimits,
    /// What lulu records about the model's engine, beside its limits.
    pub engine_profile: model::EngineProfile,
    /// The agent's request-shaped estimate of what the next turn will consume
    /// (carried history + system prompt + tool schemas) — the same number the
    /// `/context` gauge shows. An [`HistoryMaintenanceTrigger::AutoAfterTurn`]
    /// threshold is measured against this, not against the raw history size.
    pub used_tokens: usize,
}

impl HistoryMaintenanceContext {
    /// The window in tokens, `0` when unknown.
    #[must_use]
    pub fn context_window(&self) -> usize {
        self.limits.window_tokens()
    }
}

/// The model call a compaction made to write its summary: the model, its
/// tokens in and out, and how long it took. A model call of the session's
/// that is no request of a turn, so a trace shows it beside the compaction.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SummaryCall {
    pub model: String,
    pub input_tokens: u32,
    pub output_tokens: u32,
    pub took_ms: u64,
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
    /// pairing, the recent tail). `summary` is the model call that wrote the
    /// summary, `None` when no model wrote one (the mechanical compactor).
    Replaced {
        before: usize,
        after: usize,
        summary: Option<SummaryCall>,
    },
    /// This capability cannot perform maintenance right now (e.g. disabled by
    /// config). Distinct from [`Self::Unchanged`] so the agent can tell
    /// "declined to act" from "nothing to do".
    Unavailable,
    /// A pass was attempted but failed, or produced an unacceptable result; the
    /// string is the reason to surface. The saved conversation is untouched.
    Failed(String),
}

/// What compacting the conversation now would do, estimated before it is
/// done: how much of the
/// conversation would be folded into a summary and how large the summary
/// would be. The numbers are [`model::estimate`]'s, so they are counted
/// as the rest of the request is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CompactionEstimate {
    /// The messages the pass would fold into the summary.
    pub folded_messages: usize,
    /// The turns among them: the user's own messages, not a tool result.
    pub folded_turns: usize,
    /// The size of the folded messages.
    pub folded_tokens: usize,
    /// The size the summary and its framing would be, at most.
    pub summary_tokens: usize,
}

impl CompactionEstimate {
    /// What the pass would free: the folded messages less the summary.
    #[must_use]
    pub const fn freed_tokens(&self) -> usize {
        self.folded_tokens.saturating_sub(self.summary_tokens)
    }
}

/// A durable history-maintenance strategy contributed by a capability. Owns all
/// compaction policy — the auto-threshold, whether a result is acceptable, the
/// wording of a failure, and no-op behavior — and the read-modify-write against
/// the session-memory store. The agent drives it multiplexed against its
/// control ops (so a long summarization stays cancellable) and relays the
/// outcome.
///
/// Lives in `capabilities-core`, not `agent`, so both the agent and the
/// compaction capability can name it without a dependency cycle.
#[async_trait]
pub trait HistoryMaintainer: Send + Sync {
    /// Decide and perform a maintenance pass over the conversation saved under
    /// `ctx.session_id` in `ctx.memory`. A pass that is accepted saves the
    /// rewrite to the store before returning
    /// [`HistoryMaintenanceOutcome::Replaced`]. The agent may drop this future
    /// on cancel or shutdown, so an implementation must never leave a partly
    /// written transcript: save once, with the store's atomic replace.
    async fn maintain(&self, ctx: &HistoryMaintenanceContext) -> HistoryMaintenanceOutcome;

    /// What a manual pass over `messages` would fold and free, before it is
    /// run: `None` when the strategy would leave them as they are (too short
    /// to fold), or cannot say. Reads the messages only; asks no model.
    fn estimate(&self, messages: &[model::Message]) -> Option<CompactionEstimate> {
        let _ = messages;
        None
    }
}
