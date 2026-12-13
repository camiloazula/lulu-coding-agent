//! Local I/O capability — the OS-backed default backend. It is the local
//! implementation of the `Slot("io")` tool surface: `read`/`write`/`edit`/`bash`
//! (filesystem + shell) plus `text_search` (ripgrep content search), operating
//! on the *local* checkout via the bundled `search` module.
//!
//! Single concept: [`LocalIo`]. It implements
//! [`capabilities_core::Capability`] with `kind = Slot("io")`, so it sits in the
//! slot the user picks via `/capabilities`. A future `capability-io-docker`
//! would be a sibling crate with the same `Slot("io")` — only one of them is
//! loaded per session, which is what guarantees the local file/shell tools here
//! are never exposed when a non-local backend is active.
//!
//! The bundled `search` module (ast-grep + ripgrep over the gitignore-aware walker)
//! also backs the structural code-intelligence tools — `repo_map`/`ast_search` —
//! but those are *advertised* by the sibling `capability-code` crate, which
//! reaches this backend through `CodeIntelligence` (it depends on this crate
//! only in its tests). The search module lives here (the backend) so a
//! non-local backend would supply its own.
//!
//! Internally the capability owns its workspace roots behind an `Arc<Inner>`
//! (see the `state` module), while per-session bash cwd tracking lives in the
//! per-session capability context state (kept by the bundle, keyed by session
//! id) so rebuilding this capability does not reset shell location.

mod capability;
mod changes;
mod format;
#[cfg(test)]
mod golden_schemas;
mod response;
pub mod sandbox;
mod search;
mod shell;
mod state;
mod test_output;
mod tools;
mod working_set;

use std::sync::Arc;

use capabilities_core::Capability;

pub use capability::{LocalIo, LocalIoBuildError};

// Public library surface for the sibling `capability-code` crate: the
// code-intelligence implementations (built on this crate's `search` module) plus
// their typed payloads. `capability-code` advertises the tools; the impl lives
// here with the search module.
pub use changes::recorded_paths;
pub use tools::ast_search::{run_ast_search, AstSearchData};
pub use tools::detect_languages::{
    project_language_summary, run_detect_languages, EcosystemMarker, LanguageStat, LanguagesData,
};
pub use tools::repo_map::{run_repo_map, RepoMapData};

/// The name this capability registers under: what its
/// [`capabilities_core::Capability::name`] returns.
/// The sandbox's settings are saved under the same name.
pub const ID: &str = capabilities_core::sandbox::CAPABILITY;

/// Build the io capability for the registry, on the process's folder.
#[must_use]
pub fn register() -> Arc<dyn Capability> {
    Arc::new(LocalIo::new())
}
