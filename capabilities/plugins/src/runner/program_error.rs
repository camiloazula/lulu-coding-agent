//! Why a hook's program is not started.

use std::ffi::OsString;

/// Why a hook's program is not started: `command[0]` names none lulu starts,
/// or its data folder cannot be made. The hook fails safe, and the debug log
/// says why.
#[derive(Debug, thiserror::Error)]
pub(super) enum ProgramError {
    #[error("the data folder cannot be made: {error}")]
    DataFolder { error: std::io::Error },
    #[error("the command is empty")]
    Empty,
    #[error("{program} leaves the plugin folder")]
    LeavesFolder { program: String },
    #[error("the plugin folder is unreadable: {error}")]
    FolderUnreadable { error: std::io::Error },
    #[error("{program} cannot be resolved: {error}")]
    Unresolved {
        program: String,
        error: std::io::Error,
    },
    #[error("{program} resolves outside the plugin folder")]
    ResolvesOutside { program: String },
    /// The sandbox's launcher takes the program's path as text.
    #[error("{} is not UTF-8", .program.to_string_lossy())]
    NotUtf8 { program: OsString },
}
