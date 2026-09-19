//! Compaction capability — session-history compaction, as a capability.
//!
//! It contributes a [`capabilities_core::HistoryMaintainer`] (the LLM-summary
//! strategy with a mechanical fallback, plus the trigger/acceptance policy) via
//! the [`Capability::history_maintainer`] typed-resource contributor — exactly
//! parallel to `workspace_dirs`. Bundle assembly enforces a single contributor,
//! and the engine drives it at safe lifecycle points (manual `/compact`, after
//! a settled turn), supplying the current model per call. All compaction policy —
//! *whether* to compact, *whether* the result is acceptable, and the failure
//! wording — lives in the `maintainer` module's `CompactionMaintainer`, not the
//! engine. If no compaction capability is loaded, the engine reports `/compact`
//! as unavailable; per-turn context-overflow protection is independent (it
//! lives in the agent run loop via [`capabilities_core::budget`]).

mod compact;
mod compactor;
mod maintainer;

use std::sync::Arc;

use async_trait::async_trait;
use capabilities_core::{Capability, HistoryMaintainer};

use crate::maintainer::CompactionMaintainer;

/// The session-compaction capability.
pub struct CompactionCapability;

#[async_trait]
impl Capability for CompactionCapability {
    fn name(&self) -> &'static str {
        "compaction"
    }

    fn description(&self) -> &'static str {
        "Conversation compaction."
    }

    /// Contribute the history-maintenance strategy. Bundle assembly validates
    /// and snapshots this singleton; the engine drives it at safe lifecycle
    /// points, while all compaction policy lives in the maintainer.
    fn history_maintainer(&self) -> Option<Arc<dyn HistoryMaintainer>> {
        Some(Arc::new(CompactionMaintainer))
    }
}

/// Build the compaction capability for the registry.
#[must_use]
pub fn register() -> Arc<dyn Capability> {
    Arc::new(CompactionCapability)
}
