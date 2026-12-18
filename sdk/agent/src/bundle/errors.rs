//! [`RevertError`], [`ShellError`], [`SlashError`], [`SessionSettingError`]
//! and [`CompactError`]: why a revert, a shell run, a slash command, a live
//! setting or a compaction a frontend asked for did not happen.

use capabilities_core::WorkingSetError;
use thiserror::Error;

use crate::sessions::SessionOpError;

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

/// Why a slash command run headless ([`crate::Agent`]'s `Slash` op) or
/// through [`AgentBundle::run_slash`](super::AgentBundle::run_slash) did not
/// run. The words are what the frontend shows.
#[derive(Debug, Error)]
pub enum SlashError {
    /// No capability owns the verb.
    #[error("Unknown command: /{verb}")]
    Unknown { verb: String },
    /// The owning capability panicked handling it (caught and logged).
    #[error("Capability '{capability}' failed handling /{command}")]
    Panicked { capability: String, command: String },
    /// The owning capability answered that it did not handle it.
    #[error("Capability '{capability}' did not handle /{command}")]
    Unhandled { capability: String, command: String },
    /// `/compact` with no compaction capability loaded.
    #[error("Compaction is unavailable (no compaction capability is loaded).")]
    CompactionUnavailable,
    /// `/compact` ran and its pass failed, in the words the compaction
    /// capability (or the missing session memory) gave.
    #[error("{reason}")]
    CompactionFailed { reason: String },
    /// `/compact` was cancelled, or the agent shut down under it.
    #[error("Compaction was interrupted.")]
    CompactionInterrupted,
    /// The command waited behind work in flight when a new session began; it
    /// did not run.
    #[error("/{command} did not run: a new conversation started.")]
    Dropped { command: String },
    /// `/clear` could not clear the saved conversation.
    #[error(transparent)]
    Clear(SessionOpError),
}

/// Why [`AgentBundle::set_session_setting`](super::AgentBundle::set_session_setting)
/// did not set a live setting. The words are what the frontend shows.
#[derive(Debug, Error)]
pub enum SessionSettingError {
    /// No capability declares the setting; `known` are those that are.
    #[error("unknown setting `{name}`; known settings: {}", known_settings(.known))]
    Unknown {
        name: String,
        known: Vec<&'static str>,
    },
    /// Thinking cannot be turned off: the engine's profile records no off
    /// switch.
    #[error("{}", crate::present::THINKING_UNSUPPORTED)]
    ThinkingUnsupported,
    /// The value is not one of the setting's.
    #[error("`{value}` is not a value of `{name}`; use one of: {}", .values.join(", "))]
    Value {
        value: String,
        name: String,
        values: Vec<&'static str>,
    },
}

/// The settings [`SessionSettingError::Unknown`] lists: `none` when there
/// are none.
fn known_settings(known: &[&str]) -> String {
    if known.is_empty() {
        "none".to_string()
    } else {
        known.join(", ")
    }
}

/// Why the agent's `Compact` op did not compact a session. The words are
/// the op's own, not `/compact`'s ([`SlashError`]).
#[derive(Debug, Error)]
pub enum CompactError {
    /// The op was cancelled before the pass ended.
    #[error("compaction cancelled")]
    Cancelled,
    /// No compaction capability is loaded.
    #[error("compaction is unavailable: no compaction capability is loaded")]
    Unavailable,
    /// The pass failed, in the words the compaction capability (or the
    /// missing session memory) gave.
    #[error("{reason}")]
    Failed { reason: String },
}
