//! Workspace-dirs shared state.
//!
//! The permission gateway, the engine's `@file` expansion, and path
//! resolution in capability tools all need the active workspace roots.
//! They live here (rather than in `permissions` or `capability-io`)
//! so every reader can reach them without a dep cycle.
//!
//! Single writer: `agent::build_agent` installs the dirs after capability
//! discovery, taking them from whichever loaded capability reports
//! [`crate::Capability::workspace_dirs`] (the active sandbox backend).
//! Capability constructors must NOT write this themselves — construction
//! happens on every discovery pass (including the side-effect-free
//! `/capabilities` listing), and a constructor-side write reintroduces
//! registration-order coupling.
//!
//! Last write wins, so a bundle rebuild (`/model`, config reload) with a
//! different workspace simply re-installs.

use std::path::PathBuf;
use std::sync::{PoisonError, RwLock};

static WORKSPACE_DIRS: RwLock<Vec<PathBuf>> = RwLock::new(Vec::new());

/// Install the workspace directories. Called by `build_agent` once
/// capability discovery has produced the active sandbox backend.
pub fn set_workspace_dirs(dirs: Vec<PathBuf>) {
    *WORKSPACE_DIRS
        .write()
        .unwrap_or_else(PoisonError::into_inner) = dirs;
}

/// Read the workspace directories. Returns an empty vector when no
/// sandbox capability has been installed yet.
pub fn workspace_dirs() -> Vec<PathBuf> {
    WORKSPACE_DIRS
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
}
