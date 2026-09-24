//! Selectable storage backends behind the one [`SessionMemory`] handle.

use std::path::{Path, PathBuf};
use std::sync::{Arc, PoisonError, RwLock};
use std::time::Duration;

use async_trait::async_trait;
use capabilities_core::{MemoryError, SessionLayout, SessionMemory, SessionMeta};
use model::Message;

pub(crate) mod file;

pub(crate) use file::FileMemory;

/// The config key that selects the backend.
pub const CONFIG_BACKEND: &str = "backend";

/// Where session memory is stored. The enum is the single source of truth for
/// the `backend` setting's accepted values.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackendKind {
    /// Transcripts as JSON files under `~/.lulu/sessions`, workspace state
    /// under `<workspace>/.lulu/sessions`.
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

    fn build(self) -> Arc<dyn MemoryBackend> {
        match self {
            Self::File => Arc::new(FileMemory::default()),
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

/// The stable handle every consumer holds. It forwards to the selected
/// backend, so a config change can swap the backend without invalidating the
/// handle the frontends and the engine already have.
pub(crate) struct MemoryHandle {
    selected: RwLock<(BackendKind, Arc<dyn MemoryBackend>)>,
}

impl MemoryHandle {
    pub(crate) fn new(kind: BackendKind, backend: Arc<dyn MemoryBackend>) -> Self {
        Self {
            selected: RwLock::new((kind, backend)),
        }
    }

    pub(crate) fn backend(&self) -> Arc<dyn MemoryBackend> {
        self.selected
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .1
            .clone()
    }

    pub(crate) fn kind(&self) -> BackendKind {
        self.selected
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .0
    }

    /// Switch to `kind`, building a fresh backend only when it differs from
    /// the selected one. Claims held by the old backend are released.
    pub(crate) fn select(&self, kind: BackendKind) {
        let mut selected = self
            .selected
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        if selected.0 == kind {
            return;
        }
        selected.1.release_claims();
        *selected = (kind, kind.build());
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

    async fn load_transcript(&self, session_id: &str) -> Result<Vec<Message>, MemoryError> {
        self.backend().load_transcript(session_id).await
    }

    async fn delete_session(&self, session_id: &str) -> Result<bool, MemoryError> {
        self.backend().delete_session(session_id).await
    }

    fn layout(&self, session_id: &str) -> Option<SessionLayout> {
        self.backend().layout(session_id)
    }
}
