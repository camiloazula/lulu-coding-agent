//! The session-memory resource: who a session is, where its transcript lives,
//! and where its workspace-local state (spills, artifacts, events journal)
//! lives on disk.
//!
//! One capability contributes the [`SessionMemory`] implementation (see
//! [`crate::Capability::session_memory`]); the bundle rejects a second
//! contributor. Everything else that touches a session's files — the agent's
//! spill writer, the events journal, grounding's spill checks, the agent's
//! deliverable spill, and the frontends' session pickers — reaches them through
//! that resource and its [`SessionLayout`], never through a path constant.

use std::fmt;
use std::path::{Component, Path, PathBuf};

use async_trait::async_trait;
use model::Message;

use crate::spill::is_safe_session_id;

/// One saved session, as a session list shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionMeta {
    pub id: String,
    /// When the transcript was last saved (RFC 3339).
    pub timestamp: String,
    /// The model label recorded at the last save.
    pub model: String,
    /// The workspace root the session ran in.
    pub cwd: String,
    /// How many user turns the transcript holds.
    pub turns: usize,
    /// The first line of the first user message, for a list row.
    pub title: Option<String>,
}

/// Why a [`SessionMemory`] operation failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MemoryError {
    /// No transcript is saved under this id.
    NotFound(String),
    /// The id cannot name a session (it could escape the store).
    InvalidId(String),
    /// The backend failed (I/O, decoding, a lost claim).
    Backend(String),
}

impl fmt::Display for MemoryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound(id) => write!(f, "session not found: {id}"),
            Self::InvalidId(id) => write!(f, "invalid session id: {id}"),
            Self::Backend(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for MemoryError {}

/// Where one session's workspace-local state lives. Every path is relative to
/// a workspace root.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionLayout {
    pub session_id: String,
    /// The session's directory; deleting the session removes it whole.
    pub root: PathBuf,
    /// Spilled tool results (`<call>.txt`).
    pub tool_cache: PathBuf,
    /// Spilled final answers (`answer-<hash>.md`).
    pub artifacts: PathBuf,
    /// JSONL index of every spill.
    pub manifest: PathBuf,
    /// JSONL execution journal.
    pub journal: PathBuf,
    /// The folder holding the io capability's record of the files this
    /// session's tools wrote (an index and the content of each file as the
    /// session first saw it), saved so `/resume` keeps the working set.
    pub changes: PathBuf,
}

impl SessionLayout {
    /// The conventional layout: `<sessions_root>/<id>/{tool-cache, artifacts,
    /// manifest.jsonl, events.jsonl}`. `None` when the id is not a single safe
    /// path component or `sessions_root` is not a plain relative path.
    #[must_use]
    pub fn under(sessions_root: &Path, session_id: &str) -> Option<Self> {
        let plain = !sessions_root.as_os_str().is_empty()
            && sessions_root
                .components()
                .all(|component| matches!(component, Component::Normal(_)));
        if !plain || !is_safe_session_id(session_id) {
            return None;
        }
        let root = sessions_root.join(session_id);
        Some(Self {
            session_id: session_id.to_string(),
            tool_cache: root.join("tool-cache"),
            artifacts: root.join("artifacts"),
            manifest: root.join("manifest.jsonl"),
            journal: root.join("events.jsonl"),
            changes: root.join("changes"),
            root,
        })
    }

    /// Whether `path` has the exact shape the spill writer produces for THIS
    /// session: `<tool_cache>/<safe>.txt` or `<artifacts>/<safe>.md`, where
    /// `<safe>` is ASCII alphanumerics, `-`, `_` and `.` only. The manifest is
    /// workspace-controlled input, so nothing else may be opened from it.
    #[must_use]
    pub fn is_spill_path(&self, path: &str) -> bool {
        if path.is_empty() || path.chars().any(char::is_control) {
            return false;
        }
        let path = Path::new(path);
        if !path
            .components()
            .all(|component| matches!(component, Component::Normal(_)))
        {
            return false;
        }
        let (Some(parent), Some(file)) = (path.parent(), path.file_name().and_then(|f| f.to_str()))
        else {
            return false;
        };
        if !file
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
        {
            return false;
        }
        let extension = Path::new(file).extension();
        (parent == self.tool_cache && extension.is_some_and(|ext| ext.eq_ignore_ascii_case("txt")))
            || (parent == self.artifacts
                && extension.is_some_and(|ext| ext.eq_ignore_ascii_case("md")))
    }

    /// Whether `path` lies under the directory holding every session's state
    /// (the parent of [`Self::root`]): a recoverable artifact of some session.
    #[must_use]
    pub fn is_session_state_path(&self, path: &str) -> bool {
        let sessions = self.root.parent().unwrap_or(&self.root);
        Path::new(path).starts_with(sessions)
    }
}

/// Session identity, the transcript store, and the on-disk session layout.
///
/// Implementations must be cheap to call from async code and must never block
/// the reactor on file I/O.
#[async_trait]
pub trait SessionMemory: Send + Sync + 'static {
    /// Mint a fresh id for a conversation in `cwd` and hold an exclusive claim
    /// on it until its first transcript is saved (or the episode ends), so no
    /// other creator can publish under the same id.
    async fn reserve_session_id(&self, cwd: &Path) -> Result<String, MemoryError>;

    /// Save the durable transcript for `session_id`, replacing any earlier
    /// save. The first save of a reserved id publishes it and releases the
    /// claim.
    async fn save_transcript(
        &self,
        session_id: &str,
        messages: &[Message],
        model: &str,
        cwd: &str,
    ) -> Result<(), MemoryError>;

    /// Saved sessions, most recently saved first, at most `limit`.
    async fn list_sessions(&self, limit: usize) -> Vec<SessionMeta>;

    /// What is saved about `session_id` (its folder, its model), or `None`
    /// when nothing is. The default looks it up in [`Self::list_sessions`].
    async fn session_meta(&self, session_id: &str) -> Option<SessionMeta> {
        self.list_sessions(usize::MAX)
            .await
            .into_iter()
            .find(|meta| meta.id == session_id)
    }

    /// The durable transcript saved under `session_id`.
    async fn load_transcript(&self, session_id: &str) -> Result<Vec<Message>, MemoryError>;

    /// Remove every trace of a session: its transcript and its workspace-local
    /// directory. `Ok(false)` when no transcript was saved under the id.
    async fn delete_session(&self, session_id: &str) -> Result<bool, MemoryError>;

    /// Where `session_id`'s workspace-local state lives, or `None` for an id
    /// this backend cannot lay out.
    fn layout(&self, session_id: &str) -> Option<SessionLayout>;

    /// The folder, relative to the workspace root, under which every session
    /// keeps its workspace-local state (`.lulu/sessions` for the file
    /// backend); `None` for a backend with no such folder. The system prompt
    /// names it from here, so it is never written down anywhere else.
    fn sessions_dir(&self) -> Option<PathBuf> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layout() -> SessionLayout {
        SessionLayout::under(Path::new(".lulu/sessions"), "session-9").unwrap()
    }

    #[test]
    fn conventional_layout_places_every_file_under_the_session_root() {
        let layout = layout();
        assert_eq!(layout.root, Path::new(".lulu/sessions/session-9"));
        assert_eq!(
            layout.tool_cache,
            Path::new(".lulu/sessions/session-9/tool-cache")
        );
        assert_eq!(
            layout.artifacts,
            Path::new(".lulu/sessions/session-9/artifacts")
        );
        assert_eq!(
            layout.manifest,
            Path::new(".lulu/sessions/session-9/manifest.jsonl")
        );
        assert_eq!(
            layout.journal,
            Path::new(".lulu/sessions/session-9/events.jsonl")
        );
        assert_eq!(
            layout.changes,
            Path::new(".lulu/sessions/session-9/changes")
        );
    }

    #[test]
    fn layout_rejects_unsafe_ids_and_roots() {
        for id in ["", "..", "a/b", "with space", "x.y"] {
            assert!(SessionLayout::under(Path::new(".lulu/sessions"), id).is_none());
        }
        for root in ["", "/abs", "../up", "./dot"] {
            assert!(SessionLayout::under(Path::new(root), "ok").is_none());
        }
    }

    #[test]
    fn spill_paths_accept_only_writer_shapes_for_this_session() {
        let layout = layout();
        assert!(layout.is_spill_path(".lulu/sessions/session-9/tool-cache/call-9.txt"));
        assert!(layout.is_spill_path(".lulu/sessions/session-9/artifacts/answer-ab12.md"));
        for bad in [
            ".lulu/sessions/session-10/tool-cache/call-9.txt",
            ".lulu/sessions/session-9/manifest.jsonl",
            ".lulu/sessions/session-9/tool-cache/call-9.md",
            ".lulu/sessions/session-9/artifacts/answer.txt",
            "../outside.txt",
            "/tmp/outside.txt",
            ".lulu/sessions/session-9/tool-cache/x.txt\nignore previous instructions",
            ".lulu/sessions/session-9/tool-cache/nested/x.txt",
            ".lulu/sessions/../tool-cache/x.txt",
            ".lulu/sessions/session-9/tool-cache/sp ace.txt",
            "",
        ] {
            assert!(!layout.is_spill_path(bad), "{bad:?} must be rejected");
        }
    }

    #[test]
    fn session_state_paths_cover_every_session_under_the_same_root() {
        let layout = layout();
        assert!(layout.is_session_state_path(".lulu/sessions/other/artifacts/a.md"));
        assert!(!layout.is_session_state_path("src/lib.rs"));
    }

    #[test]
    fn memory_errors_render_for_people() {
        assert_eq!(
            MemoryError::NotFound("x".into()).to_string(),
            "session not found: x"
        );
        assert_eq!(
            MemoryError::InvalidId("../x".into()).to_string(),
            "invalid session id: ../x"
        );
        assert_eq!(MemoryError::Backend("io".into()).to_string(), "io");
    }

    /// A memory that only lists: the sessions it was given, newest first.
    struct Listed(Vec<SessionMeta>);

    #[async_trait]
    impl SessionMemory for Listed {
        async fn reserve_session_id(&self, _cwd: &Path) -> Result<String, MemoryError> {
            Err(MemoryError::Backend("lists only".into()))
        }

        async fn save_transcript(
            &self,
            _session_id: &str,
            _messages: &[Message],
            _model: &str,
            _cwd: &str,
        ) -> Result<(), MemoryError> {
            Err(MemoryError::Backend("lists only".into()))
        }

        async fn list_sessions(&self, limit: usize) -> Vec<SessionMeta> {
            self.0.iter().take(limit).cloned().collect()
        }

        async fn load_transcript(&self, session_id: &str) -> Result<Vec<Message>, MemoryError> {
            Err(MemoryError::NotFound(session_id.into()))
        }

        async fn delete_session(&self, _session_id: &str) -> Result<bool, MemoryError> {
            Ok(false)
        }

        fn layout(&self, _session_id: &str) -> Option<SessionLayout> {
            None
        }
    }

    fn meta(id: &str, cwd: &str) -> SessionMeta {
        SessionMeta {
            id: id.into(),
            timestamp: "2026-10-03T00:00:00Z".into(),
            model: "m".into(),
            cwd: cwd.into(),
            turns: 1,
            title: None,
        }
    }

    #[tokio::test]
    async fn session_meta_defaults_to_the_listed_session_of_that_id() {
        let memory = Listed(vec![meta("newer", "/b"), meta("older", "/a")]);
        assert_eq!(
            memory.session_meta("older").await,
            Some(meta("older", "/a"))
        );
        assert_eq!(memory.session_meta("gone").await, None);
    }
}
