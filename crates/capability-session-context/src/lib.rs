//! Session-context capability — injects live per-turn context into the prompt.
//!
//! Uses the `before_request` lifecycle hook to append a small transient block to
//! *this request's* tail context (never the durable history) with: the current
//! date, working directory, and git branch; the repo's language/ecosystem
//! identity (supplied by the active I/O backend); and the active profile's project
//! guide (`AGENTS.md`, `CLAUDE.md`, etc.). Models otherwise have no idea what
//! day it is, where they're working, or what the project IS; this grounds them
//! each turn without baking stale values into the static system prompt.
//!
//! `Open` capability (toggleable). Re-evaluated every request, so the values
//! stay current across a long session.

use std::sync::Arc;

use capabilities_core::Capability;

mod capability;
mod context;
mod state;

pub use capability::SessionContextCapability;

/// Build the session-context capability for the registry.
#[must_use]
pub fn register() -> Arc<dyn Capability> {
    Arc::new(SessionContextCapability::default())
}

#[cfg(test)]
mod tests;
