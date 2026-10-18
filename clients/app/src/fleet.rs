//! The agents of the app (`app.md` §13): one per open session, all on the
//! bridge's runtime, each in its own workspace.
//!
//! An [`agent::Agent`] runs one turn at a time (the ops that arrive during
//! one wait), so two sessions can run at once only if each has an agent. A
//! session is still the memory capability's: every agent here shares the one
//! memory instance, so ids, transcripts and paths have the one owner they
//! always had, and the app adds nothing to what is saved. What an agent does
//! not share is the workspace: each gets an io capability rooted in the folder
//! of its session, which is how `capability-io` says where a workspace is (the
//! process's working directory is the first workspace's only by default).
//!
//! The config an agent starts from is the one the Settings window and the
//! tray save to ([`Saver::config`]): the user's file with the project config
//! the app was started in. A second workspace's own `.lulu/config.yaml` is not
//! read yet (`app.md` §13).

use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use agent::capabilities_core::{Capability, CodeIntelligence, SessionMemory};
use agent::{Agent, AgentEvent, AgentOp, AgentTask, StorageDirs};
use tokio::sync::mpsc;

use crate::catalog::Catalog;
use crate::facts::Facts;
use crate::settings::Saver;

/// How long the agents get to tear down when the app quits.
const SHUTDOWN_LIMIT: Duration = Duration::from_secs(5);

/// One started agent, and what the window shows about it.
pub struct Started {
    pub op_tx: mpsc::Sender<AgentOp>,
    pub events: mpsc::Receiver<AgentEvent>,
    /// The folder the agent works in.
    pub workspace: PathBuf,
    /// The tray's facts at the configured defaults.
    pub facts: Facts,
    /// The skills and tools the palette and Help list.
    pub catalog: Catalog,
    /// What the workspace's code capability can say about the repository, for
    /// the empty session's starters.
    pub code: Option<Arc<dyn CodeIntelligence>>,
}

impl std::fmt::Debug for Started {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Started")
            .field("workspace", &self.workspace)
            .finish_non_exhaustive()
    }
}

/// What starts another agent: the instances every agent shares, the config
/// to start from, and the tasks of the agents started.
#[derive(Clone)]
pub struct Fleet {
    memory: Arc<capability_memory::MemoryCapability>,
    mcp: Arc<capability_mcp::McpCapability>,
    browser: Arc<capability_browser::BrowserCapability>,
    saver: Arc<Saver>,
    storage: StorageDirs,
    tasks: Arc<Mutex<Vec<AgentTask>>>,
}

impl std::fmt::Debug for Fleet {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Fleet")
    }
}

impl Fleet {
    pub fn new(
        memory: Arc<capability_memory::MemoryCapability>,
        mcp: Arc<capability_mcp::McpCapability>,
        browser: Arc<capability_browser::BrowserCapability>,
        saver: Arc<Saver>,
        storage: StorageDirs,
    ) -> Self {
        Self {
            memory,
            mcp,
            browser,
            saver,
            storage,
            tasks: Arc::new(Mutex::new(Vec::new())),
        }
    }

    /// Build an agent that works in `workspace` and start it. Call on the
    /// bridge's runtime: the agent spawns its loop there. The bundle is built
    /// on a thread of its own (it reads files and starts processes).
    pub async fn start(&self, workspace: PathBuf) -> anyhow::Result<Started> {
        let io = lulu_sdk::capabilities::io::LocalIo::with_workspace(vec![workspace.clone()])
            .map_err(|error| anyhow::anyhow!("{}: {error}", workspace.display()))?;
        let shared: [Arc<dyn Capability>; 4] = [
            self.memory.clone(),
            self.mcp.clone(),
            self.browser.clone(),
            Arc::new(io),
        ];
        let registry = Arc::new(lulu_sdk::capabilities::registry(shared));
        let options = agent::BuildAgentOptions {
            config: Some(self.saver.config()),
            registry: Some(registry),
            storage: Some(self.storage.clone()),
            ..agent::BuildAgentOptions::default()
        };
        let (reply, built) = tokio::sync::oneshot::channel();
        std::thread::Builder::new()
            .name("lulu-app-boot".to_string())
            .spawn(move || {
                let _ = reply.send(agent::panics::catch(|| agent::build_agent(options)));
            })?;
        let bundle = built
            .await?
            .map_err(|payload| {
                anyhow::anyhow!(
                    "building the agent panicked: {}",
                    crate::bridge::panic_message(payload.as_ref())
                )
            })?
            .map_err(|error| anyhow::anyhow!("cannot build the agent: {error}"))?;
        let folder = bundle
            .workspace_dirs()
            .first()
            .cloned()
            .unwrap_or(workspace);
        let facts = Facts::new((*bundle.config).clone(), bundle.model.clone());
        let catalog = Catalog::of(&bundle);
        let code = bundle.code_intelligence();
        let (op_tx, events, task) = Agent::new(bundle).start();
        self.tasks
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(task);
        Ok(Started {
            op_tx,
            events,
            workspace: folder,
            facts,
            catalog,
            code,
        })
    }

    /// The memory capability's sessions.
    pub fn sessions(&self) -> Arc<dyn SessionMemory> {
        self.memory.handle()
    }

    /// Ask every agent started to tear down and wait for them, for
    /// [`SHUTDOWN_LIMIT`] at most each; past it the loop is stopped where it
    /// is.
    pub async fn shutdown(&self) {
        let tasks: Vec<AgentTask> =
            std::mem::take(&mut *self.tasks.lock().unwrap_or_else(PoisonError::into_inner));
        for task in &tasks {
            task.request_shutdown();
        }
        for task in tasks {
            let abort = task.abort_handle();
            if tokio::time::timeout(SHUTDOWN_LIMIT, task).await.is_err() {
                tracing::warn!("an agent did not stop in time; stopping it");
                abort.abort();
            }
        }
    }
}
