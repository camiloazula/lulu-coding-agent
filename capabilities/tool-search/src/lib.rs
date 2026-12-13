//! `capability-tool-search` — deferred-tool loading.
//!
//! A small core toolset (`read`/`write`/`edit`/`bash`/`text_search` + this
//! crate's own `search_tools`) is advertised every request. Every other tool is
//! marked `deferred` (via `#[tool(... deferred)]` → [`model::ToolDef::deferred`])
//! and withheld, so the tool block the model sees — and pays tokens for — stays
//! small as the tool count grows (MCP, niche tools).
//!
//! This capability does two things, both in
//! [`RequestHooks::before_request`](capabilities_core::RequestHooks::before_request):
//! it **filters** the per-request tool list down to the non-deferred tools plus
//! any the model has activated, and appends a short **discovery note** naming
//! the still-hidden tools (name and one-liner only) so the model knows they
//! exist — a deferred tool it can't see is one it never loads.
//!
//! It also contributes the always-on **`search_tools`** meta-tool: given a
//! query it matches the hidden tools and ACTIVATES the best few matches, so the
//! next request advertises their full schema and the model can call them; the
//! other matches are named in its answer
//! ([`find`](crate::tools::tool_search::find) is the matching). A query with
//! no word to match (empty, missing, or only words under three characters) or
//! one that matches nothing loads nothing: every tool loaded stays in every
//! later request, so the cheapest call must not be the one that loads the most.
//! It names the tools that can be loaded instead.
//!
//! A model that skips `search_tools` and calls a hidden tool by name still gets
//! its result, and the call loads the tool
//! ([`ToolResultHooks::after_tool`](capabilities_core::ToolResultHooks::after_tool)).
//! A tool marked [`ToolDef::unlisted`](model::ToolDef::unlisted) (a capability
//! with nothing configured) is left out of the note and out of every worded
//! search; its exact name still loads it, and so does a call by name.
//!
//! Deferred ≠ unregistered: every tool's handler stays registered and
//! dispatchable. Deferral controls only *advertisement*; activation lives in the
//! per-session state the bundle keys by session id, so loading tools in one
//! conversation cannot leak into another.

mod capability;
mod state;
mod tools;

use std::sync::Arc;

use capabilities_core::Capability;

pub use capability::ToolSearchCapability;
pub use tools::tool_search::short_desc;

/// The name this capability registers under: what its
/// [`capabilities_core::Capability::name`] returns.
pub const ID: &str = "tool-search";

#[must_use]
pub fn register() -> Arc<dyn Capability> {
    Arc::new(ToolSearchCapability)
}

#[cfg(test)]
mod golden_schemas;
