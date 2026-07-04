//! Compaction capability — session-history compaction, as a capability.
//!
//! It contributes a [`capabilities_core::Compactor`] (the LLM-summary strategy
//! with a mechanical fallback) via the [`Capability::compactor`] typed-resource
//! contributor — exactly parallel to `workspace_dirs`. The engine installs the
//! first `Some` it finds and drives it from the `/compact` op, supplying the
//! current model per call. If no compaction capability is loaded, the engine
//! reports `/compact` as unavailable; per-turn context-overflow protection is
//! independent (it lives in the agent run loop via
//! [`capabilities_core::budget`]).

mod compact;
mod compactor;

pub use compactor::LlmSummaryCompactor;

use std::sync::Arc;

use async_trait::async_trait;
use capabilities_core::{Capability, Compactor};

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

    /// Contribute the LLM-summary compaction strategy. The engine installs the
    /// first capability that returns `Some`.
    fn compactor(&self) -> Option<Arc<dyn Compactor>> {
        Some(Arc::new(LlmSummaryCompactor))
    }
}

/// Build the compaction capability for the registry.
#[must_use]
pub fn register() -> Arc<dyn Capability> {
    Arc::new(CompactionCapability)
}
