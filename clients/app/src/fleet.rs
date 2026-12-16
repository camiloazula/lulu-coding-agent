//! The agents of the app (`app.md` §13): one per open session, all on the
//! bridge's runtime, each in its own workspace.
//!
//! An [`agent::Agent`] runs one turn at a time (the ops that arrive during
//! one wait), so two sessions can run at once only if each has an agent. A
//! session is still the memory capability's: every agent here shares the one
//! memory instance, so ids, transcripts and paths have the one owner they
//! always had, and the app adds nothing to what is saved. What an agent does
//! not share is the workspace: each gets an io capability rooted in the folder
//! of its session, then the other folders of its project when the folder is a
//! defined project's primary ([`Fleet::sources`], `docs/design/projects.md`),
//! which is how `capability-io` says where a workspace is (the process's
//! working directory is the first workspace's only by default).
//!
//! What an agent does not share, besides the workspace, is what the
//! capabilities keep per process but mean per folder or per session:
//!
//! - **MCP**: a server has one list of roots (the folders it may reach), set
//!   from the workspace the capability was bound to last. So each folder gets
//!   an MCP capability of its own ([`Fleet::mcp_for`]), with its own servers;
//!   the sessions of one folder share it. The Settings sheet drives the first
//!   folder's.
//! - **Plugins**: the plugins capability hands the MCP capability the
//!   plugins' servers, a guarded one with the way to the capability's own
//!   egress proxy. A server whose proxy is another is another server to MCP,
//!   so one plugins capability per agent would restart every plugin server
//!   of the folder (a browser plugin's Chrome) at each agent's rebuild. So the
//!   folder's MCP capability has a plugins capability beside it
//!   ([`Fleet::plugins_for`]), and the sessions of the folder share both: one
//!   proxy, one set of servers. What a plugin's hook is told of a session
//!   comes with each call, from the session's own state.
//! - **Session memory**: a memory capability holds the writer lock of each
//!   session its agent reserved, opened or saved, and lets go of them when the
//!   agent moves on or stops. Each agent has a memory capability of its own
//!   over the one store (the locks are OS locks on files in it, so the
//!   instances agree, and a session one agent holds is open to no other), and
//!   the window lists and searches through another ([`Fleet::sessions`]).
//!
//! The config an agent starts from is the user's file with the project config
//! of its own folder over it ([`agent::project_config`]): the folder the app
//! was started in has it merged at boot, any other folder is read when its
//! first agent starts, so a cloned repository's `instructions` reach sessions
//! in that repository only. What the project may not set is said in the
//! TUI's words, once, with the folder's first session ([`Started::notices`]).
//!
//! **Closing** ([`Fleet::close`]): an agent's own shutdown tears down every
//! capability in its bundle, and the MCP and plugins capabilities are shared,
//! so a closed session's agent is stopped without it: its turn is cancelled,
//! its loop ends where it stands, and only what the agent owns alone (its
//! memory capability's writer locks) is let go. The other sessions' MCP
//! servers and egress proxy keep running. A folder's own MCP and plugins
//! capabilities go when its workspace is closed ([`Fleet::forget_folder`]).

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent::capabilities_core::RecoverPoisonedLock;
use agent::capabilities_core::{Capability, Lifecycle, SessionEndReason, SessionMemory};
use agent::{Agent, AgentEvent, AgentOp, AgentTask, Config, StorageDirs};
use lulu_sdk::capabilities::plugins::PluginsCapability;
use tokio::sync::mpsc;

use crate::catalog::Catalog;
use crate::facts::Facts;
use crate::settings::Saver;

/// How long the agents get to tear down when the app quits.
const SHUTDOWN_LIMIT: Duration = Duration::from_secs(5);
/// How long a closing agent gets to end its turn before it is stopped where
/// it stands.
const SETTLE_LIMIT: Duration = Duration::from_secs(5);
/// The slash verb no capability owns, sent to a closing agent as a barrier:
/// the agent answers an op that mutates state only once it is idle, so the
/// answer says the cancelled turn is over.
const BARRIER: &str = "session-closing";

/// One started agent, and what the window shows about it.
pub struct Started {
    pub op_tx: mpsc::Sender<AgentOp>,
    pub events: mpsc::Receiver<AgentEvent>,
    /// The folder the agent works in.
    pub workspace: PathBuf,
    /// Every folder it works in, the workspace first: the project's folders as
    /// they were when it started, whatever the file says since.
    pub folders: Vec<PathBuf>,
    /// The tray's facts at the configured defaults.
    pub facts: Facts,
    /// The skills and tools the palette and Help list.
    pub catalog: Catalog,
    /// What the folder's project config tried to set and lulu ignores, in the
    /// TUI's words: given with the folder's first agent only, so a second
    /// session does not repeat them. And, with every session, why commands
    /// cannot run when the sandbox is on and refuses them
    /// (`agent::commands::sandbox::start_notice`).
    pub notices: Vec<String>,
    /// The notice that a skill or plugin command named `project` is hidden
    /// (`/project` is lulu's own), if one is: said once, with the app's start.
    pub hidden_command: Option<String>,
}

impl std::fmt::Debug for Started {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Started")
            .field("workspace", &self.workspace)
            .finish_non_exhaustive()
    }
}

/// What the agents of one folder share: its MCP capability and its plugins
/// capability, which hands the MCP one the plugins' servers.
#[derive(Clone)]
struct FolderShared {
    /// The folder, resolved.
    key: PathBuf,
    mcp: Arc<capability_mcp::McpCapability>,
    plugins: Arc<PluginsCapability>,
}

impl FolderShared {
    fn new(key: PathBuf, mcp: Arc<capability_mcp::McpCapability>) -> Self {
        Self {
            key,
            mcp,
            plugins: Arc::new(PluginsCapability::default()),
        }
    }

    /// End both: the MCP servers first, then the plugins' egress proxy, its
    /// `async` hooks and their `session_end`. A capability an agent already
    /// ended is ended again for nothing.
    async fn shutdown(&self) {
        Lifecycle::shutdown(self.mcp.as_ref(), SessionEndReason::AgentShutdown).await;
        Lifecycle::shutdown(self.plugins.as_ref(), SessionEndReason::AgentShutdown).await;
    }
}

/// An agent running: its way in, the task that is its loop, and the memory
/// capability it owns alone.
struct Running {
    op_tx: mpsc::Sender<AgentOp>,
    /// The folder it works in, resolved.
    key: PathBuf,
    task: AgentTask,
    memory: Arc<capability_memory::MemoryCapability>,
}

/// The agents, and the folders an agent is being started in: one lock for
/// both, so that a folder is never forgotten between a start's beginning and
/// its agent's registering.
#[derive(Default)]
struct AgentRegistry {
    agents: Vec<Running>,
    starting: Vec<PathBuf>,
}

/// A start in a folder, counted until it ends.
struct FolderStart {
    registry: Arc<Mutex<AgentRegistry>>,
    key: PathBuf,
}

impl Drop for FolderStart {
    fn drop(&mut self) {
        let mut registry = self.registry.lock().recover_poisoned();
        if let Some(at) = registry.starting.iter().position(|key| *key == self.key) {
            registry.starting.remove(at);
        }
    }
}

/// What starts another agent: the instances every agent shares, the config
/// to start from, and the tasks of the agents started.
#[derive(Clone)]
pub struct Fleet {
    /// The window's own, for listing, searching and loading.
    memory: Arc<capability_memory::MemoryCapability>,
    /// What the agents of each folder an agent works in share, by the folder
    /// resolved; the first folder's MCP capability is the Settings sheet's.
    folders: Arc<Mutex<Vec<FolderShared>>>,
    saver: Arc<Saver>,
    storage: StorageDirs,
    /// The folder the app started in, resolved: its project config is the
    /// merged document's.
    first: PathBuf,
    registry: Arc<Mutex<AgentRegistry>>,
    /// The folders whose project notices were given already, for as long as
    /// their workspace stays open.
    told: Arc<Mutex<HashSet<PathBuf>>>,
    /// Held for reading by every close while it runs, so that quitting waits
    /// for the closes in progress (each saves a cancelled turn and releases
    /// claims).
    closes: Arc<tokio::sync::RwLock<()>>,
}

impl std::fmt::Debug for Fleet {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("Fleet")
    }
}

impl Fleet {
    /// The fleet of an app started in `first`, whose MCP capability is `mcp`
    /// and whose project config the saver holds.
    pub fn new(
        memory: Arc<capability_memory::MemoryCapability>,
        mcp: Arc<capability_mcp::McpCapability>,
        saver: Arc<Saver>,
        storage: StorageDirs,
        first: &std::path::Path,
    ) -> Self {
        let first = crate::directory::resolve(first);
        saver.set_project_folder(first.clone());
        Self {
            memory,
            folders: Arc::new(Mutex::new(vec![FolderShared::new(first.clone(), mcp)])),
            saver,
            storage,
            // The first folder's notices came with the start (`boot`).
            told: Arc::new(Mutex::new(HashSet::from([first.clone()]))),
            first,
            registry: Arc::new(Mutex::new(AgentRegistry::default())),
            closes: Arc::new(tokio::sync::RwLock::new(())),
        }
    }

    /// The MCP capability of the folder `key` (resolved): the one the folder's
    /// agents share.
    pub fn mcp_for(&self, key: &std::path::Path) -> Arc<capability_mcp::McpCapability> {
        self.shared_for(key, |shared| Arc::clone(&shared.mcp))
    }

    /// The plugins capability of the folder `key` (resolved): the one the
    /// folder's agents share. It hands the folder's MCP capability the
    /// plugins' servers, a guarded one with the way to its egress proxy, so
    /// one per agent would hand the shared MCP capability another proxy at
    /// each agent's rebuild, and it would restart every plugin server of the
    /// folder (a browser plugin's Chrome among them).
    pub fn plugins_for(&self, key: &std::path::Path) -> Arc<PluginsCapability> {
        self.shared_for(key, |shared| Arc::clone(&shared.plugins))
    }

    /// What `pick` takes from the folder `key`'s shared capabilities, made
    /// the first time the folder is asked for.
    fn shared_for<T>(&self, key: &std::path::Path, pick: impl FnOnce(&FolderShared) -> T) -> T {
        let mut folders = self.folders.lock().recover_poisoned();
        if let Some(shared) = folders.iter().find(|shared| shared.key == key) {
            return pick(shared);
        }
        let shared = FolderShared::new(key.to_path_buf(), capability_mcp::McpCapability::shared());
        let picked = pick(&shared);
        folders.push(shared);
        picked
    }

    /// The config an agent working in `workspace` (`key` resolved) starts
    /// from, and the notices for what the folder's project config may not set,
    /// when the folder has not been told them since it was opened. The first
    /// folder's config was read at boot and is the saver's merged one; any
    /// other's is read now, off the window's thread, over the user's own file.
    /// The notices name the file as the folder was reached.
    async fn config_for(
        &self,
        key: &std::path::Path,
        workspace: &std::path::Path,
    ) -> anyhow::Result<(Config, Vec<String>)> {
        let told = self.told.lock().recover_poisoned().contains(key);
        let first = key == self.first;
        if first && told {
            return Ok((self.saver.config_in(key), Vec::new()));
        }
        let (folder, global) = (workspace.to_path_buf(), self.saver.global());
        let read = tokio::task::spawn_blocking(move || {
            agent::project_config::read_folder(&folder, &global)
        })
        .await?;
        if !first {
            self.saver.set_project(key.to_path_buf(), read.file);
        }
        let notices = if told { Vec::new() } else { read.notices };
        Ok((self.saver.config_in(key), notices))
    }

    fn begin(&self, key: &std::path::Path) -> FolderStart {
        self.registry
            .lock()
            .recover_poisoned()
            .starting
            .push(key.to_path_buf());
        FolderStart {
            registry: Arc::clone(&self.registry),
            key: key.to_path_buf(),
        }
    }

    /// The folders an agent started in `workspace` works in
    /// (`docs/design/projects.md`): `workspace` first, then the other folders
    /// of its project, found in the user's own file by its primary
    /// (`agent::project`). A folder no project names is itself alone.
    #[must_use]
    pub fn sources(&self, workspace: &std::path::Path) -> Vec<PathBuf> {
        agent::project::Project::find(&self.saver.global(), workspace).sources(workspace)
    }

    /// Build an agent that works in `workspace` and start it. Call on the
    /// bridge's runtime: the agent spawns its loop there. The bundle is built
    /// on a thread of its own (it reads files and starts processes).
    pub async fn start(&self, workspace: PathBuf) -> anyhow::Result<Started> {
        let io = lulu_sdk::capabilities::io::LocalIo::with_workspace(self.sources(&workspace))
            .map_err(|error| anyhow::anyhow!("{}: {error}", workspace.display()))?;
        let key = crate::directory::resolve(&workspace);
        // Counted until this ends, so closing the workspace meanwhile does not
        // forget what this agent is about to use.
        let _starting = self.begin(&key);
        let (config, notices) = self.config_for(&key, &workspace).await?;
        let memory = Arc::new(capability_memory::MemoryCapability::in_storage(
            &self.storage,
        ));
        // Both from one look, so they are the same folder entry's.
        let held = self.shared_for(&key, FolderShared::clone);
        let shared: [Arc<dyn Capability>; 4] =
            [memory.clone(), held.mcp, held.plugins, Arc::new(io)];
        let registry = Arc::new(lulu_sdk::capabilities::registry(shared));
        let options = agent::BundleOptions {
            config: Some(config),
            registry: Some(registry),
            storage: Some(self.storage.clone()),
            // Where an MCP server's secret is read as it spawns: the keyring
            // the provider keys are kept in.
            secret_store: Some(self.saver.credentials()),
            ..agent::BundleOptions::default()
        };
        let (reply, built) = tokio::sync::oneshot::channel();
        std::thread::Builder::new()
            .name("lulu-app-boot".to_string())
            .spawn(move || {
                let _ = reply.send(agent::panics::catch(|| agent::build_bundle(options)));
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
        let folders = bundle.workspace_dirs().to_vec();
        // A session that cannot run a command says so every time it starts,
        // not once a folder: it is the session's, not the project file's.
        let mut notices = notices;
        notices.extend(agent::commands::sandbox::start_notice(
            &bundle.config,
            &folders,
        ));
        let folder = folders.first().cloned().unwrap_or(workspace);
        let facts = Facts::new((*bundle.config).clone(), bundle.model.clone());
        let hidden_command = agent::project::hidden_command_notice(&bundle.slash_commands(""));
        let catalog = Catalog::of(&bundle);
        let (op_tx, events, task) = Agent::new(bundle).start();
        self.saver.add_agent(op_tx.clone(), key.clone());
        // Told only now that it started: a start that fails says it again.
        self.told.lock().recover_poisoned().insert(key.clone());
        self.registry
            .lock()
            .recover_poisoned()
            .agents
            .push(Running {
                op_tx: op_tx.clone(),
                key,
                task,
                memory,
            });
        Ok(Started {
            op_tx,
            events,
            workspace: folder,
            folders,
            facts,
            catalog,
            notices,
            hidden_command,
        })
    }

    /// Stop the agent on `op_tx` and leave everything it shares running.
    ///
    /// A turn running is cancelled first and waited for (for [`SETTLE_LIMIT`]
    /// at most), then the agent's loop is ended where it stands. The agent's
    /// own shutdown is not used: it would tear down the MCP and plugins
    /// capabilities the other sessions run on. What the agent owns alone, its
    /// memory capability's writer locks, is let go. The session itself stays
    /// the memory capability's, saved as it was.
    pub async fn close(&self, op_tx: &mpsc::Sender<AgentOp>) {
        // Quitting waits for this to end (`shutdown`).
        let _closing = self.closes.read().await;
        let running = {
            let mut registry = self.registry.lock().recover_poisoned();
            registry
                .agents
                .iter()
                .position(|known| known.op_tx.same_channel(op_tx))
                .map(|at| registry.agents.remove(at))
        };
        self.saver.remove_agent(op_tx);
        let Some(Running {
            task, memory, key, ..
        }) = running
        else {
            return;
        };
        let _ = op_tx.send(AgentOp::Cancel).await;
        let (reply, answer) = tokio::sync::oneshot::channel();
        let barrier = AgentOp::Slash {
            session_id: String::new(),
            verb: BARRIER.to_string(),
            arg: String::new(),
            reply,
        };
        if op_tx.send(barrier).await.is_ok() {
            let _ = tokio::time::timeout(SETTLE_LIMIT, answer).await;
        }
        // Stopped, not asked to shut down: see above.
        task.abort();
        let _ = task.await;
        if tokio::time::timeout(
            SHUTDOWN_LIMIT,
            Lifecycle::shutdown(memory.as_ref(), SessionEndReason::AgentShutdown),
        )
        .await
        .is_err()
        {
            tracing::warn!("a closed agent's memory capability did not release in time");
        }
        // A worktree is a folder of its own to the fleet (its MCP servers
        // have its roots, its project config is read from it) that no
        // workspace in the sidebar closes: it is forgotten with its last agent.
        if key != self.first && agent::worktree::of_cwd(&key).is_some() {
            self.forget_folder(&key).await;
        }
    }

    /// The workspace `key` (resolved) is closed: when it has no agent running
    /// or being started (it may have been opened again while its sessions were
    /// settling), its project config is forgotten, it will be told its notices
    /// again when it is reopened, and its MCP and plugins capabilities are
    /// forgotten, its servers and egress proxy stopped, unless it is the first
    /// folder's (the Settings sheet drives that one).
    pub async fn forget_folder(&self, key: &std::path::Path) {
        let shared = {
            let registry = self.registry.lock().recover_poisoned();
            if registry.agents.iter().any(|running| running.key == key)
                || registry.starting.iter().any(|starting| starting == key)
            {
                return;
            }
            self.saver.forget_folder(key);
            self.told.lock().recover_poisoned().remove(key);
            if key == self.first {
                return;
            }
            let mut folders = self.folders.lock().recover_poisoned();
            folders
                .iter()
                .position(|shared| shared.key == key)
                .map(|at| folders.remove(at))
        };
        if let Some(shared) = shared {
            if tokio::time::timeout(SHUTDOWN_LIMIT, shared.shutdown())
                .await
                .is_err()
            {
                tracing::warn!("a closed workspace's MCP servers and plugins did not stop in time");
            }
        }
    }

    /// How many agents are running: started and not closed.
    #[must_use]
    pub fn running(&self) -> usize {
        self.registry.lock().recover_poisoned().agents.len()
    }

    /// The memory capability's sessions.
    pub fn sessions(&self) -> Arc<dyn SessionMemory> {
        self.memory.session_memory()
    }

    /// Ask every agent started to tear down and wait for them, for
    /// [`SHUTDOWN_LIMIT`] at most each; past it the loop is stopped where it
    /// is. Then end every folder's MCP and plugins capabilities, for
    /// [`SHUTDOWN_LIMIT`] at most in all.
    pub async fn shutdown(&self) {
        // A close in progress saves its cancelled turn and releases its claims
        // first (it is bounded: a turn settles in five seconds at most).
        let _ = tokio::time::timeout(SETTLE_LIMIT + SHUTDOWN_LIMIT, self.closes.write()).await;
        let agents: Vec<Running> =
            std::mem::take(&mut self.registry.lock().recover_poisoned().agents);
        for running in &agents {
            running.task.request_shutdown();
        }
        for Running { task, .. } in agents {
            let abort = task.abort_handle();
            if tokio::time::timeout(SHUTDOWN_LIMIT, task).await.is_err() {
                tracing::warn!("an agent did not stop in time; stopping it");
                abort.abort();
            }
        }
        // The agents' own shutdown reaches the MCP and plugins capabilities
        // they run on, but a folder with no agent left (every session closed)
        // has nobody to end its servers, a browser plugin's and its Chrome
        // included, or its egress proxy: the fleet holds them, so it ends them,
        // as quitting does. A capability an agent already ended is ended again
        // for nothing.
        let folders: Vec<FolderShared> = self.folders.lock().recover_poisoned().clone();
        let ending = futures::future::join_all(folders.iter().map(FolderShared::shutdown));
        if tokio::time::timeout(SHUTDOWN_LIMIT, ending).await.is_err() {
            tracing::warn!("the MCP servers and plugins did not stop in time");
        }
    }
}

#[cfg(test)]
mod tests;
