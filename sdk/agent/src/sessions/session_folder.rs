//! Where a saved session runs: the folder it was saved in
//! (`docs/design/sessions.md`, "A saved session runs where it was saved").
//!
//! A session's `cwd` ([`capabilities_core::SessionMeta::cwd`]) is the folder
//! its agent worked in, a worktree's included. Opening the session again runs
//! it there: its tools, shell, project, project config, guide files and
//! sandbox are that folder's, whatever folder the frontend was started in.
//! The rule and its words are decided here once, for every frontend:
//!
//! - one that starts on a saved session (`lulu --session <id>`) moves to its
//!   folder before anything reads the working directory ([`start`]);
//! - one whose agent already works in a folder (the TUI's `/resume`) loads a
//!   session saved there and refuses one saved elsewhere, naming where it runs
//!   ([`load_here`]).
//!
//! The desktop app starts each saved session's agent in its folder already.
//! A folder that is gone is refused, never replaced by another: the session's
//! files and history are about that folder. A session that recorded no folder
//! (an empty or relative `cwd`) runs where it is opened, and is said.

use std::path::{Path, PathBuf};

/// Where the folder a session was saved in is now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SavedFolder {
    /// The folder it was saved in, a folder on this machine.
    There(PathBuf),
    /// The folder it was saved in, which is not there any more (moved,
    /// deleted, a worktree removed, a disk not mounted).
    Gone(PathBuf),
    /// It recorded no folder: an empty `cwd` (a log whose records name none)
    /// or a relative one (a save whose working directory was unknown).
    Unrecorded,
}

/// What the saved `cwd` of a session names now.
#[must_use]
pub fn saved_folder(cwd: &str) -> SavedFolder {
    let folder = PathBuf::from(cwd);
    if cwd.is_empty() || !folder.is_absolute() {
        SavedFolder::Unrecorded
    } else if folder.is_dir() {
        SavedFolder::There(folder)
    } else {
        SavedFolder::Gone(folder)
    }
}

/// Where a frontend that starts on a saved session runs it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Start {
    /// The folder the session runs in: its own, or `here` when it recorded
    /// none.
    pub folder: PathBuf,
    /// What to say once at start: that the session runs in its own folder,
    /// not the one the frontend was started in, or that it recorded none.
    /// `None` when it runs where the frontend started.
    pub notice: Option<String>,
}

/// Where the saved session `id`, saved in `cwd`, runs when a frontend started
/// in `here` opens it: in its own folder, said when that is not `here`; in
/// `here` when it recorded none, said; refused, in words that name the
/// folder, when its folder is gone.
pub fn start(id: &str, cwd: &str, here: &Path) -> Result<Start, String> {
    match saved_folder(cwd) {
        SavedFolder::There(folder) => {
            let notice = (!crate::sessions::worktree::same_folder(&folder, here))
                .then(|| runs_in(id, &folder));
            Ok(Start { folder, notice })
        }
        SavedFolder::Gone(folder) => Err(gone(id, &folder)),
        SavedFolder::Unrecorded => Ok(Start {
            folder: here.to_path_buf(),
            notice: Some(unrecorded(id, here)),
        }),
    }
}

/// Whether an agent working in `here` may load the saved session `id`, saved
/// in `cwd`: `Ok(None)` when it was saved in `here`; `Ok(Some(notice))` when it
/// recorded no folder, so it runs in `here`, said; an error naming its folder
/// when it was saved anywhere else (a worktree of `here` included), or its
/// folder is gone. An agent cannot move to another folder, so a session saved
/// elsewhere is opened there (`lulu --session <id>`), never here.
pub fn load_here(id: &str, cwd: &str, here: &Path) -> Result<Option<String>, String> {
    match saved_folder(cwd) {
        SavedFolder::There(folder) if crate::sessions::worktree::same_folder(&folder, here) => {
            Ok(None)
        }
        SavedFolder::There(folder) => Err(elsewhere(id, &folder, here)),
        SavedFolder::Gone(folder) => Err(gone(id, &folder)),
        SavedFolder::Unrecorded => Ok(Some(unrecorded(id, here))),
    }
}

/// The notice when a session runs in its own folder, not the one lulu was
/// started in.
fn runs_in(id: &str, folder: &Path) -> String {
    format!(
        "Session {id} runs in {}, the folder it was saved in.",
        folder.display()
    )
}

/// The refusal when the folder a session was saved in is gone.
fn gone(id: &str, folder: &Path) -> String {
    format!(
        "Session {id} was saved in {}, which is not there any more; a saved session runs only \
         in the folder it was saved in.",
        folder.display()
    )
}

/// The refusal when an agent working in `here` is asked to load a session
/// saved in another folder.
fn elsewhere(id: &str, folder: &Path, here: &Path) -> String {
    format!(
        "Session {id} was saved in {} and runs there, not in {}. Open it with lulu --session \
         {id}.",
        folder.display(),
        here.display()
    )
}

/// The notice when a session recorded no folder, so it runs in `here`.
fn unrecorded(id: &str, here: &Path) -> String {
    format!(
        "Session {id} has no saved folder; it runs here, in {}.",
        here.display()
    )
}

#[cfg(test)]
mod tests;
