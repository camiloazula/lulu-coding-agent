//! The threads an editor opened: which one was opened last, the folder
//! each works in, and the workspace's folders.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::AtomicU64;
use std::sync::{Arc, Mutex as StdMutex};

use super::{Client, ConnectionTo, SessionId};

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
    pub(crate) cwd: PathBuf,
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
    pub(crate) thread_folders: StdMutex<BTreeMap<String, PathBuf>>,
    /// The agent's workspace folders ([`crate::ServeConfig::workspace_dirs`]).
    pub(crate) workspace_dirs: StdMutex<Vec<PathBuf>>,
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
