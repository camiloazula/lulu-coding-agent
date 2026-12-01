//! The backend of a memory capability that follows its agent's storage
//! before the agent gives it any: nothing is stored, and every call that
//! would store or read a session says why.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use capabilities_core::{MemoryError, SessionLayout, SessionMemory, SessionMeta, TraceLine};
use model::Message;

use super::MemoryBackend;

/// Why an unplaced memory refuses a call.
pub(crate) const NO_STORAGE: &str =
    "session memory has no storage directory: give the agent one (AgentBuilder::storage_dir), \
     or build the memory capability with a directory";

/// Session memory with nowhere to keep sessions.
pub(crate) struct UnplacedMemory;

fn no_storage() -> MemoryError {
    MemoryError::Backend(NO_STORAGE.to_string())
}

#[async_trait]
impl SessionMemory for UnplacedMemory {
    async fn reserve_session_id(&self, _cwd: &Path) -> Result<String, MemoryError> {
        Err(no_storage())
    }

    async fn save_transcript(
        &self,
        _session_id: &str,
        _messages: &[Message],
        _model: &str,
        _cwd: &str,
    ) -> Result<(), MemoryError> {
        Err(no_storage())
    }

    async fn list_sessions(&self, _limit: usize) -> Vec<SessionMeta> {
        Vec::new()
    }

    async fn set_title(&self, _session_id: &str, _title: &str) -> Result<(), MemoryError> {
        Err(no_storage())
    }

    async fn append_trace(
        &self,
        _session_id: &str,
        _lines: Vec<TraceLine>,
    ) -> Result<(), MemoryError> {
        Err(no_storage())
    }

    async fn set_archived(&self, _session_id: &str, _archived: bool) -> Result<(), MemoryError> {
        Err(no_storage())
    }

    async fn set_pinned(&self, _session_id: &str, _pinned: bool) -> Result<(), MemoryError> {
        Err(no_storage())
    }

    async fn pinned_sessions(&self) -> Vec<SessionMeta> {
        Vec::new()
    }

    async fn load_transcript(&self, _session_id: &str) -> Result<Vec<Message>, MemoryError> {
        Err(no_storage())
    }

    async fn delete_session(&self, _session_id: &str) -> Result<bool, MemoryError> {
        Err(no_storage())
    }

    fn layout(&self, _session_id: &str) -> Option<SessionLayout> {
        None
    }
}

#[async_trait]
impl MemoryBackend for UnplacedMemory {
    fn release_claims(&self) {}

    fn held_claims(&self) -> usize {
        0
    }

    async fn sweep_orphans(
        self: Arc<Self>,
        _workspaces: Vec<PathBuf>,
        _min_age: Duration,
    ) -> usize {
        0
    }
}
