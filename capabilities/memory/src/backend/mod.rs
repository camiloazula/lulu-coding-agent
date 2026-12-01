//! Selectable storage backends behind the one [`SessionMemory`] handle.

use std::path::{Path, PathBuf};
use std::sync::{Arc, PoisonError, RwLock};
use std::time::Duration;

use async_trait::async_trait;
use capabilities_core::{
    MemoryError, SessionLayout, SessionMemory, SessionMeta, TraceFile, TraceLine,
};
use model::Message;

pub(crate) mod file;
mod unplaced;

pub(crate) use file::FileMemory;
use unplaced::UnplacedMemory;

/// The config key that selects the backend.
pub const CONFIG_BACKEND: &str = "backend";

/// Where session memory is stored. The enum is the single source of truth for
/// the `backend` setting's accepted values.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackendKind {
    /// Transcripts as JSON files in a sessions directory (lulu's is
    /// `~/.lulu/sessions`), workspace state under `<workspace>/.lulu/sessions`.
    File,
}

impl BackendKind {
    pub const ALL: &'static [Self] = &[Self::File];
    pub const DEFAULT: Self = Self::File;

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::File => "file",
        }
    }

    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        let value = value.trim();
        Self::ALL
            .iter()
            .copied()
            .find(|kind| kind.as_str().eq_ignore_ascii_case(value))
    }

    /// Build the backend for this kind, keeping transcripts under
    /// `sessions_dir`; with none it stores nothing and says so.
    fn build(self, sessions_dir: Option<&Path>) -> Arc<dyn MemoryBackend> {
        match (self, sessions_dir) {
            (Self::File, Some(dir)) => Arc::new(FileMemory::at(dir.to_path_buf())),
            (Self::File, None) => Arc::new(UnplacedMemory),
        }
    }
}

/// What the capability needs from a backend beyond [`SessionMemory`].
#[async_trait]
pub(crate) trait MemoryBackend: SessionMemory {
    /// End the episode: drop every claim on an id that was never saved.
    fn release_claims(&self);

    /// How many unsaved claims are held (for tests and diagnostics).
    fn held_claims(&self) -> usize;

    /// Remove workspace session state that has no transcript and is at least
    /// `min_age` old. Returns how many sessions were removed.
    async fn sweep_orphans(self: Arc<Self>, workspaces: Vec<PathBuf>, min_age: Duration) -> usize;
}

/// Where the transcripts go.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Placement {
    /// A directory named when the capability was built. The agent's storage
    /// never moves it.
    Fixed(PathBuf),
    /// The sessions directory of the agent's storage, once the agent binds
    /// it; `None` until then, or when the agent has no storage.
    Agent(Option<PathBuf>),
}

impl Placement {
    fn sessions_dir(&self) -> Option<&Path> {
        match self {
            Self::Fixed(dir) => Some(dir),
            Self::Agent(dir) => dir.as_deref(),
        }
    }
}

struct Selected {
    kind: BackendKind,
    placement: Placement,
    backend: Arc<dyn MemoryBackend>,
}

/// The stable handle every consumer holds. It forwards to the selected
/// backend, so a config change or the agent's storage can swap the backend
/// without invalidating the handle the frontends and the agent already have.
pub(crate) struct MemoryHandle {
    selected: RwLock<Selected>,
}

impl MemoryHandle {
    pub(crate) fn new(kind: BackendKind, placement: Placement) -> Self {
        let backend = kind.build(placement.sessions_dir());
        Self {
            selected: RwLock::new(Selected {
                kind,
                placement,
                backend,
            }),
        }
    }

    pub(crate) fn backend(&self) -> Arc<dyn MemoryBackend> {
        self.selected
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .backend
            .clone()
    }

    pub(crate) fn kind(&self) -> BackendKind {
        self.selected
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .kind
    }

    /// Switch to `kind`, building a fresh backend only when it differs from
    /// the selected one. Claims held by the old backend are released.
    pub(crate) fn select(&self, kind: BackendKind) {
        let mut selected = self
            .selected
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        if selected.kind == kind {
            return;
        }
        selected.backend.release_claims();
        selected.backend = kind.build(selected.placement.sessions_dir());
        selected.kind = kind;
    }

    /// Follow the agent's storage: keep transcripts in its sessions
    /// directory, or nowhere when it has none. A [`Placement::Fixed`] handle
    /// stays where it is. The backend is rebuilt only when the directory
    /// changes, releasing the old one's claims.
    pub(crate) fn follow(&self, storage: Option<&config::StorageDirs>) {
        let mut selected = self
            .selected
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        let placement = Placement::Agent(storage.map(config::StorageDirs::sessions));
        if matches!(selected.placement, Placement::Fixed(_)) || selected.placement == placement {
            return;
        }
        selected.backend.release_claims();
        selected.backend = selected.kind.build(placement.sessions_dir());
        selected.placement = placement;
    }
}

#[async_trait]
impl SessionMemory for MemoryHandle {
    async fn reserve_session_id(&self, cwd: &Path) -> Result<String, MemoryError> {
        self.backend().reserve_session_id(cwd).await
    }

    async fn save_transcript(
        &self,
        session_id: &str,
        messages: &[Message],
        model: &str,
        cwd: &str,
    ) -> Result<(), MemoryError> {
        self.backend()
            .save_transcript(session_id, messages, model, cwd)
            .await
    }

    async fn list_sessions(&self, limit: usize) -> Vec<SessionMeta> {
        self.backend().list_sessions(limit).await
    }

    async fn session_meta(&self, session_id: &str) -> Option<SessionMeta> {
        self.backend().session_meta(session_id).await
    }

    async fn set_title(&self, session_id: &str, title: &str) -> Result<(), MemoryError> {
        self.backend().set_title(session_id, title).await
    }

    async fn set_archived(&self, session_id: &str, archived: bool) -> Result<(), MemoryError> {
        self.backend().set_archived(session_id, archived).await
    }

    async fn set_pinned(&self, session_id: &str, pinned: bool) -> Result<(), MemoryError> {
        self.backend().set_pinned(session_id, pinned).await
    }

    async fn pinned_sessions(&self) -> Vec<SessionMeta> {
        self.backend().pinned_sessions().await
    }

    async fn load_transcript(&self, session_id: &str) -> Result<Vec<Message>, MemoryError> {
        self.backend().load_transcript(session_id).await
    }

    async fn delete_session(&self, session_id: &str) -> Result<bool, MemoryError> {
        self.backend().delete_session(session_id).await
    }

    async fn append_trace(
        &self,
        session_id: &str,
        lines: Vec<TraceLine>,
    ) -> Result<(), MemoryError> {
        self.backend().append_trace(session_id, lines).await
    }

    async fn load_trace(&self, session_id: &str) -> TraceFile {
        self.backend().load_trace(session_id).await
    }

    fn layout(&self, session_id: &str) -> Option<SessionLayout> {
        self.backend().layout(session_id)
    }

    fn sessions_dir(&self) -> Option<PathBuf> {
        self.backend().sessions_dir()
    }
}
