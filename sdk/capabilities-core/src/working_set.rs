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
use tokio::sync::mpsc;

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

/// The name a revert goes through the permission gate under: a call named
/// `revert`, so a rule the user keeps for it never covers the model's own
/// writes. No rule can cover it (`SessionRule::for_call`): each revert is
/// asked, since each puts back a different file.
pub const REVERT_CALL: &str = "revert";

/// What a revert would discard that the session's tools did not write: a
/// change made outside the session, such as an editor's.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Outside {
    /// The file differs from what the session last left in it: it changed
    /// after the session's last write.
    pub since_last_write: bool,
    /// The file differed from what the session read when it first wrote it:
    /// the base is the file as read, so the revert drops that change too.
    pub before_first_write: bool,
}

impl Outside {
    /// Whether a revert would discard a change the session did not make.
    #[must_use]
    pub fn any(self) -> bool {
        self.since_last_write || self.before_first_write
    }
}

/// A file as the session first saw it, and as it is now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileSides {
    pub path: String,
    /// The content the session first saw; `None` when the file did not exist.
    pub base: Option<Vec<u8>>,
    /// The content on disk now; `None` when the file does not exist.
    pub current: Option<Vec<u8>>,
    /// What a revert would discard that is not the session's.
    pub outside: Outside,
}

/// A change to the record of one session: the file `path` (as
/// [`ChangedFile::path`] spells it) was written, put back or dropped from the
/// record. `file` is how it differs from its base now, `None` when it no
/// longer does. A frontend that subscribed ([`WorkingSet::subscribe`]) keeps its
/// list from these and asks for the whole list once, to start from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangeEvent {
    pub path: String,
    pub file: Option<ChangedFile>,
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
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoRecord => {
                formatter.write_str("this agent keeps no record of the files its tools wrote")
            }
            Self::NotTracked(path) => write!(formatter, "{path} was not written by this session"),
            Self::Unchanged(path) => {
                write!(formatter, "{path} is the same as the session first saw it")
            }
            Self::BaseUnavailable(path) => {
                write!(formatter, "the original of {path} was too large to keep")
            }
            Self::Io(message) => formatter.write_str(message),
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

    /// A stream of the changes the record of `ctx`'s session goes through
    /// from now on, one per write, revert or dropped path. It ends when the
    /// record does (a session boundary). Nothing is worked out for a record
    /// nobody subscribed to.
    async fn subscribe(&self, ctx: &CapabilityContext) -> mpsc::UnboundedReceiver<ChangeEvent>;
}
