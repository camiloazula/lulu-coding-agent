//! The record of the files this session's tools wrote.
//!
//! One [`ChangeRecord`] per session, kept in the session's `SessionState`
//! (never a process static) and saved beside the session's transcript, so
//! `/resume` brings the working set back and compaction, which rewrites only
//! the transcript, never touches it.
//!
//! What it holds, per path a tool changed: the content the session first saw
//! (its **base**: what the first `read` returned, else what was on disk just
//! before the first write) and how many writes the session made. What a file
//! looks like now is never kept: it is read from disk when asked, so a diff
//! and a revert are against the truth.
//!
//! Not tracked: a `bash` run that writes files (the shell is opaque), and a
//! change made outside the session's tools, such as an editor's.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use capabilities_core::{CapabilityContext, ChangeKind};
use serde::{Deserialize, Serialize};

use crate::state::{ReadOutput, SandboxError, STATE_OWNER};

const RECORD_KEY: &str = "changes";

/// Largest file whose content is kept as a base. A bigger file is still in
/// the record, with no base: it is listed, but it can be neither diffed nor
/// put back.
pub(crate) const MAX_BASE_BYTES: usize = 4 * 1024 * 1024;

/// Most base bytes the record holds (and saves) in all.
const MAX_KEPT_BYTES: usize = 64 * 1024 * 1024;

/// Most bytes of files that were read and not yet written the record holds
/// as candidate bases.
const MAX_SEEN_BYTES: usize = 16 * 1024 * 1024;

const FORMAT_VERSION: u32 = 1;

/// What a path holds: on disk, or as a base.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Content {
    /// The path holds no file.
    Absent,
    Bytes(#[serde(with = "base64_bytes")] Arc<Vec<u8>>),
    /// A file was there but its content was not kept (too large, or not a
    /// regular file we could read).
    Unavailable,
}

mod base64_bytes {
    use std::sync::Arc;

    use base64::Engine as _;
    use serde::{Deserialize, Deserializer, Serializer};

    pub(super) fn serialize<S: Serializer>(
        bytes: &Arc<Vec<u8>>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&base64::engine::general_purpose::STANDARD.encode(bytes.as_ref()))
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Arc<Vec<u8>>, D::Error> {
        let text = String::deserialize(deserializer)?;
        base64::engine::general_purpose::STANDARD
            .decode(text)
            .map(Arc::new)
            .map_err(serde::de::Error::custom)
    }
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

    /// What `path` holds now, read without following a symlink.
    pub(crate) fn read_now(path: &Path) -> Self {
        use std::io::Read as _;

        let metadata = match capabilities_core::workspace_fs::metadata_nofollow(path, "io") {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Self::Absent,
            Err(_) => return Self::Unavailable,
        };
        if !metadata.is_file() || metadata.len() > MAX_BASE_BYTES as u64 {
            return Self::Unavailable;
        }
        let file =
            match capabilities_core::workspace_fs::open_nofollow(path, true, false, false, false) {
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

    fn kept_bytes(&self) -> usize {
        match self {
            Self::Bytes(bytes) => bytes.len(),
            Self::Absent | Self::Unavailable => 0,
        }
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

/// One path of the record.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Entry {
    base: Content,
    writes: u32,
}

/// A path of the record, as a query returns it.
#[derive(Debug, Clone)]
pub(crate) struct Tracked {
    pub(crate) path: PathBuf,
    pub(crate) base: Content,
    pub(crate) writes: u32,
}

#[derive(Default)]
struct State {
    files: BTreeMap<PathBuf, Entry>,
    /// Files a `read` returned and no tool has written yet: the base a first
    /// write takes, so the base is what the session saw, not what a later
    /// outside change left.
    seen: HashMap<PathBuf, Arc<Vec<u8>>>,
    seen_bytes: usize,
}

impl State {
    fn kept_bytes(&self) -> usize {
        self.files
            .values()
            .map(|entry| entry.base.kept_bytes())
            .sum()
    }
}

#[derive(Serialize, Deserialize)]
struct Saved {
    version: u32,
    files: Vec<SavedFile>,
}

#[derive(Serialize, Deserialize)]
struct SavedFile {
    path: PathBuf,
    base: Content,
    writes: u32,
}

/// Where a session's record is saved: a workspace root and a path under it.
#[derive(Debug)]
struct Store {
    workspace: PathBuf,
    relative: PathBuf,
}

impl Store {
    fn load(&self) -> State {
        let path = self.workspace.join(&self.relative);
        let text = match capabilities_core::workspace_fs::read_to_string_nofollow(&path, "io") {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return State::default(),
            Err(error) => {
                tracing::warn!(%error, path = %path.display(), "the session's change record was unreadable; starting empty");
                return State::default();
            }
        };
        match serde_json::from_str::<Saved>(&text) {
            Ok(saved) if saved.version == FORMAT_VERSION => State {
                files: saved
                    .files
                    .into_iter()
                    .map(|file| {
                        (
                            file.path,
                            Entry {
                                base: file.base,
                                writes: file.writes,
                            },
                        )
                    })
                    .collect(),
                ..State::default()
            },
            Ok(saved) => {
                tracing::warn!(
                    version = saved.version,
                    "the session's change record has an unknown version; starting empty"
                );
                State::default()
            }
            Err(error) => {
                tracing::warn!(%error, path = %path.display(), "the session's change record did not parse; starting empty");
                State::default()
            }
        }
    }

    fn save(&self, json: &[u8]) -> std::io::Result<()> {
        capabilities_core::workspace_fs::write_workspace_file_atomic_nofollow(
            &self.workspace,
            &self.relative,
            json,
            "io",
        )
    }
}

/// The session's record. See the module docs.
#[derive(Default)]
pub(crate) struct ChangeRecord {
    state: Mutex<State>,
    store: Option<Store>,
    /// Saves go one at a time, in the order the writes happened.
    saving: tokio::sync::Mutex<()>,
}

impl ChangeRecord {
    /// The record of `ctx`'s session, loaded from the session's saved copy
    /// the first time it is asked for.
    pub(crate) fn of(ctx: &CapabilityContext) -> Arc<Self> {
        ctx.session_state
            .get_or_insert_with(STATE_OWNER, RECORD_KEY, || {
                let store = ctx.session_layout().and_then(|layout| {
                    Some(Store {
                        workspace: ctx.workspace_dirs.first()?.clone(),
                        relative: layout.changes,
                    })
                });
                Self::open(store)
            })
    }

    fn open(store: Option<Store>) -> Self {
        let state = store.as_ref().map(Store::load).unwrap_or_default();
        Self {
            state: Mutex::new(state),
            store,
            saving: tokio::sync::Mutex::new(()),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// A record saved at `relative` under `workspace`, for a test.
    #[cfg(test)]
    pub(crate) fn saved_at(workspace: PathBuf, relative: PathBuf) -> Self {
        Self::open(Some(Store {
            workspace,
            relative,
        }))
    }

    /// A `read` returned `bytes` for `key`: remember them as the base a first
    /// write of the file takes, within the budget.
    pub(crate) fn saw(&self, key: &Path, bytes: &[u8]) {
        if bytes.len() > MAX_BASE_BYTES {
            return;
        }
        let mut state = self.lock();
        if state.files.contains_key(key)
            || state.seen.contains_key(key)
            || state.seen_bytes + bytes.len() > MAX_SEEN_BYTES
        {
            return;
        }
        state.seen_bytes += bytes.len();
        state
            .seen
            .insert(key.to_path_buf(), Arc::new(bytes.to_vec()));
    }

    /// A tool wrote `key` (or removed it, or a revert put it back); `before`
    /// is what the path held just before. The first write of a path fixes its
    /// base: what a `read` saw, else `before`. Saved before it returns.
    pub(crate) async fn wrote(&self, key: PathBuf, before: Content) {
        let _ordered = self.saving.lock().await;
        let json = {
            let mut state = self.lock();
            if !state.files.contains_key(&key) {
                let base = match state.seen.remove(&key) {
                    Some(seen) => {
                        state.seen_bytes = state.seen_bytes.saturating_sub(seen.len());
                        Content::Bytes(seen)
                    }
                    None => before,
                };
                let base = if state.kept_bytes() + base.kept_bytes() > MAX_KEPT_BYTES {
                    Content::Unavailable
                } else {
                    base
                };
                state.files.insert(key.clone(), Entry { base, writes: 0 });
            }
            if let Some(entry) = state.files.get_mut(&key) {
                entry.writes = entry.writes.saturating_add(1);
            }
            self.store.as_ref().map(|_| {
                serde_json::to_vec(&Saved {
                    version: FORMAT_VERSION,
                    files: state
                        .files
                        .iter()
                        .map(|(path, entry)| SavedFile {
                            path: path.clone(),
                            base: entry.base.clone(),
                            writes: entry.writes,
                        })
                        .collect(),
                })
            })
        };
        let Some(json) = json else { return };
        let json = match json {
            Ok(json) => json,
            Err(error) => {
                tracing::warn!(%error, "the session's change record could not be encoded; it is kept in memory only");
                return;
            }
        };
        let Some(store) = &self.store else { return };
        let (workspace, relative) = (store.workspace.clone(), store.relative.clone());
        let saved = tokio::task::spawn_blocking(move || {
            Store {
                workspace,
                relative,
            }
            .save(&json)
        })
        .await;
        match saved {
            Ok(Ok(())) => {}
            Ok(Err(error)) => {
                tracing::warn!(%error, "the session's change record could not be saved; it is kept in memory only");
            }
            Err(error) => {
                tracing::warn!(%error, "the session's change record save did not finish");
            }
        }
    }

    /// The tracked path `key`.
    pub(crate) fn get(&self, key: &Path) -> Option<Tracked> {
        self.lock().files.get(key).map(|entry| Tracked {
            path: key.to_path_buf(),
            base: entry.base.clone(),
            writes: entry.writes,
        })
    }

    /// Every tracked path, by path.
    pub(crate) fn tracked(&self) -> Vec<Tracked> {
        self.lock()
            .files
            .iter()
            .map(|(path, entry)| Tracked {
                path: path.clone(),
                base: entry.base.clone(),
                writes: entry.writes,
            })
            .collect()
    }
}

#[cfg(test)]
mod tests;
