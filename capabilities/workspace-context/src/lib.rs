//! Workspace-context capability — injects live workspace facts into the prompt.
//!
//! Uses the `before_request` lifecycle hook to add a transient block to
//! *this request's* system prompt (never the durable history) with: the current
//! date, working directory, and git branch; the repo's language/ecosystem
//! identity (supplied by the active I/O backend); and the project guide of the
//! session's profile (`AGENTS.md`, `CLAUDE.md`, etc.). Models otherwise have
//! no idea what day it is, where they're working, or what the project IS; this
//! grounds them each turn without baking stale values into the static system
//! prompt.
//!
//! A short guide that points at another markdown file in the workspace root
//! (a `CLAUDE.md` that says "see `GUIDELINES.md`") is followed one hop, and
//! that file is injected after it. Guide text is capped per request by the
//! model's window (`WindowPlan::guide_bytes`: 15% of the window, floor 4 KB;
//! 32 KB when the window is unknown), so a larger model reads more of a long
//! guide. The cap covers the text of the guide, the file it links to and, first,
//! the project config's `instructions` (framed like a guide), truncation marker
//! included.
//!
//! Every fact here is a property of the workspace, so the block is the same for
//! any conversation running in it with the same profile. That is why it rides in
//! the system prompt and not at the end of the last message: a local engine
//! reuses the evaluated start of the last request, and a block that moves to
//! each new last message is evaluated again on every request of every turn.
//!
//! `Open` capability (toggleable). Re-evaluated every request, so the values
//! stay current across a long session.

use std::sync::Arc;

use capabilities_core::Capability;

mod capability;
mod context;
mod state;

pub use capability::WorkspaceContextCapability;

/// Build the workspace-context capability for the registry.
#[must_use]
pub fn register() -> Arc<dyn Capability> {
    Arc::new(WorkspaceContextCapability::default())
}

/// The guide files `profile` injects from `workspace_dirs`, as a frontend
/// names them: the profile's guide, then the file a pointer guide names
/// (`["CLAUDE.md", "GUIDELINES.md"]`); empty when the workspace has none.
#[must_use]
pub fn guide_files(workspace_dirs: &[std::path::PathBuf], profile: config::Profile) -> Vec<String> {
    let project = context::discover_project_context(workspace_dirs, None, profile, None);
    [project.guide, project.linked]
        .into_iter()
        .flatten()
        .map(|guide| guide.file)
        .collect()
}

#[cfg(test)]
mod tests;
