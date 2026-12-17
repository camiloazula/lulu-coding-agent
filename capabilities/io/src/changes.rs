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

use capabilities_core::{CapabilityContext, ChangeEvent, ChangeKind};

use crate::format::sha256_hex;
use crate::state::STATE_OWNER;

pub(crate) use content::{kind_of, line_counts, Content, Seen};
use content::{recorded_kind, RecordedBase};
pub use store::recorded_paths;
use store::{Line, Store};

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

mod content;
mod store;

#[cfg(test)]
mod tests;
