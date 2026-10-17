//! The working set: the files this session's tools wrote.
//!
//! The io capability keeps a per-session record of every file a `write` or an
//! `edit` changed (and every file a revert put back), with the content the
//! session first saw. A frontend asks it, through [`WorkingSet`], what changed
//! (a review pane's Changes tab), what a file looked like before and now, and
//! to put a file back. The record is the session's own: a change made in an
//! editor, or by a `bash` run, is not in it.

use std::fmt;

use async_trait::async_trait;

use crate::CapabilityContext;

/// How a file in the working set differs from the content the session first
/// saw.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangeKind {
    /// The file existed and its content differs.
    Modified,
    /// The file did not exist when the session first saw its path.
    Added,
    /// The file existed and is gone.
    Deleted,
}

impl ChangeKind {
    /// The one letter a change row shows: `M`, `A` or `D`.
    #[must_use]
    pub fn letter(self) -> char {
        match self {
            Self::Modified => 'M',
            Self::Added => 'A',
            Self::Deleted => 'D',
        }
    }

    /// The word a `/status` row uses.
    #[must_use]
    pub fn word(self) -> &'static str {
        match self {
            Self::Modified => "modified",
            Self::Added => "added",
            Self::Deleted => "deleted",
        }
    }
}

/// One file of the working set that differs from its base.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangedFile {
    /// Relative to the primary workspace root when the file is under it,
    /// otherwise absolute. Pass it back to [`WorkingSet::sides`] and
    /// [`WorkingSet::revert`].
    pub path: String,
    pub kind: ChangeKind,
    /// Lines the file has now that the base did not.
    pub added: usize,
    /// Lines the base had that the file no longer does.
    pub removed: usize,
    /// How many writes (tool writes, edits and reverts) the session made.
    pub writes: u32,
}

/// A file as the session first saw it, and as it is now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileSides {
    pub path: String,
    /// The content the session first saw; `None` when the file did not exist.
    pub base: Option<Vec<u8>>,
    /// The content on disk now; `None` when the file does not exist.
    pub current: Option<Vec<u8>>,
}

/// What a revert of one file would do, for the permission gate to judge
/// before anything happens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RevertPlan {
    pub path: String,
    /// The revert removes a file the session created, rather than writing
    /// the base back.
    pub remove: bool,
    /// The text the file gets back (lossy for bytes that are not UTF-8);
    /// empty when `remove`.
    pub content: String,
}

/// Why a working-set query failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkingSetError {
    /// No loaded capability keeps a record of the session's writes.
    NoRecord,
    /// The session's tools never wrote this path.
    NotTracked(String),
    /// The file is the same as its base; there is nothing to revert.
    Unchanged(String),
    /// The base was not kept (the file was too large to hold), so it cannot
    /// be put back.
    BaseUnavailable(String),
    /// The read or the write failed.
    Io(String),
}

impl fmt::Display for WorkingSetError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoRecord => {
                f.write_str("this agent keeps no record of the files its tools wrote")
            }
            Self::NotTracked(path) => write!(f, "{path} was not written by this session"),
            Self::Unchanged(path) => write!(f, "{path} is the same as the session first saw it"),
            Self::BaseUnavailable(path) => {
                write!(f, "the original of {path} was too large to keep")
            }
            Self::Io(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for WorkingSetError {}

/// The io capability's record of one session's writes, as a frontend asks it.
///
/// A revert is a write of the session's: it goes through the same recording
/// as a tool's write. This trait is the io capability's side; a frontend never
/// holds it. It asks the session layer (`AgentOp::WorkingSet`,
/// `AgentOp::FileSides`, `AgentOp::RevertChange`), which runs a revert only
/// after the permission gate allowed it ([`Self::revert_plan`] says what the
/// gate is asked about).
#[async_trait]
pub trait WorkingSet: Send + Sync + 'static {
    /// The files whose content now differs from the base, by path. Files the
    /// session wrote and then put back are not in it.
    async fn changes(&self, ctx: &CapabilityContext) -> Vec<ChangedFile>;

    /// The base and the current content of one tracked file.
    async fn sides(
        &self,
        ctx: &CapabilityContext,
        path: &str,
    ) -> Result<FileSides, WorkingSetError>;

    /// What reverting `path` would write; an error when there is nothing to
    /// revert or the base was not kept.
    async fn revert_plan(
        &self,
        ctx: &CapabilityContext,
        path: &str,
    ) -> Result<RevertPlan, WorkingSetError>;

    /// Put `path` back to the base and record that as a write. This does not
    /// ask: the SDK's `AgentBundle::revert_change` is the one caller, after
    /// the permission gate.
    async fn revert(&self, ctx: &CapabilityContext, path: &str) -> Result<(), WorkingSetError>;
}
