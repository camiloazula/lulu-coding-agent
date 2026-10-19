//! Memory capability — the single owner of a session.
//!
//! It owns:
//! - **identity**: minting a session id and holding an exclusive claim on it
//!   until the first transcript is saved;
//! - **the transcript store**: save, list, load, and delete, through a
//!   selectable backend (config key `backend`; `file` keeps transcripts in
//!   the agent's storage, `~/.lulu/sessions` for lulu, through the
//!   `sessions` crate);
//! - **the on-disk layout** of both roots: the transcript and the
//!   workspace-local `<workspace>/.lulu/sessions/<id>/` directory holding
//!   spills, artifacts, and the events journal. Every other crate takes those
//!   paths from the [`SessionMemory`](capabilities_core::SessionMemory)
//!   resource this capability contributes;
//! - **titles**: the name a session list shows, its first message until
//!   `SessionMemory::set_title` names it, kept with the transcript;
//! - **recall**: before every request it re-surfaces the session's spilled
//!   outputs and its observed task state, and it offers the `history_lookup`
//!   tool over the events journal;
//! - **episodes**: `reset_session` drops claims on ids that were never saved.
//!
//! Deleting a session removes both roots. `Mandatory`: a session without an
//! owner is what this crate exists to prevent.

use std::sync::Arc;

mod backend;
mod capability;
#[cfg(test)]
mod golden_schemas;
mod identity;
mod lookup;
mod recall;

pub use backend::file::{FileMemory, WORKSPACE_ORPHAN_MIN_AGE, WORKSPACE_SESSIONS_DIR};
pub use backend::{BackendKind, CONFIG_BACKEND};
pub use capability::{MemoryCapability, CAPABILITY_NAME};
pub use identity::mint_session_id;

/// Build the memory capability with Lulu's defaults: transcripts in
/// `~/.lulu/sessions`. The frontends keep the returned instance to reach the
/// same handle the bundle exposes.
#[must_use]
pub fn register() -> Arc<MemoryCapability> {
    Arc::new(MemoryCapability::in_storage(
        &config::StorageDirs::lulu_home(),
    ))
}

#[cfg(test)]
mod tests;
