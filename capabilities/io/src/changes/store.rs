//! Where a session's record of changes is saved: the index, its lines and
//! the bases beside it.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use capabilities_core::workspace_fs;
use serde::{Deserialize, Serialize};

use crate::format::sha256_hex;

use super::content::{RecordedBase, Seen};
use super::State;
use super::{INDEX_FILE, MAX_BASE_BYTES, MAX_INDEX_BYTES};

/// One line of the index.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub(super) enum Line {
    /// The session is about to write `path` (the first time, with its base).
    Begin {
        path: PathBuf,
        base: Option<RecordedBase>,
        /// See [`Entry::drifted`]; only the first write of a path says it.
        #[serde(default, skip_serializing_if = "is_false")]
        drifted: bool,
    },
    /// The write is over: this is what the path holds. `reverted`: it was a
    /// revert, which puts the base back.
    Settle {
        path: PathBuf,
        seen: Seen,
        #[serde(default, skip_serializing_if = "is_false")]
        reverted: bool,
    },
    /// The first write of `path` failed before it changed anything: the
    /// session never touched it.
    Forget { path: PathBuf },
}

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde's skip_serializing_if passes a reference"
)]
fn is_false(flag: &bool) -> bool {
    !flag
}

/// Where a session's record is saved: a folder under a workspace root.
#[derive(Debug, Clone)]
pub(super) struct Store {
    pub(super) workspace: PathBuf,
    /// Relative to `workspace`.
    pub(super) dir: PathBuf,
    /// The workspace roots a recorded path must lie under.
    pub(super) roots: Vec<PathBuf>,
}

pub(super) fn is_digest(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|byte| byte.is_ascii_hexdigit())
}

impl Store {
    fn blob_relative(&self, sha: &str) -> PathBuf {
        self.dir.join(sha)
    }

    /// Whether `path` is a normalised absolute path under a workspace root.
    fn contains(&self, path: &Path) -> bool {
        path.is_absolute()
            && workspace_fs::normalize_absolute(path) == path
            && self
                .roots
                .iter()
                .any(|root| path.starts_with(workspace_fs::normalize_absolute(root)))
    }

    /// Whether a saved line is well-formed and names a path under the
    /// workspace. The folder is writable by the session's own `write` tool,
    /// so what it holds is not trusted.
    fn sound(&self, line: &Line) -> bool {
        match line {
            Line::Begin { path, base, .. } => {
                self.contains(path)
                    && match base {
                        Some(RecordedBase::Blob { sha, len }) => {
                            is_digest(sha) && *len <= MAX_BASE_BYTES
                        }
                        Some(RecordedBase::Absent | RecordedBase::Unavailable) | None => true,
                    }
            }
            Line::Settle { path, seen, .. } => {
                self.contains(path)
                    && match seen {
                        Seen::Sha(sha) => is_digest(sha),
                        Seen::Unknown | Seen::Absent => true,
                    }
            }
            Line::Forget { path } => self.contains(path),
        }
    }

    /// The record as saved: one line at a time, an unusable line skipped.
    pub(super) fn load(&self) -> State {
        use std::io::Read as _;

        let mut state = State::default();
        let relative = self.dir.join(INDEX_FILE);
        let file = match workspace_fs::open_file_nofollow(&self.workspace, &relative, "io") {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return state,
            Err(error) => {
                tracing::warn!(%error, "the session's change record was unreadable; starting empty");
                return state;
            }
        };
        let mut text = String::new();
        if let Err(error) = file.take(MAX_INDEX_BYTES).read_to_string(&mut text) {
            tracing::warn!(%error, "the session's change record was unreadable; starting empty");
            return State::default();
        }
        let mut skipped = 0_usize;
        for line in text.lines().filter(|line| !line.trim().is_empty()) {
            match serde_json::from_str::<Line>(line) {
                Ok(line) if self.sound(&line) => state.apply(&line),
                Ok(_) | Err(_) => skipped += 1,
            }
        }
        if skipped > 0 {
            tracing::warn!(
                skipped,
                "the session's change record had lines that were not used"
            );
        }
        state
    }

    /// The content saved under `sha`, checked against its digest.
    pub(super) fn read_blob(&self, sha: &str) -> Option<Arc<Vec<u8>>> {
        use std::io::Read as _;

        if !is_digest(sha) {
            return None;
        }
        let file =
            workspace_fs::open_file_nofollow(&self.workspace, &self.blob_relative(sha), "io")
                .ok()?;
        let mut bytes = Vec::new();
        file.take(MAX_BASE_BYTES as u64 + 1)
            .read_to_end(&mut bytes)
            .ok()?;
        (sha256_hex(&bytes) == sha).then(|| Arc::new(bytes))
    }

    /// Save a base (once: its name is its digest), then append `line`.
    pub(super) fn append(&self, blob: Option<(&str, &[u8])>, line: &Line) -> std::io::Result<()> {
        let dir = workspace_fs::ensure_dir_nofollow(&self.workspace, &self.dir, "io")?;
        if let Some((sha, bytes)) = blob {
            let relative = self.blob_relative(sha);
            if std::fs::symlink_metadata(self.workspace.join(&relative)).is_err() {
                workspace_fs::write_workspace_file_atomic_nofollow(
                    &self.workspace,
                    &relative,
                    bytes,
                    "io",
                )?;
            }
        }
        let options = workspace_fs::LockedJsonlOptions {
            lock_file_name: "index.lock",
            // The index is never pruned: it holds the whole record.
            max_bytes: u64::MAX,
            tail_read_bytes: 0,
            keep_lines: usize::MAX,
            lock_timeout: std::time::Duration::from_secs(2),
            retry_interval: std::time::Duration::from_millis(5),
        };
        let json = serde_json::to_string(line)?;
        match workspace_fs::append_jsonl_locked(&dir.join(INDEX_FILE), &json, &options)? {
            workspace_fs::LockedJsonlOutcome::Appended => Ok(()),
            workspace_fs::LockedJsonlOutcome::LockTimeout => {
                Err(std::io::Error::other("the change record's lock was busy"))
            }
        }
    }
}

/// The files a saved session's tools wrote, from its record on disk, without
/// an agent or any file's content: `dir` is the session's `changes` folder
/// (relative to `workspace`, as `SessionLayout::changes` gives it). Paths
/// come back relative to `workspace`, sorted; a file the session put back is
/// still listed, since the record keeps what the session touched. Lines the
/// record does not trust (a path outside the workspace) are skipped, as on a
/// resume. For a frontend's starters (`app.md` §9.16).
#[must_use]
pub fn recorded_paths(workspace: &Path, dir: &Path) -> Vec<PathBuf> {
    let store = Store {
        workspace: workspace.to_path_buf(),
        dir: dir.to_path_buf(),
        roots: vec![workspace.to_path_buf()],
    };
    store
        .load()
        .files
        .into_keys()
        .filter_map(|path| path.strip_prefix(workspace).ok().map(Path::to_path_buf))
        .collect()
}
