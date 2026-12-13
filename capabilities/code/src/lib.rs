//! `capability-code` — structural code intelligence: `repo_map` (a workspace
//! symbol overview), `detect_languages` (repo language/ecosystem identity), and
//! `ast_search` (ast-grep structural search).
//!
//! This is the *tool surface* (the toggleable capability the user sees in
//! `/capabilities`). The active I/O capability supplies the implementation
//! through [`capabilities_core::CodeIntelligence`], so local, container, and
//! remote backends can each analyze the files they actually own without this
//! crate depending on a concrete backend.
//!
//! All three tools are `read_only` (no mutation → no approval prompt) and use
//! the active I/O backend injected through `CapabilityResources`.
//!
//! Only `repo_map` is advertised with its schema every request: it opens most
//! sessions, and its map now folds to one row per directory when it would not
//! fit the result budget. `detect_languages` and `ast_search` are `deferred`.
//! A deferred tool is not invisible: the tool-search note names it with a
//! one-liner every request, and a call by name loads it; what it costs is the
//! schema, until first use. `detect_languages` takes nothing a model has to
//! guess, and the workspace context already puts the repo's languages in every
//! request, so advertised it only earned a reflex call at the start of a turn
//! (ten of ten calls on record were step one) and a language percentage in
//! the answer. `ast_search` has the heaviest schema and is a specialist a weak
//! model misuses (`text_search` covers the common need), so it is loaded on
//! demand by stronger models that do reach for `search_tools`.

mod capability;
#[cfg(test)]
mod golden_schemas;
mod tools;

use std::sync::Arc;

use capabilities_core::Capability;

pub use capability::CodeCapability;

/// The name this capability registers under: what its
/// [`capabilities_core::Capability::name`] returns.
pub const ID: &str = "code";

#[must_use]
pub fn register() -> Arc<dyn Capability> {
    Arc::new(CodeCapability::default())
}

#[cfg(test)]
mod tests;
