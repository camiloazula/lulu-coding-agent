//! Conversation tests of opening an archived session whose restore fails.

use std::path::{Path, PathBuf};

use capabilities_core::{MemoryError, Provided, SessionLayout, SessionMeta, TraceFile, TraceLine};
use capability_memory::FileMemory;

use super::*;

/// What the store says when it cannot take a session out of the archive.
const STORE_WORDS: &str = "the disk is full";

/// A file store that cannot change a session's archive mark: everything else
/// is the store's.
struct ArchiveFails(FileMemory);

#[async_trait::async_trait]
impl SessionMemory for ArchiveFails {
    async fn reserve_session_id(&self, cwd: &Path) -> Result<String, MemoryError> {
        self.0.reserve_session_id(cwd).await
    }

    async fn save_transcript(
        &self,
        session_id: &str,
        messages: &[Message],
        model: &str,
        cwd: &str,
    ) -> Result<(), MemoryError> {
        self.0
            .save_transcript(session_id, messages, model, cwd)
            .await
    }

    async fn list_sessions(&self, limit: usize) -> Vec<SessionMeta> {
        self.0.list_sessions(limit).await
    }

    async fn session_meta(&self, session_id: &str) -> Option<SessionMeta> {
        self.0.session_meta(session_id).await
    }

    async fn set_title(&self, session_id: &str, title: &str) -> Result<(), MemoryError> {
        self.0.set_title(session_id, title).await
    }

    async fn set_archived(&self, _session_id: &str, _archived: bool) -> Result<(), MemoryError> {
        Err(MemoryError::Backend(STORE_WORDS.to_string()))
    }

    async fn set_pinned(&self, session_id: &str, pinned: bool) -> Result<(), MemoryError> {
        self.0.set_pinned(session_id, pinned).await
    }

    async fn load_transcript(&self, session_id: &str) -> Result<Vec<Message>, MemoryError> {
        self.0.load_transcript(session_id).await
    }

    async fn delete_session(&self, session_id: &str) -> Result<bool, MemoryError> {
        self.0.delete_session(session_id).await
    }

    async fn hold_session(&self, session_id: &str) -> Result<bool, MemoryError> {
        self.0.hold_session(session_id).await
    }

    fn let_go_session(&self, session_id: &str) {
        self.0.let_go_session(session_id);
    }

    fn let_go_sessions(&self, keep: Option<&str>) {
        self.0.let_go_sessions(keep);
    }

    async fn append_trace(
        &self,
        session_id: &str,
        lines: Vec<TraceLine>,
    ) -> Result<(), MemoryError> {
        self.0.append_trace(session_id, lines).await
    }

    async fn load_trace(&self, session_id: &str) -> TraceFile {
        self.0.load_trace(session_id).await
    }

    fn layout(&self, session_id: &str) -> Option<SessionLayout> {
        self.0.layout(session_id)
    }

    fn sessions_dir(&self) -> Option<PathBuf> {
        self.0.sessions_dir()
    }
}

/// The memory capability, over a store whose archive mark cannot change.
struct ArchiveFailsMemory(Arc<dyn SessionMemory>);

impl Capability for ArchiveFailsMemory {
    fn name(&self) -> &'static str {
        "memory-archive-fails"
    }

    fn provide(&self, out: &mut Provided) {
        out.provide::<dyn SessionMemory>(self.0.clone());
    }
}

/// A bundle whose session memory is `memory`.
fn bundle_over(memory: Arc<dyn SessionMemory>, workspace: &Path) -> AgentBundle {
    let model = TextModel {
        text: String::new(),
        context_window: 4_096,
        count_factor: None,
        counts: Arc::default(),
    };
    let capabilities: Vec<Arc<dyn Capability>> = vec![Arc::new(ArchiveFailsMemory(memory))];
    let agent = Arc::new(
        Runner::<CapabilityContext, String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .capabilities(capabilities)
            .build()
            .expect("test agent has a model"),
    );
    AgentBundle::new(
        agent,
        Arc::new(config::Config::default()),
        Some(ModelRef::new(ProviderName::openai(), "text-test-model")),
        None,
        vec![workspace.to_path_buf()],
    )
    .expect("test bundle has one session memory")
}

/// The session `id`, saved and archived by another lulu that then let it go
/// (that lulu's memory is returned to look with), and a bundle in `workspace`
/// whose store cannot take it out of the archive.
async fn archived_elsewhere(workspace: &Path, id: &str) -> (FileMemory, AgentBundle) {
    let records = workspace.join("session-records");
    let other = FileMemory::at(records.clone());
    other
        .save_transcript(id, &[Message::user("fix the bridge")], "m", ".")
        .await
        .unwrap();
    other.set_archived(id, true).await.unwrap();
    other.let_go_sessions(None);
    let bundle = bundle_over(Arc::new(ArchiveFails(FileMemory::at(records))), workspace);
    (other, bundle)
}

/// An archived session the store cannot take out of the archive is not
/// opened: the open fails in the restore's words, the session stays in the
/// archive, and the lock the open took for it is let go.
#[tokio::test]
async fn an_archived_session_that_cannot_be_restored_is_not_opened_and_not_held() {
    let workspace = tempfile::tempdir().expect("temp workspace");
    let id = "20260101-cannot-restore";
    let (other, bundle) = archived_elsewhere(workspace.path(), id).await;

    let Err(error) = bundle.open_session(id).await else {
        panic!("an archived session that cannot be restored is not opened");
    };
    assert_eq!(error.to_string(), format!("Restore failed: {STORE_WORDS}"));
    assert!(other.session_meta(id).await.unwrap().archived);
    assert_eq!(
        other.hold_session(id).await,
        Ok(true),
        "the lock the open took is let go"
    );
}

/// The failed restore keeps the store's error, a value a caller matches.
#[tokio::test]
async fn a_failed_restore_keeps_the_stores_error() {
    let workspace = tempfile::tempdir().expect("temp workspace");
    let id = "20260101-keeps-the-error";
    let (_other, bundle) = archived_elsewhere(workspace.path(), id).await;

    let opened = bundle.open_session(id).await;
    assert!(
        matches!(
            &opened,
            Err(SessionOpError::Restore {
                error: MemoryError::Backend(words)
            }) if words == STORE_WORDS
        ),
        "{opened:?}"
    );
}
