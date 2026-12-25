//! Redaction capability — the controls around the `redaction` engine.
//!
//! The engine (the guard-backed scrub, `scrub_text`, the request-boundary scrub and
//! `RedactingModel`) lives in the `redaction` SDK library, which the run loop
//! calls directly: every request is scrubbed whether or not this capability
//! is registered. What stays here is what a client chooses:
//!
//! - the config (`entropy`, `phone`), seeded into the engine at boot;
//! - the `after_tool` hook, which scrubs a tool result before it enters
//!   context and history, and notes in the result that something was hidden
//!   (registered before `grounding`, so grounding reads the scrubbed text).

mod capability;

use std::sync::Arc;

use capabilities_core::Capability;

pub use capability::{configure_from, RedactionCapability};

/// The name this capability registers under: what its
/// [`capabilities_core::Capability::name`] returns.
pub const ID: &str = "redaction";

/// Build the redaction capability for the registry.
#[must_use]
pub fn register() -> Arc<dyn Capability> {
    Arc::new(RedactionCapability {})
}

#[cfg(test)]
mod tests;
