//! Workspace-context capability — injects live workspace facts into the prompt.
//!
//! Uses the `before_request` lifecycle hook to add a transient block to
//! *this request's* system prompt (never the durable history) with: the current
//! date, working directory, and git branch; the repo's language/ecosystem
//! identity (supplied by the active I/O backend); and the name of the project
//! guide of the session's profile (`AGENTS.md`, `CLAUDE.md`). Models otherwise have
//! no idea what day it is, where they're working, or what the project IS; this
//! grounds them each turn without baking stale values into the static system
//! prompt.
//!
//! The project guide is named, not injected: one line says which file the
//! profile reads (`AGENTS.md` or `CLAUDE.md`) and that it holds the
//! architecture and conventions, and the model `read`s it when it needs it. The
//! project config's `instructions` are still injected, framed as untrusted
//! workspace content and capped by the model's window
//! (`WindowPlan::guide_bytes`: 15% of the window, floor 4 KB; 32 KB when the
//! window is unknown), truncation marker included.
//!
//! Every fact here is a property of the workspace, so the block is the same for
//! any conversation running in it with the same profile. That is why it rides in
//! the system prompt and not at the end of the last message: a local engine
//! reuses the evaluated start of the last request, and a block that moves to
//! each new last message is evaluated again on every request of every turn.
//!
//! The first `write` or `edit` of a session is refused until the model has
//! `read` the guide (`guard.rs`); the refusal names the file, never its text.
//!
//! `Open` capability (toggleable). Re-evaluated every request, so the values
//! stay current across a long session.

use std::sync::Arc;

use capabilities_core::Capability;

mod capability;
mod context;
mod guard;
mod state;

pub use capability::WorkspaceContextCapability;
pub use context::{branch_of, git_branch};

/// Build the workspace-context capability for the registry.
#[must_use]
pub fn register() -> Arc<dyn Capability> {
    Arc::new(WorkspaceContextCapability::default())
}

/// The guide file `profile` names from `workspace_dirs`, as a frontend shows
/// it (`["CLAUDE.md"]`); empty when the workspace has none.
#[must_use]
pub fn guide_files(workspace_dirs: &[std::path::PathBuf], profile: config::Profile) -> Vec<String> {
    let project = context::discover_project_context(workspace_dirs, profile, None);
    project.guide.into_iter().map(|guide| guide.file).collect()
}

#[cfg(test)]
mod tests;
