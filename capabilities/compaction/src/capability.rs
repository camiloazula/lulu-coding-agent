//! The compaction capability: its type and `impl Capability`, which offers the history
//! maintainer.

use std::sync::Arc;

use capabilities_core::{Capability, HistoryMaintainer, Provided};

use crate::maintainer::CompactionMaintainer;
use crate::ID;

/// The session-compaction capability.
pub struct CompactionCapability;

impl Capability for CompactionCapability {
    fn name(&self) -> &'static str {
        ID
    }

    fn description(&self) -> &'static str {
        "Summarises older turns near the context limit"
    }

    fn group(&self) -> capabilities_core::CapabilityGroup {
        capabilities_core::CapabilityGroup::Context
    }

    /// Contribute the history-maintenance strategy. Bundle assembly validates
    /// and snapshots this singleton; the agent triggers it at safe lifecycle
    /// points, while all compaction policy and the store rewrite live in the
    /// maintainer.
    fn provide(&self, out: &mut Provided) {
        out.provide::<dyn HistoryMaintainer>(Arc::new(CompactionMaintainer));
    }
}
