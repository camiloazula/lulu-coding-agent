//! Why a session could not be reserved, opened, cleared or run in a folder,
//! and why `/title` did not name it. Each sentence is what a frontend shows;
//! the ones `present` writes are written there still.

use std::path::PathBuf;

use capabilities_core::MemoryError;

use crate::present;

/// Why the agent could not reserve, open or clear a session, or a frontend
/// may not run a saved one where it is.
#[derive(Debug, thiserror::Error)]
pub enum SessionOpError {
    /// No memory capability is loaded.
    #[error("session memory is unavailable: no memory capability is loaded")]
    NoMemory,
    /// The memory capability could not reserve an id, in its words.
    #[error(transparent)]
    Reserve(MemoryError),
    /// The memory capability could not read the session or take its writer
    /// lock: another lulu holds it, or the store's words.
    #[error("{}", present::memory_failure(.0))]
    Open(MemoryError),
    /// The session was archived and the memory capability could not take it
    /// back out, in the words [`restore`](super::restore) says it in.
    #[error("{}", present::session_archive_failed(false, &.error.to_string()))]
    Restore { error: MemoryError },
    /// Another lulu process holds the session: it is not cleared here.
    #[error("{}", present::session_open_elsewhere())]
    ClearBusy,
    /// The memory capability could not delete the session, in its words.
    #[error("Could not clear the saved conversation: {error}")]
    Clear { error: MemoryError },
    /// The folder the session was saved in is gone.
    #[error(
        "Session {id} was saved in {}, which is not there any more; a saved session runs only \
         in the folder it was saved in.",
        .folder.display()
    )]
    FolderGone { id: String, folder: PathBuf },
    /// The session was saved in another folder than the agent works in.
    #[error(
        "Session {id} was saved in {} and runs there, not in {}. Open it with lulu --session \
         {id}.",
        .folder.display(),
        .here.display()
    )]
    Elsewhere {
        id: String,
        folder: PathBuf,
        here: PathBuf,
    },
}

/// Why `/title` did not name the session.
#[derive(Debug, thiserror::Error)]
pub enum TitleError {
    /// No words, or words with nothing in them.
    #[error("{}", present::TITLE_USAGE)]
    Usage,
    /// No session is saved yet to name.
    #[error("{}", present::TITLE_NOTHING_SAVED)]
    NothingSaved,
    /// The memory capability could not name it, in its words.
    #[error("{}", present::title_failed(&.error.to_string()))]
    Failed { error: MemoryError },
}
