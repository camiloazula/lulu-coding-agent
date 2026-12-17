//! The threads an editor opened: which one was opened last, the folder
//! each works in, and the workspace's folders.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex};

use agent::model::Message;
use agent::sessions::SessionOpError;
use agent::turn::trace::Recorded;

use super::history::history_updates;
use super::{
    AcpState, AgentOp, AskError, AvailableCommand, Client, ConnectionTo, Result, SessionId,
};

#[derive(Clone)]
pub(crate) struct ActiveSession {
    pub(crate) id: SessionId,
    pub(crate) client: ConnectionTo<Client>,
    /// The session-memory id this thread's turns run in: the thread's own id
    /// unless `/session load <id>` pointed the thread at another saved
    /// conversation. Every agent op for the thread names it.
    pub(crate) conversation: String,
    /// The working directory the editor opened the thread in, where a
    /// replacement conversation id is reserved.
    pub(crate) cwd: std::path::PathBuf,
}

/// The threads the editor opened. Each field keeps its own lock.
pub(crate) struct Threads {
    /// The number the next thread's id is minted from when the store
    /// cannot reserve one.
    pub(crate) next_session: AtomicU64,
    /// The latest editor session to which live command-catalog changes should
    /// be advertised. The agent event router owns no protocol handler, so it
    /// uses this cloneable connection to publish updates directly.
    pub(crate) active_session: Arc<StdMutex<Option<ActiveSession>>>,
    /// The folder each thread was opened in, by thread id: what its own `!cmd`
    /// runs in. The active session is only the last one opened, so it cannot
    /// say where another thread's command runs.
    pub(crate) thread_folders: StdMutex<BTreeMap<String, std::path::PathBuf>>,
    /// The agent's workspace folders ([`crate::ServeConfig::workspace_dirs`]).
    pub(crate) workspace_dirs: StdMutex<Vec<std::path::PathBuf>>,
}

impl Threads {
    /// No thread yet; the first minted id is numbered 1.
    pub(crate) fn new() -> Self {
        Self {
            next_session: AtomicU64::new(1),
            active_session: Arc::new(StdMutex::new(None)),
            thread_folders: StdMutex::new(BTreeMap::new()),
            workspace_dirs: StdMutex::new(Vec::new()),
        }
    }
}

impl AcpState {
    /// Mint a fresh ACP session id and advertise lulu's headless slash
    /// commands to the client (populating the `/` menu). The id is opaque.
    /// No session boundary runs: a freshly minted id has no history and no
    /// state yet, and the agent's global `NewSession` would reset every
    /// other open thread too (its settings, and any turn it is running).
    pub(crate) async fn new_session(
        &self,
        cwd: &std::path::Path,
    ) -> (SessionId, Vec<AvailableCommand>) {
        // The session id is the one the conversation will be saved under,
        // so the editor can hand it back to `session/load` after a restart.
        let id = SessionId::from(self.mint_conversation_id(cwd).await);
        // A new thread has chosen nothing yet: the configured defaults.
        let commands = self.refresh_commands("").await;
        // The model picker lists what the endpoint offers, not only what
        // the config names; asked once here, within the same budget the
        // agent's metadata probe uses, so a dead endpoint costs seconds.
        self.refresh_live_models().await;
        (id, commands)
    }

    /// A new conversation id reserved in the store under `cwd`. When the
    /// store cannot reserve one, the conversation is still usable, only not
    /// reopenable.
    pub(crate) async fn mint_conversation_id(&self, cwd: &std::path::Path) -> String {
        let n = self.threads.next_session.fetch_add(1, Ordering::Relaxed);
        match self.reserve_session_id(cwd).await {
            Ok(id) => id,
            Err(error) => {
                tracing::warn!(%error, "no persistent session id; the session cannot be reopened");
                format!("lulu-{n}")
            }
        }
    }

    async fn reserve_session_id(
        &self,
        cwd: &std::path::Path,
    ) -> Result<String, AskError<SessionOpError>> {
        self.ask_for(|reply| AgentOp::ReserveSessionId {
            cwd: cwd.to_string_lossy().into_owned(),
            reply,
        })
        .await
    }

    /// Run the agent's session boundary for `conversation` alone (fresh
    /// capability state, settings back at their defaults) without loading
    /// anything: a thread reopened under an id the store never saved starts
    /// empty, and its turns save under that id. Other threads keep theirs.
    pub(crate) async fn reset_agent_session(&self, conversation: &str) -> Result<(), AskError> {
        self.session_boundary(conversation, async {
            self.ask(|reply| AgentOp::ResetSession {
                session_id: conversation.to_string(),
                reply,
            })
            .await
        })
        .await
    }

    /// Check a saved session reads and run the agent's session boundary for
    /// it alone; other threads keep their state. The agent stores nothing:
    /// the caller decides which thread names it.
    /// The words of taking the session out of the archive when it was
    /// archived (the agent's load does it).
    pub(crate) async fn load_agent_session(
        &self,
        session_id: &str,
    ) -> Result<Option<String>, AskError<SessionOpError>> {
        self.session_boundary(session_id, async {
            self.ask_for(|reply| AgentOp::LoadSession {
                session_id: session_id.to_string(),
                reply,
            })
            .await
        })
        .await
    }

    pub(crate) fn activate_session(
        &self,
        session_id: SessionId,
        cwd: std::path::PathBuf,
        client: ConnectionTo<Client>,
    ) {
        if let Ok(mut folders) = self.threads.thread_folders.lock() {
            folders.insert(session_id.0.to_string(), cwd.clone());
        }
        if let Ok(mut active) = self.threads.active_session.lock() {
            let conversation = session_id.0.to_string();
            *active = Some(ActiveSession {
                id: session_id,
                client,
                conversation,
                cwd,
            });
        }
    }

    /// The folder thread `session_id` was opened in, as the editor named it: where
    /// its own `!cmd` runs, whichever thread was opened last.
    pub(crate) fn cwd_for(&self, session_id: &SessionId) -> Option<std::path::PathBuf> {
        self.threads
            .thread_folders
            .lock()
            .ok()
            .and_then(|folders| folders.get(session_id.0.as_ref()).cloned())
    }

    /// The directory the active thread was opened in.
    pub(crate) fn active_cwd(&self) -> Option<std::path::PathBuf> {
        self.threads
            .active_session
            .lock()
            .ok()
            .and_then(|active| active.as_ref().map(|active| active.cwd.clone()))
    }

    /// The folders this server works in: the agent's workspace folders and the
    /// folder of every thread an editor opened (the active thread's included:
    /// `activate_session` records it there as it makes the thread active).
    pub(crate) fn working_folders(&self) -> Vec<std::path::PathBuf> {
        let mut folders = self
            .threads
            .workspace_dirs
            .lock()
            .map(|held| held.clone())
            .unwrap_or_default();
        if let Ok(threads) = self.threads.thread_folders.lock() {
            folders.extend(threads.values().cloned());
        }
        folders
    }

    /// The session-memory id the agent ops for thread `session_id` name: the
    /// conversation the active thread was pointed at, else the thread id.
    pub(crate) fn conversation_for(&self, session_id: &SessionId) -> String {
        self.threads
            .active_session
            .lock()
            .ok()
            .and_then(|active| {
                active
                    .as_ref()
                    .filter(|active| active.id == *session_id)
                    .map(|active| active.conversation.clone())
            })
            .unwrap_or_else(|| session_id.0.to_string())
    }

    /// The active thread's conversation, or empty before any session opens.
    /// Settings ops name it so the agent republishes the right gauge.
    pub(crate) fn active_conversation(&self) -> String {
        self.threads
            .active_session
            .lock()
            .ok()
            .and_then(|active| active.as_ref().map(|active| active.conversation.clone()))
            .unwrap_or_default()
    }

    /// Point the active thread's turns at the saved conversation
    /// `session_id` (`/session load`). Returns the conversation it left, when
    /// there was one and it is another.
    pub(crate) fn switch_conversation(&self, session_id: &str) -> Option<String> {
        let mut active = self.threads.active_session.lock().ok()?;
        let active = active.as_mut()?;
        let left = std::mem::replace(&mut active.conversation, session_id.to_string());
        (left != session_id).then_some(left)
    }

    /// Hold the boot's one-time notices for the first reply.
    pub(crate) fn set_workspace_dirs(&self, dirs: Vec<std::path::PathBuf>) {
        if let Ok(mut held) = self.threads.workspace_dirs.lock() {
            *held = dirs;
        }
    }

    /// The folders `/skills` acts in for thread `session_id`: the agent's own; a
    /// server started without them (the protocol tests) reads the folder
    /// the thread was opened in.
    pub(crate) fn skills_folders(&self, session_id: &SessionId) -> Vec<std::path::PathBuf> {
        let held = self
            .threads
            .workspace_dirs
            .lock()
            .map(|held| held.clone())
            .unwrap_or_default();
        if !held.is_empty() {
            return held;
        }
        self.cwd_for(session_id)
            .or_else(|| std::env::current_dir().ok())
            .into_iter()
            .collect()
    }

    /// Send the reopened session's transcript to the client, its turns as
    /// `recorded` keeps what they did. Its diffs' paths are made absolute
    /// against `saved_cwd`, the folder the session ran in, when it is known;
    /// else against the active one.
    pub(super) fn replay_history(
        &self,
        cx: &ConnectionTo<Client>,
        session_id: &SessionId,
        messages: &[Message],
        saved_cwd: Option<&std::path::Path>,
        recorded: &Recorded,
    ) -> Result<()> {
        let cwd = saved_cwd
            .map(std::path::Path::to_path_buf)
            .or_else(|| self.active_cwd());
        for update in history_updates(messages, cwd.as_deref(), recorded) {
            self.chunk(cx, session_id, update)?;
        }
        Ok(())
    }
}
