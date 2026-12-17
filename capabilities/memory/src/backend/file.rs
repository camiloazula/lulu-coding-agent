//! The file backend: each session an append-only log in
//! `<sessions dir>/<id>.jsonl` with its writer lock `<id>.lock` (through the
//! `sessions` crate; lulu keeps them in `~/.lulu/sessions`), workspace-local
//! state in `<workspace>/.lulu/sessions/<id>/`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use async_trait::async_trait;
use capabilities_core::RecoverPoisonedLock;
use capabilities_core::{
    workspace_fs, MemoryError, SessionLayout, SessionMemory, SessionMeta, TraceEntry, TraceFile,
    TraceLine,
};
use model::Message;
use sessions::{LogTip, RemovedTranscript, SessionError, SessionLock, SessionStore, ToSave};

use super::MemoryBackend;
use crate::identity::mint_session_id;

/// A session this memory holds: its writer lock, and what it knows of the
/// log (`None` until a save learns it, and again whenever the lock is taken,
/// since another process may have written the log in between).
struct Held {
    lock: SessionLock,
    tip: Option<LogTip>,
}

/// Workspace-relative directory holding every session's local state.
pub const WORKSPACE_SESSIONS_DIR: &str = ".lulu/sessions";

/// A workspace session directory with no transcript is removed by the sweep
/// once it is at least this old: a first turn that failed before its first
/// save, or a crash, leaves one behind.
pub const WORKSPACE_ORPHAN_MIN_AGE: Duration = Duration::from_hours(7 * 24);

/// Session memory on the local file system.
pub struct FileMemory {
    store: SessionStore,
    sessions_root: PathBuf,
    /// The session whose writer lock this memory holds: the one its agent
    /// last reserved, opened or ran a turn in. Taking another lets go of it.
    held: Mutex<HashMap<String, Held>>,
    /// One take, save or delete of a session at a time in this memory, so
    /// what it knows of a log never goes stale under a second save.
    gates: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
}

impl FileMemory {
    /// Transcripts under `transcripts_dir`.
    #[must_use]
    pub fn at(transcripts_dir: PathBuf) -> Self {
        Self::with_store(SessionStore::new(transcripts_dir))
    }

    fn with_store(store: SessionStore) -> Self {
        Self {
            store,
            sessions_root: PathBuf::from(WORKSPACE_SESSIONS_DIR),
            held: Mutex::new(HashMap::new()),
            gates: Mutex::new(HashMap::new()),
        }
    }

    fn held(&self) -> std::sync::MutexGuard<'_, HashMap<String, Held>> {
        self.held.lock().recover_poisoned()
    }

    /// Whether this memory holds the writer lock of `session_id`.
    #[must_use]
    pub fn holds_session(&self, session_id: &str) -> bool {
        self.held().contains_key(session_id)
    }

    /// The gate of `session_id`: held for the length of a take, a save or a
    /// delete of it.
    fn gate(&self, session_id: &str) -> Arc<tokio::sync::Mutex<()>> {
        Arc::clone(
            self.gates
                .lock()
                .recover_poisoned()
                .entry(session_id.to_string())
                .or_default(),
        )
    }

    /// Forget the gates nobody waits on, and of no held session.
    fn tidy_gates(&self) {
        let held: Vec<String> = self.held().keys().cloned().collect();
        self.gates
            .lock()
            .recover_poisoned()
            .retain(|id, gate| held.contains(id) || Arc::strong_count(gate) > 1);
    }

    /// The writer lock of `session_id`, taken when it is not held, and
    /// whether it was taken now; every other lock this memory holds is let
    /// go. [`MemoryError::Busy`] when another holder has it (and then nothing
    /// is let go). The caller holds the session's gate.
    async fn hold_gated(&self, session_id: &str) -> Result<(SessionLock, bool), MemoryError> {
        let existing = self.held().get(session_id).map(|held| held.lock.clone());
        let (lock, taken) = if let Some(lock) = existing {
            (lock, false)
        } else {
            let lock = self
                .store
                .lock(session_id)
                .await
                .map_err(backend_error)?
                .ok_or_else(|| MemoryError::Busy(session_id.to_string()))?;
            self.held().insert(
                session_id.to_string(),
                Held {
                    lock: lock.clone(),
                    tip: None,
                },
            );
            (lock, true)
        };
        // An agent holds one session's lock: the one it took last.
        self.held().retain(|id, _| id == session_id);
        self.tidy_gates();
        Ok((lock, taken))
    }

    /// Remove the workspace-local state of a removed transcript, when the
    /// transcript named its workspace. Failures are logged: the transcript is
    /// already gone and the orphan sweep retries later.
    async fn remove_workspace_state(&self, removed: &RemovedTranscript) {
        let Some(cwd) = removed.cwd.as_deref() else {
            return;
        };
        let Some(layout) = self.layout(&removed.id) else {
            return;
        };
        if let Err(error) = remove_workspace_tree(Path::new(cwd), &layout).await {
            tracing::warn!(
                session.id = %removed.id,
                workspace = %cwd,
                error = %error,
                "session transcript deleted but workspace state cleanup failed"
            );
        }
    }

    /// Remove session directories in `workspace` that have no transcript and
    /// are at least `min_age` old. Returns how many were removed.
    fn sweep_workspace_sync(&self, workspace: &Path, min_age: Duration) -> std::io::Result<usize> {
        let session_dirs =
            match workspace_fs::list_dir_nofollow(workspace, &self.sessions_root, "session") {
                Ok(dirs) => dirs,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(0),
                Err(error) => return Err(error),
            };
        let now = SystemTime::now();
        let mut deleted = 0usize;
        for session_dir in session_dirs {
            let session_id = session_dir
                .file_name()
                .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
            let Some(layout) = self.layout(&session_id) else {
                continue;
            };
            let metadata = match workspace_fs::metadata_nofollow(&session_dir, "session") {
                Ok(metadata) if metadata.is_dir() => metadata,
                Ok(_) => continue,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(error) => return Err(error),
            };
            if self.store.contains(&session_id) || self.held().contains_key(&session_id) {
                continue;
            }
            let age = metadata
                .modified()
                .ok()
                .and_then(|modified| now.duration_since(modified).ok())
                .unwrap_or_default();
            if age < min_age {
                continue;
            }
            workspace_fs::remove_dir_all_nofollow(workspace, &layout.root, "session")?;
            deleted += 1;
        }
        Ok(deleted)
    }

    /// [`Self::sweep_workspace_sync`] for each workspace, off the reactor.
    pub(crate) async fn sweep_workspaces(
        self: Arc<Self>,
        workspaces: Vec<PathBuf>,
        min_age: Duration,
    ) -> usize {
        let mut total = 0usize;
        for workspace in workspaces {
            let memory = self.clone();
            let swept = workspace.clone();
            let result =
                tokio::task::spawn_blocking(move || memory.sweep_workspace_sync(&swept, min_age))
                    .await
                    .map_err(|error| std::io::Error::other(error.to_string()))
                    .and_then(|result| result);
            match result {
                Ok(deleted) => total += deleted,
                Err(error) => tracing::warn!(
                    workspace = %workspace.display(),
                    error = %error,
                    "workspace session orphan sweep failed"
                ),
            }
        }
        total
    }
}

/// Remove `layout.root` under `workspace` without following symlinks, then the
/// now-empty parents it created (`.lulu/sessions`, `.lulu`). Project-owned
/// content in those parents is left alone.
pub(crate) async fn remove_workspace_tree(
    workspace: &Path,
    layout: &SessionLayout,
) -> std::io::Result<()> {
    workspace_fs::remove_dir_all_nofollow_async(workspace, &layout.root, "session").await?;
    for parent in layout.root.ancestors().skip(1) {
        if parent.as_os_str().is_empty() {
            break;
        }
        if tokio::fs::remove_dir(workspace.join(parent)).await.is_err() {
            break;
        }
    }
    Ok(())
}

/// Redact every string a trace line holds, keys aside: what a turn said,
/// the arguments and results it kept, a tool's description and schema.
fn scrub_line(line: &mut TraceLine) {
    fn scrub(value: &mut serde_json::Value) {
        match value {
            serde_json::Value::String(text) => {
                redaction::scrub_text(text);
            }
            serde_json::Value::Array(items) => items.iter_mut().for_each(scrub),
            serde_json::Value::Object(fields) => fields.values_mut().for_each(scrub),
            _ => {}
        }
    }
    match &mut line.entry {
        TraceEntry::Version { body, .. }
        | TraceEntry::Turn { body, .. }
        | TraceEntry::After { body, .. } => scrub(body),
    }
}

fn backend_error(error: SessionError) -> MemoryError {
    match error {
        SessionError::NotFound(id) => MemoryError::NotFound(id),
        SessionError::InvalidId(id) => MemoryError::InvalidId(id),
        SessionError::Busy(id) => MemoryError::Busy(id),
        other => MemoryError::Backend(other.to_string()),
    }
}

#[async_trait]
impl SessionMemory for FileMemory {
    async fn reserve_session_id(&self, cwd: &Path) -> Result<String, MemoryError> {
        loop {
            let session_id = mint_session_id(cwd);
            if let Some(lock) = self
                .store
                .claim_id(&session_id)
                .await
                .map_err(backend_error)?
            {
                // The new session's lock is the one the agent holds now.
                let mut held = self.held();
                held.clear();
                held.insert(session_id.clone(), Held { lock, tip: None });
                drop(held);
                self.tidy_gates();
                return Ok(session_id);
            }
        }
    }

    async fn save_transcript(
        &self,
        session_id: &str,
        messages: &[Message],
        model: &str,
        cwd: &str,
    ) -> Result<(), MemoryError> {
        // One save of a session at a time here: what is known of its log
        // cannot go stale under a second.
        let gate = self.gate(session_id);
        let _gated = gate.lock().await;
        let (lock, _) = self.hold_gated(session_id).await?;
        // What is known of the log is taken out while the save runs: a save
        // that fails leaves none, and the next replays the log.
        let tip = self
            .held()
            .get_mut(session_id)
            .and_then(|held| held.tip.take());
        let tip = self
            .store
            .save(
                &lock,
                ToSave {
                    messages,
                    model_name: model,
                    cwd,
                    session_id,
                    tip,
                },
            )
            .await
            .map_err(backend_error)?;
        if let Some(held) = self.held().get_mut(session_id) {
            // Only while it is the same lock: one taken again knows nothing.
            if held.lock.is(&lock) {
                held.tip = Some(tip);
            }
        }
        drop(lock);
        drop(_gated);
        for removed in self.store.prune().await {
            self.remove_workspace_state(&removed).await;
        }
        Ok(())
    }

    async fn list_sessions(&self, limit: usize) -> Vec<SessionMeta> {
        self.store.list(limit).await
    }

    async fn session_meta(&self, session_id: &str) -> Option<SessionMeta> {
        self.store.meta(session_id).await
    }

    async fn set_title(&self, session_id: &str, title: &str) -> Result<(), MemoryError> {
        self.store
            .set_title(session_id, title)
            .await
            .map_err(backend_error)
    }

    async fn set_archived(&self, session_id: &str, archived: bool) -> Result<(), MemoryError> {
        self.store
            .set_archived(session_id, archived)
            .await
            .map_err(backend_error)
    }

    async fn set_pinned(&self, session_id: &str, pinned: bool) -> Result<(), MemoryError> {
        self.store
            .set_pinned(session_id, pinned)
            .await
            .map_err(backend_error)
    }

    async fn pinned_sessions(&self) -> Vec<SessionMeta> {
        self.store.pinned().await
    }

    async fn load_transcript(&self, session_id: &str) -> Result<Vec<Message>, MemoryError> {
        self.store.load(session_id).await.map_err(backend_error)
    }

    async fn delete_session(&self, session_id: &str) -> Result<bool, MemoryError> {
        let gate = self.gate(session_id);
        let _gated = gate.lock().await;
        // Deleting lets go of the lock: the held one goes into the delete,
        // and comes back when the delete fails.
        let held = self.held().remove(session_id);
        let deleted = self
            .store
            .delete(session_id, held.as_ref().map(|held| held.lock.clone()))
            .await;
        let removed = match deleted {
            Ok(removed) => removed,
            Err(error) => {
                if let Some(held) = held {
                    self.held().insert(session_id.to_string(), held);
                }
                return Err(backend_error(error));
            }
        };
        drop(held);
        drop(_gated);
        self.tidy_gates();
        let Some(removed) = removed else {
            return Ok(false);
        };
        self.remove_workspace_state(&removed).await;
        Ok(true)
    }

    async fn hold_session(&self, session_id: &str) -> Result<bool, MemoryError> {
        let gate = self.gate(session_id);
        let _gated = gate.lock().await;
        self.hold_gated(session_id).await.map(|(_, taken)| taken)
    }

    fn let_go_session(&self, session_id: &str) {
        self.held().remove(session_id);
        self.tidy_gates();
    }

    fn let_go_sessions(&self, keep: Option<&str>) {
        self.held().retain(|id, _| Some(id.as_str()) == keep);
        self.tidy_gates();
    }

    async fn append_trace(
        &self,
        session_id: &str,
        mut lines: Vec<TraceLine>,
    ) -> Result<(), MemoryError> {
        // Redaction is final: nothing reaches the disk unscrubbed, a tool's
        // description and schema included.
        for line in &mut lines {
            scrub_line(line);
        }
        self.store
            .append_trace(session_id, &lines)
            .await
            .map_err(backend_error)
    }

    async fn load_trace(&self, session_id: &str) -> TraceFile {
        self.store.load_trace(session_id).await
    }

    fn layout(&self, session_id: &str) -> Option<SessionLayout> {
        SessionLayout::under(&self.sessions_root, session_id)
    }

    fn sessions_dir(&self) -> Option<PathBuf> {
        Some(self.sessions_root.clone())
    }
}

#[async_trait]
impl MemoryBackend for FileMemory {
    fn unsaved_claims(&self) -> usize {
        self.held()
            .keys()
            .filter(|id| !self.store.contains(id))
            .count()
    }

    async fn sweep_orphans(self: Arc<Self>, workspaces: Vec<PathBuf>, min_age: Duration) -> usize {
        self.sweep_workspaces(workspaces, min_age).await
    }
}
