//! [`RevertError`] and [`ShellError`]: why a revert or a shell run a frontend
//! asked the bundle for did not happen.

use capabilities_core::WorkingSetError;
use thiserror::Error;

/// Why [`AgentBundle::revert_change`](super::AgentBundle::revert_change)
/// did not put a file back.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum RevertError {
    /// The permission gate refused the write; nothing was written.
    #[error("revert not allowed: {0}")]
    Denied(String),
    /// The gate needs an answer the approval channel did not give; nothing
    /// was written.
    #[error("revert needs an approval that was not given")]
    Deferred,
    /// There was nothing to revert, or the write failed.
    #[error(transparent)]
    Failed(#[from] WorkingSetError),
}

/// Why [`AgentBundle::run_shell`](super::AgentBundle::run_shell) did
/// not run a command.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ShellError {
    /// The permission gate refused the command; nothing ran.
    #[error("the command is not allowed: {0}")]
    Denied(String),
    /// The gate needs an answer the approval channel did not give; nothing
    /// ran.
    #[error("the command needs an approval that was not given")]
    Deferred,
    /// No loaded capability supplies a shell.
    #[error("this agent has no shell backend")]
    NoShell,
}
