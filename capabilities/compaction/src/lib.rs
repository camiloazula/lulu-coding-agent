//! Compaction capability — session-history compaction, as a capability.
//!
//! It contributes a [`capabilities_core::HistoryMaintainer`] (the LLM-summary
//! strategy with a mechanical fallback, plus the trigger/acceptance policy) via
//! [`Capability::provide`], as a typed resource — exactly parallel to
//! `workspace_dirs`. Bundle assembly enforces a single contributor,
//! and the agent triggers it at safe lifecycle points (manual `/compact`, after
//! a settled turn), supplying the current model and the session-memory store per
//! call. The maintainer loads the conversation from that store, compacts it, and
//! saves the rewrite back: the memory capability's store is the only copy of
//! the conversation, and compaction is a sibling that rewrites it. All
//! compaction policy — *whether* to compact, *whether* the result is
//! acceptable, and the failure wording — lives in the `maintainer` module's
//! `CompactionMaintainer`, not the agent. If no compaction capability is
//! loaded, the agent reports `/compact` as unavailable; per-turn
//! context-overflow protection is independent (it lives in the agent run loop
//! via [`capabilities_core::budget`]).

mod capability;
mod compact;
mod compactor;
mod maintainer;

use std::sync::Arc;

use capabilities_core::Capability;

pub use capability::CompactionCapability;

/// The name this capability registers under: what its
/// [`capabilities_core::Capability::name`] returns.
pub const ID: &str = "compaction";

/// Build the compaction capability for the registry.
#[must_use]
pub fn register() -> Arc<dyn Capability> {
    Arc::new(CompactionCapability)
}
