//! What a change is compared on: a path's content, its base as the record
//! keeps it, and what was seen of it.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use capabilities_core::workspace_fs;
use capabilities_core::ChangeKind;
use serde::{Deserialize, Serialize};

use crate::format::sha256_hex;
use crate::state::{ReadOutput, SandboxError};

use super::MAX_BASE_BYTES;

/// What a path holds: on disk, or as a base on its way into the record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Content {
    /// The path holds no file.
    Absent,
    Bytes(Arc<Vec<u8>>),
    /// A file was there but its content was not kept (too large, or not a
    /// regular file we could read).
    Unavailable,
}

impl Content {
    pub(crate) fn from_bytes(bytes: Vec<u8>) -> Self {
        if bytes.len() > MAX_BASE_BYTES {
            Self::Unavailable
        } else {
            Self::Bytes(Arc::new(bytes))
        }
    }

    /// What a read before a write found: the file, nothing, or something not
    /// kept.
    pub(crate) fn of_read(read: &Result<ReadOutput, SandboxError>) -> Self {
        match read {
            Ok(ReadOutput::File(bytes)) if bytes.len() <= MAX_BASE_BYTES => {
                Self::Bytes(Arc::new(bytes.clone()))
            }
            Err(SandboxError::NotFound) => Self::Absent,
            Ok(_) | Err(_) => Self::Unavailable,
        }
    }

    /// What `path` holds now, read without following a symlink. The path may
    /// be outside the workspace `roots`: a tracked path is one the session's
    /// own tools wrote, which the permission gate allowed, and a saved line
    /// naming a path outside them is dropped on load (`Store::sound`).
    pub(crate) fn read_now(roots: &[PathBuf], path: &Path) -> Self {
        use std::io::Read as _;

        let resolved = match workspace_fs::resolve_existing_anywhere(roots, Some(path)) {
            Ok(resolved) => resolved.path,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Self::Absent,
            Err(_) => return Self::Unavailable,
        };
        let metadata = match workspace_fs::metadata_nofollow(&resolved, "io") {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Self::Absent,
            Err(_) => return Self::Unavailable,
        };
        if !metadata.is_file() || metadata.len() > MAX_BASE_BYTES as u64 {
            return Self::Unavailable;
        }
        let file = match workspace_fs::open_read_nofollow(&resolved) {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Self::Absent,
            Err(_) => return Self::Unavailable,
        };
        let mut bytes = Vec::new();
        match file.take(MAX_BASE_BYTES as u64 + 1).read_to_end(&mut bytes) {
            Ok(_) => Self::from_bytes(bytes),
            Err(_) => Self::Unavailable,
        }
    }

    pub(super) fn kept_bytes(&self) -> usize {
        match self {
            Self::Bytes(bytes) => bytes.len(),
            Self::Absent | Self::Unavailable => 0,
        }
    }
}

/// A base, as the record keeps it: the content itself is a file named by its
/// digest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum RecordedBase {
    Absent,
    Unavailable,
    Blob { sha: String, len: usize },
}

/// What the session last left at a path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Seen {
    /// A write is under way, or was cut short: it may have changed the file.
    Unknown,
    Absent,
    /// The digest of the content.
    Sha(String),
}

impl Seen {
    /// The state of a path that still holds `base`.
    pub(crate) fn of_base(base: &RecordedBase) -> Self {
        match base {
            RecordedBase::Absent => Self::Absent,
            RecordedBase::Blob { sha, .. } => Self::Sha(sha.clone()),
            RecordedBase::Unavailable => Self::Unknown,
        }
    }

    pub(crate) fn of_bytes(bytes: &[u8]) -> Self {
        Self::Sha(sha256_hex(bytes))
    }
}

/// How `current` differs from `base`, or `None` when it does not.
pub(crate) fn kind_of(base: &Content, current: &Content) -> Option<ChangeKind> {
    match (base, current) {
        (Content::Absent, Content::Absent) => None,
        (Content::Absent, _) => Some(ChangeKind::Added),
        (_, Content::Absent) => Some(ChangeKind::Deleted),
        (Content::Bytes(base), Content::Bytes(current)) if base == current => None,
        _ => Some(ChangeKind::Modified),
    }
}

/// How what the session last left differs from the base, from the record
/// alone.
pub(super) fn recorded_kind(base: &RecordedBase, seen: &Seen) -> Option<ChangeKind> {
    match (base, seen) {
        (RecordedBase::Absent, Seen::Absent) => None,
        (RecordedBase::Absent, _) => Some(ChangeKind::Added),
        (_, Seen::Absent) => Some(ChangeKind::Deleted),
        (RecordedBase::Blob { sha, .. }, Seen::Sha(left)) if sha == left => None,
        _ => Some(ChangeKind::Modified),
    }
}

/// Lines `(added, removed)` going from `base` to `current`. Content that was
/// not kept counts for nothing.
pub(crate) fn line_counts(base: &Content, current: &Content) -> (usize, usize) {
    fn text(content: &Content) -> String {
        match content {
            Content::Bytes(bytes) => String::from_utf8_lossy(bytes).into_owned(),
            Content::Absent | Content::Unavailable => String::new(),
        }
    }
    if matches!(base, Content::Unavailable) || matches!(current, Content::Unavailable) {
        return (0, 0);
    }
    let (old, new) = (text(base), text(current));
    let diff = similar::TextDiff::from_lines(&old, &new);
    diff.iter_all_changes()
        .fold((0, 0), |(added, removed), change| match change.tag() {
            similar::ChangeTag::Insert => (added + 1, removed),
            similar::ChangeTag::Delete => (added, removed + 1),
            similar::ChangeTag::Equal => (added, removed),
        })
}
