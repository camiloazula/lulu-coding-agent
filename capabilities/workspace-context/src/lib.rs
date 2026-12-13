//! Workspace-context capability — injects live workspace facts into the prompt.
//!
//! Uses the `before_request` lifecycle hook to add a transient block to
//! *this request's* system prompt (never the durable history) with: the current
//! date, working directory, and git branch; the repo's language/ecosystem
//! identity (supplied by the active I/O backend); and the name of the root
//! guide of each folder whose guides count (`AGENTS.md`, `CLAUDE.md`). Models
//! otherwise have no idea what day it is, where they're working, or what the
//! project IS; this grounds them each turn without baking stale values into
//! the static system prompt.
//!
//! The guides are named, not injected: one line per folder says which file the
//! profile reads (`AGENTS.md` or `CLAUDE.md`) and that it holds the
//! architecture and conventions, and the model `read`s it when it needs it.
//! One more line, the same for every workspace of a profile, says that
//! subfolders may have their own. The project config's `instructions` are still
//! injected, framed as untrusted workspace content and capped by the model's
//! window (`WindowPlan::guide_bytes`: 15% of the window, floor 4 KB; 32 KB when
//! the window is unknown), truncation marker included.
//!
//! Whose guides count is the project's `guides:` setting (`config::GuideScope`,
//! `docs/design/projects.md`): the primary folder's alone, or with `all` each
//! source folder's and each nested repository's too. A folder with no guide
//! of the profile's convention but one of the other's names that one, unless
//! `guide_fallback` is off; a guide that is a link to another file of the same
//! folder is that file (`guides.rs`).
//!
//! Every fact here is a property of the workspace, so the block is the same for
//! any conversation running in it with the same profile. That is why it rides in
//! the system prompt and not at the end of the last message: a local engine
//! reuses the evaluated start of the last request, and a block that moves to
//! each new last message is evaluated again on every request of every turn.
//! The block names only roots, found when the capability is configured, with
//! no walk of the tree, so it does not change when a guide below one is added
//! or removed.
//!
//! A `write` or `edit` is refused until the model has `read` the root guide of
//! the file's folder and the nearest guide above the file, looked for when the
//! file is changed (`guard.rs`); the refusal names the files, never their text.
//!
//! `Open` capability (toggleable). Re-evaluated every request, so the values
//! stay current across a long session.

use std::sync::Arc;

use capabilities_core::Capability;

mod capability;
mod context;
mod guard;
mod guides;
mod state;

pub use capability::WorkspaceContextCapability;
pub use context::{branch_of, git_branch};
pub use guides::{guide_fallback, guide_files};

/// The name this capability registers under: what its
/// [`capabilities_core::Capability::name`] returns.
pub const ID: &str = "workspace-context";

/// Build the workspace-context capability for the registry.
#[must_use]
pub fn register() -> Arc<dyn Capability> {
    Arc::new(WorkspaceContextCapability::default())
}

#[cfg(test)]
mod tests;
