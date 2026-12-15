//! The record of the files this session's tools wrote.
//!
//! One [`ChangeRecord`] per session, kept in the session's `SessionState`
//! (never a process static) and saved beside the session's transcript, so
//! `/resume` brings the working set back and compaction, which rewrites only
//! the transcript, never touches it.
//!
//! What it holds, per path a tool changed: the content the session first saw
//! (its **base**: what the first `read` returned, else what was on disk just
//! before the first write), how many writes the session made, and what the
//! session last left at the path (a digest). What a file looks like now is
//! never kept: a diff and a revert read it from disk. The `/status` count
//! needs no disk at all: it compares the base with what the session last left.
//!
//! A frontend can subscribe ([`ChangeRecord::subscribe`]) and hear, after each
//! write, revert or dropped path, how that file now differs from its base
//! (`ChangeEvent`), in place of asking for the whole list again. Nothing is read
//! or compared for a record nobody subscribed to. The first write of a path also
//! notes whether the file on disk was not what the session had read
//! (`Entry::drifted`): the base keeps the read, so a revert drops that change.
//!
//! Saved as a journal, never rewritten as a whole: each base is a file of its
//! own (named by its digest) under the session's `changes` folder, and
//! `index.jsonl` gets one small line per write. A write is recorded before the
//! file is touched, so a turn cut short cannot leave a file the record misses.
//!
//! Not tracked: a `bash` run that writes files (the shell is opaque), and a
//! change made outside the session's tools, such as an editor's.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use capabilities_core::RecoverPoisonedLock;
use tokio::sync::mpsc;

use capabilities_core::workspace_fs;
use capabilities_core::{CapabilityContext, ChangeEvent, ChangeKind};
use serde::{Deserialize, Serialize};

use crate::format::sha256_hex;
use crate::state::{ReadOutput, SandboxError, STATE_OWNER};

const RECORD_KEY: &str = "changes";
const INDEX_FILE: &str = "index.jsonl";

/// Largest file whose content is kept as a base. A bigger file is still in
/// the record, with no base: it is listed, but it can be neither diffed nor
/// put back.
pub(crate) const MAX_BASE_BYTES: usize = 4 * 1024 * 1024;

/// Most base bytes the record keeps in all.
const MAX_KEPT_BYTES: usize = 64 * 1024 * 1024;

/// Most bytes of files that were read and not yet written the record holds
/// as candidate bases.
const MAX_SEEN_BYTES: usize = 16 * 1024 * 1024;

/// Most bytes of the index read back. An index is a line per write; a bigger
/// one is not something this session wrote.
const MAX_INDEX_BYTES: u64 = 16 * 1024 * 1024;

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
        let file = match workspace_fs::open_nofollow(&resolved, true, false, false, false) {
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
fn recorded_kind(base: &RecordedBase, seen: &Seen) -> Option<ChangeKind> {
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

/// What [`ChangeRecord::begin`] found, for [`ChangeRecord::undo`] if the
/// change does not happen.
#[derive(Debug)]
pub(crate) struct Began {
    previous: Seen,
    /// This was the path's first write: it had no entry before.
    created: bool,
}

/// One path of the record.
#[derive(Debug, Clone)]
struct Entry {
    base: RecordedBase,
    seen: Seen,
    writes: u32,
    /// The file on disk was not what the session had read when it first
    /// wrote it: the base is the file as read, so a revert drops that change.
    drifted: bool,
}

/// A path of the record, as a query returns it.
#[derive(Debug, Clone)]
pub(crate) struct Tracked {
    pub(crate) path: PathBuf,
    pub(crate) base: RecordedBase,
    pub(crate) seen: Seen,
    pub(crate) writes: u32,
    pub(crate) drifted: bool,
}

#[derive(Default)]
struct State {
    files: BTreeMap<PathBuf, Entry>,
    /// Base contents this process holds by digest (written or loaded).
    held: HashMap<String, Arc<Vec<u8>>>,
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
            .map(|entry| match entry.base {
                RecordedBase::Blob { len, .. } => len,
                RecordedBase::Absent | RecordedBase::Unavailable => 0,
            })
            .sum()
    }

    /// Apply one journal line. A settle for a path the record does not know
    /// is ignored.
    fn apply(&mut self, line: &Line) {
        match line {
            Line::Begin {
                path,
                base,
                drifted,
            } => {
                let entry = self.files.entry(path.clone()).or_insert_with(|| {
                    let base = base.clone().unwrap_or(RecordedBase::Unavailable);
                    Entry {
                        seen: Seen::of_base(&base),
                        base,
                        writes: 0,
                        drifted: *drifted,
                    }
                });
                entry.writes = entry.writes.saturating_add(1);
                entry.seen = Seen::Unknown;
            }
            Line::Settle {
                path,
                seen,
                reverted,
            } => {
                if let Some(entry) = self.files.get_mut(path) {
                    entry.seen = seen.clone();
                    if *reverted {
                        // The file is the base again: an editor's change that
                        // was on it is gone, whatever the session writes next.
                        entry.drifted = false;
                    }
                }
            }
            Line::Forget { path } => {
                self.files.remove(path);
            }
        }
    }
}

/// One line of the index.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
enum Line {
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
struct Store {
    workspace: PathBuf,
    /// Relative to `workspace`.
    dir: PathBuf,
    /// The workspace roots a recorded path must lie under.
    roots: Vec<PathBuf>,
}

fn is_digest(text: &str) -> bool {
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
    fn load(&self) -> State {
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
    fn read_blob(&self, sha: &str) -> Option<Arc<Vec<u8>>> {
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
    fn append(&self, blob: Option<(&str, &[u8])>, line: &Line) -> std::io::Result<()> {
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

/// How long a changed path waits before it is compared with its base, so the
/// writes of a burst are one comparison.
const TELL_AFTER: std::time::Duration = std::time::Duration::from_millis(40);

/// What the record held of a path when it changed: the path's entry (none
/// once it left the record) and its base.
type Changed = (Option<Tracked>, Option<Content>);

/// The subscribers to a record, and the paths they have yet to be told of.
#[derive(Default)]
struct Announcer {
    watchers: Mutex<Vec<mpsc::UnboundedSender<ChangeEvent>>>,
    /// Changed paths, each with what the record held of it when it last
    /// changed.
    waiting: Mutex<BTreeMap<PathBuf, Changed>>,
    /// A task is telling.
    running: AtomicBool,
}

impl Announcer {
    /// Whether anyone listens (a closed stream is forgotten).
    fn listening(&self) -> bool {
        let mut watchers = self.watchers.lock().recover_poisoned();
        watchers.retain(|watcher| !watcher.is_closed());
        !watchers.is_empty()
    }

    /// Tell the subscribers how each waiting path differs from its base,
    /// until none is waiting.
    async fn tell(self: Arc<Self>, roots: Vec<PathBuf>) {
        loop {
            tokio::time::sleep(TELL_AFTER).await;
            let batch = std::mem::take(&mut *self.waiting.lock().recover_poisoned());
            for (path, (tracked, base)) in batch {
                let roots = roots.clone();
                let Ok(event) = tokio::task::spawn_blocking(move || {
                    crate::working_set::change_event(&roots, &path, tracked, base)
                })
                .await
                else {
                    continue;
                };
                self.watchers
                    .lock()
                    .recover_poisoned()
                    .retain(|watcher| watcher.send(event.clone()).is_ok());
            }
            self.running.store(false, Ordering::SeqCst);
            // A path that came in as this ended is told by whoever runs.
            let waiting = !self.waiting.lock().recover_poisoned().is_empty();
            if !waiting || self.running.swap(true, Ordering::SeqCst) {
                return;
            }
        }
    }
}

/// The session's record. See the module docs.
#[derive(Default)]
pub(crate) struct ChangeRecord {
    state: Mutex<State>,
    store: Option<Store>,
    /// The workspace roots a path is read under, to say how a file differs
    /// from its base ([`Self::announce`]).
    roots: Vec<PathBuf>,
    /// Who asked to hear of each change ([`Self::subscribe`]), and what they
    /// have yet to be told.
    announcer: Arc<Announcer>,
    /// Saves go one at a time, in the order the writes happened.
    saving: tokio::sync::Mutex<()>,
}

impl ChangeRecord {
    fn store_for(ctx: &CapabilityContext, roots: &[PathBuf]) -> Option<Store> {
        let layout = ctx.session_layout()?;
        Some(Store {
            workspace: roots.first()?.clone(),
            dir: layout.changes,
            roots: roots.to_vec(),
        })
    }

    fn from_loaded(store: Option<Store>, roots: &[PathBuf], state: State) -> Self {
        Self {
            state: Mutex::new(state),
            store,
            roots: roots.to_vec(),
            announcer: Arc::default(),
            saving: tokio::sync::Mutex::new(()),
        }
    }

    /// The record of `ctx`'s session, loaded from the session's saved copy
    /// the first time it is asked for. The load runs off the session state's
    /// lock, so no other capability waits for it.
    pub(crate) async fn of(ctx: &CapabilityContext, roots: &[PathBuf]) -> Arc<Self> {
        if let Some(record) = ctx.session.state.get::<Self>(STATE_OWNER, RECORD_KEY) {
            return record;
        }
        let store = Self::store_for(ctx, roots);
        let loading = store.clone();
        let state = tokio::task::spawn_blocking(move || {
            loading.as_ref().map(Store::load).unwrap_or_default()
        })
        .await
        .unwrap_or_default();
        ctx.session
            .state
            .get_or_insert_with(STATE_OWNER, RECORD_KEY, || {
                Self::from_loaded(store, roots, state)
            })
    }

    /// [`Self::of`] for a caller that cannot wait (`/status`). The saved
    /// index is a line per write and holds no file content; it is read off
    /// the session state's lock.
    pub(crate) fn of_sync(ctx: &CapabilityContext, roots: &[PathBuf]) -> Arc<Self> {
        if let Some(record) = ctx.session.state.get::<Self>(STATE_OWNER, RECORD_KEY) {
            return record;
        }
        let store = Self::store_for(ctx, roots);
        let state = store.as_ref().map(Store::load).unwrap_or_default();
        ctx.session
            .state
            .get_or_insert_with(STATE_OWNER, RECORD_KEY, || {
                Self::from_loaded(store, roots, state)
            })
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().recover_poisoned()
    }

    /// A record saved in `dir` under `workspace`, for a test.
    #[cfg(test)]
    pub(crate) fn saved_at(workspace: PathBuf, dir: PathBuf) -> Self {
        let roots = vec![workspace.clone()];
        let store = Store {
            roots: roots.clone(),
            workspace,
            dir,
        };
        let state = store.load();
        Self::from_loaded(Some(store), &roots, state)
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

    /// The session is about to change `key` (write it, edit it, remove it, or
    /// put it back); `before` is what the path holds. The first time, this
    /// fixes the base: what a `read` saw, else `before`. Recorded, in memory
    /// and then saved, before the file is touched. Pair it with
    /// [`Self::settle`] when the change happens and [`Self::undo`] when not.
    pub(crate) async fn begin(&self, key: &Path, before: Content) -> Began {
        let (previous, created, blob, line) = {
            let mut drifted = false;
            let mut state = self.lock();
            let known = state.files.get(key).map(|entry| entry.seen.clone());
            let mut blob = None;
            let base = if known.is_some() {
                None
            } else {
                let content = match state.seen.remove(key) {
                    Some(read) => {
                        state.seen_bytes = state.seen_bytes.saturating_sub(read.len());
                        let read = Content::Bytes(read);
                        // What is on disk now is not what the session read:
                        // the base keeps the read, so a revert drops the change.
                        drifted = before != Content::Unavailable && before != read;
                        read
                    }
                    None => before,
                };
                Some(
                    if state.kept_bytes() + content.kept_bytes() > MAX_KEPT_BYTES {
                        RecordedBase::Unavailable
                    } else {
                        match content {
                            Content::Absent => RecordedBase::Absent,
                            Content::Unavailable => RecordedBase::Unavailable,
                            Content::Bytes(bytes) => {
                                let sha = sha256_hex(&bytes);
                                state.held.insert(sha.clone(), bytes.clone());
                                let len = bytes.len();
                                blob = Some((sha.clone(), bytes));
                                RecordedBase::Blob { sha, len }
                            }
                        }
                    },
                )
            };
            let line = Line::Begin {
                path: key.to_path_buf(),
                base,
                drifted,
            };
            state.apply(&line);
            let created = known.is_none();
            let previous = known.unwrap_or_else(|| {
                state
                    .files
                    .get(key)
                    .map_or(Seen::Unknown, |entry| Seen::of_base(&entry.base))
            });
            (previous, created, blob, line)
        };
        self.save(blob, line).await;
        Began { previous, created }
    }

    /// The change to `key` is over: it holds `seen`.
    pub(crate) async fn settle(&self, key: &Path, seen: Seen) {
        self.settle_with(key, seen, false).await;
    }

    /// [`Self::settle`] for a revert, which puts the base back.
    pub(crate) async fn settle_reverted(&self, key: &Path, seen: Seen) {
        self.settle_with(key, seen, true).await;
    }

    async fn settle_with(&self, key: &Path, seen: Seen, reverted: bool) {
        let line = Line::Settle {
            path: key.to_path_buf(),
            seen,
            reverted,
        };
        self.lock().apply(&line);
        self.save(None, line).await;
        self.announce(key);
    }

    /// The change `began` did not happen: `key` holds what it did before. A
    /// path whose first write failed leaves the record.
    pub(crate) async fn undo(&self, key: &Path, began: Began) {
        let line = if began.created {
            Line::Forget {
                path: key.to_path_buf(),
            }
        } else {
            Line::Settle {
                path: key.to_path_buf(),
                seen: began.previous,
                reverted: false,
            }
        };
        self.lock().apply(&line);
        self.save(None, line).await;
        self.announce(key);
    }

    /// Hear of every change from now on, one per write, revert or dropped
    /// path. The stream ends when the record is dropped.
    pub(crate) fn subscribe(&self) -> mpsc::UnboundedReceiver<ChangeEvent> {
        let (sender, receiver) = mpsc::unbounded_channel();
        self.announcer
            .watchers
            .lock()
            .recover_poisoned()
            .push(sender);
        receiver
    }

    /// Leave word that `key` changed. Nothing is kept for a record nobody
    /// listens to. The file is read and compared with its base off the
    /// tool's path, a moment later, so a burst of writes to one file is
    /// compared once.
    fn announce(&self, key: &Path) {
        if !self.announcer.listening() {
            return;
        }
        let tracked = self.get(key);
        let base = tracked
            .as_ref()
            .map(|tracked| self.base_content(&tracked.base));
        self.announcer
            .waiting
            .lock()
            .recover_poisoned()
            .insert(key.to_path_buf(), (tracked, base));
        if !self.announcer.running.swap(true, Ordering::SeqCst) {
            tokio::spawn(self.announcer.clone().tell(self.roots.clone()));
        }
    }

    async fn save(&self, blob: Option<(String, Arc<Vec<u8>>)>, line: Line) {
        let Some(store) = self.store.clone() else {
            return;
        };
        let _ordered = self.saving.lock().await;
        let saved = tokio::task::spawn_blocking(move || {
            store.append(
                blob.as_ref()
                    .map(|(sha, bytes)| (sha.as_str(), bytes.as_slice())),
                &line,
            )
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
            seen: entry.seen.clone(),
            writes: entry.writes,
            drifted: entry.drifted,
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
                seen: entry.seen.clone(),
                writes: entry.writes,
                drifted: entry.drifted,
            })
            .collect()
    }

    /// How each tracked file the session left different from its base
    /// differs, from the record alone: no file is read.
    pub(crate) fn recorded_kinds(&self) -> Vec<ChangeKind> {
        self.lock()
            .files
            .values()
            .filter_map(|entry| recorded_kind(&entry.base, &entry.seen))
            .collect()
    }

    /// The content of `base`: held in memory, else read back from the
    /// session's saved copy. Blocks on a read of that file.
    pub(crate) fn base_content(&self, base: &RecordedBase) -> Content {
        match base {
            RecordedBase::Absent => Content::Absent,
            RecordedBase::Unavailable => Content::Unavailable,
            RecordedBase::Blob { sha, .. } => {
                let held = self.lock().held.get(sha).cloned();
                if let Some(bytes) = held {
                    return Content::Bytes(bytes);
                }
                match self.store.as_ref().and_then(|store| store.read_blob(sha)) {
                    Some(bytes) => {
                        self.lock().held.insert(sha.clone(), bytes.clone());
                        Content::Bytes(bytes)
                    }
                    None => Content::Unavailable,
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
