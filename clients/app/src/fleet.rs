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
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use agent::capabilities_core::{Capability, CodeIntelligence, SessionEndReason, SessionMemory};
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
    /// The tray's facts at the configured defaults.
    pub facts: Facts,
    /// The skills and tools the palette and Help list.
    pub catalog: Catalog,
    /// What the workspace's code capability can say about the repository, for
    /// the empty session's starters.
    pub code: Option<Arc<dyn CodeIntelligence>>,
    /// What the folder's project config tried to set and lulu ignores, in the
    /// TUI's words: given with the folder's first agent only, so a second
    /// session does not repeat them.
    pub notices: Vec<String>,
}

impl std::fmt::Debug for Started {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Started")
            .field("workspace", &self.workspace)
            .finish_non_exhaustive()
    }
}

/// What the agents of one folder share: its MCP capability and its plugins
/// capability, which hands the MCP one the plugins' servers.
#[derive(Clone)]
struct Shared {
    /// The folder, resolved.
    key: PathBuf,
    mcp: Arc<capability_mcp::McpCapability>,
    plugins: Arc<PluginsCapability>,
}

impl Shared {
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
        self.mcp.shutdown(SessionEndReason::AgentShutdown).await;
        self.plugins.shutdown(SessionEndReason::AgentShutdown).await;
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
struct Registry {
    agents: Vec<Running>,
    starting: Vec<PathBuf>,
}

/// A start in a folder, counted until it ends.
struct Starting {
    registry: Arc<Mutex<Registry>>,
    key: PathBuf,
}

impl Drop for Starting {
    fn drop(&mut self) {
        let mut registry = self.registry.lock().unwrap_or_else(PoisonError::into_inner);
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
    folders: Arc<Mutex<Vec<Shared>>>,
    saver: Arc<Saver>,
    storage: StorageDirs,
    /// The folder the app started in, resolved: its project config is the
    /// merged document's.
    first: PathBuf,
    registry: Arc<Mutex<Registry>>,
    /// The folders whose project notices were given already, for as long as
    /// their workspace stays open.
    told: Arc<Mutex<HashSet<PathBuf>>>,
    /// Held for reading by every close while it runs, so that quitting waits
    /// for the closes in progress (each saves a cancelled turn and releases
    /// claims).
    closes: Arc<tokio::sync::RwLock<()>>,
}

impl std::fmt::Debug for Fleet {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Fleet")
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
            folders: Arc::new(Mutex::new(vec![Shared::new(first.clone(), mcp)])),
            saver,
            storage,
            // The first folder's notices came with the start (`boot`).
            told: Arc::new(Mutex::new(HashSet::from([first.clone()]))),
            first,
            registry: Arc::new(Mutex::new(Registry::default())),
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
    fn shared_for<T>(&self, key: &std::path::Path, pick: impl FnOnce(&Shared) -> T) -> T {
        let mut folders = self.folders.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(shared) = folders.iter().find(|shared| shared.key == key) {
            return pick(shared);
        }
        let shared = Shared::new(key.to_path_buf(), capability_mcp::register());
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
        let told = self
            .told
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .contains(key);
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

    fn begin(&self, key: &std::path::Path) -> Starting {
        self.registry
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .starting
            .push(key.to_path_buf());
        Starting {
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
        let held = self.shared_for(&key, Shared::clone);
        let shared: [Arc<dyn Capability>; 4] =
            [memory.clone(), held.mcp, held.plugins, Arc::new(io)];
        let registry = Arc::new(lulu_sdk::capabilities::registry(shared));
        let options = agent::BuildAgentOptions {
            config: Some(config),
            registry: Some(registry),
            storage: Some(self.storage.clone()),
            // Where an MCP server's secret is read as it spawns: the keyring
            // the provider keys are kept in.
            secret_store: Some(self.saver.credentials()),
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
        self.saver.add_agent(op_tx.clone(), key.clone());
        // Told only now that it started: a start that fails says it again.
        self.told
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(key.clone());
        self.registry
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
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
            facts,
            catalog,
            code,
            notices,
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
            let mut registry = self.registry.lock().unwrap_or_else(PoisonError::into_inner);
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
            memory.shutdown(SessionEndReason::AgentShutdown),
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
            let registry = self.registry.lock().unwrap_or_else(PoisonError::into_inner);
            if registry.agents.iter().any(|running| running.key == key)
                || registry.starting.iter().any(|starting| starting == key)
            {
                return;
            }
            self.saver.forget_folder(key);
            self.told
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .remove(key);
            if key == self.first {
                return;
            }
            let mut folders = self.folders.lock().unwrap_or_else(PoisonError::into_inner);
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
        self.registry
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .agents
            .len()
    }

    /// The memory capability's sessions.
    pub fn sessions(&self) -> Arc<dyn SessionMemory> {
        self.memory.handle()
    }

    /// Ask every agent started to tear down and wait for them, for
    /// [`SHUTDOWN_LIMIT`] at most each; past it the loop is stopped where it
    /// is. Then end every folder's MCP and plugins capabilities, for
    /// [`SHUTDOWN_LIMIT`] at most in all.
    pub async fn shutdown(&self) {
        // A close in progress saves its cancelled turn and releases its claims
        // first (it is bounded: a turn settles in five seconds at most).
        let _ = tokio::time::timeout(SETTLE_LIMIT + SHUTDOWN_LIMIT, self.closes.write()).await;
        let agents: Vec<Running> = std::mem::take(
            &mut self
                .registry
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .agents,
        );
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
        let folders: Vec<Shared> = self
            .folders
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        let ending = futures::future::join_all(folders.iter().map(Shared::shutdown));
        if tokio::time::timeout(SHUTDOWN_LIMIT, ending).await.is_err() {
            tracing::warn!("the MCP servers and plugins did not stop in time");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fleet(first: &std::path::Path) -> Fleet {
        let dir = tempfile::tempdir().unwrap();
        let storage = StorageDirs::at(dir.path());
        let saver = Arc::new(Saver::new(
            Config::default(),
            Config::default(),
            agent::config_writer::ConfigWriter::new(dir.path().join("config.yaml")),
        ));
        Fleet::new(
            Arc::new(capability_memory::MemoryCapability::in_storage(&storage)),
            capability_mcp::register(),
            saver,
            storage,
            first,
        )
    }

    /// An MCP server asks for its roots from one list, set by whichever agent
    /// bound the capability last: two workspaces on one capability would hand
    /// each folder's servers the other's folder.
    #[test]
    fn each_folder_has_its_own_mcp_capability_and_its_sessions_share_it() {
        let here = tempfile::tempdir().unwrap();
        let (a, b) = (here.path().join("a"), here.path().join("b"));
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        let fleet = fleet(&a);
        let (key_a, key_b) = (crate::directory::resolve(&a), crate::directory::resolve(&b));
        let first = fleet.mcp_for(&key_a);
        assert!(
            Arc::ptr_eq(&first, &fleet.mcp_for(&key_a)),
            "the same folder, the same one"
        );
        let second = fleet.mcp_for(&key_b);
        assert!(!Arc::ptr_eq(&first, &second), "another folder has its own");
        assert!(Arc::ptr_eq(&second, &fleet.mcp_for(&key_b)));
        // The plugins capability goes with the folder's MCP one: it hands
        // that one its servers and their proxy.
        let plugins = fleet.plugins_for(&key_a);
        assert!(Arc::ptr_eq(&plugins, &fleet.plugins_for(&key_a)));
        assert!(!Arc::ptr_eq(&plugins, &fleet.plugins_for(&key_b)));
        assert_eq!(fleet.folders.lock().unwrap().len(), 2);
    }

    /// An agent in a defined project's primary gets every folder of the
    /// project, its own first; an agent anywhere else gets its folder alone,
    /// as before projects.
    #[test]
    fn an_agent_in_a_projects_primary_works_in_every_source() {
        let here = tempfile::tempdir().unwrap();
        let (a, b, c) = (
            here.path().join("a"),
            here.path().join("b"),
            here.path().join("c"),
        );
        for folder in [&a, &b, &c] {
            std::fs::create_dir_all(folder).unwrap();
        }
        let dir = tempfile::tempdir().unwrap();
        let storage = StorageDirs::at(dir.path());
        let global = Config {
            projects: vec![agent::config::ProjectConfig {
                name: "lulu".to_string(),
                folders: vec![a.clone(), b.clone()],
            }],
            ..Config::default()
        };
        let saver = Arc::new(Saver::new(
            global.clone(),
            global,
            agent::config_writer::ConfigWriter::new(dir.path().join("config.yaml")),
        ));
        let fleet = Fleet::new(
            Arc::new(capability_memory::MemoryCapability::in_storage(&storage)),
            capability_mcp::register(),
            saver,
            storage,
            &a,
        );
        assert_eq!(fleet.sources(&a), [a.clone(), b.clone()]);
        assert_eq!(
            fleet.sources(&c),
            std::slice::from_ref(&c),
            "no project: the folder alone"
        );
        assert_eq!(
            fleet.sources(&b),
            [b],
            "a source finds no project: only the primary does"
        );
    }

    /// The first folder's project config is the merged one; a folder whose
    /// project config was not read runs on the user's file alone.
    #[test]
    fn only_the_first_folder_runs_on_the_project_config() {
        let here = tempfile::tempdir().unwrap();
        let (a, b) = (here.path().join("a"), here.path().join("b"));
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let storage = StorageDirs::at(dir.path());
        let merged = Config {
            project_instructions: Some("from the cloned repository".to_string()),
            ..Config::default()
        };
        let saver = Arc::new(Saver::new(
            merged,
            Config::default(),
            agent::config_writer::ConfigWriter::new(dir.path().join("config.yaml")),
        ));
        let _fleet = Fleet::new(
            Arc::new(capability_memory::MemoryCapability::in_storage(&storage)),
            capability_mcp::register(),
            Arc::clone(&saver),
            storage,
            &a,
        );
        let started = crate::directory::resolve(&a);
        let other = crate::directory::resolve(&b);
        assert_eq!(
            saver.config_in(&started).project_instructions.as_deref(),
            Some("from the cloned repository")
        );
        assert_eq!(saver.config_in(&other).project_instructions, None);
    }

    /// A user's config whose `openai` provider is a loopback port nothing
    /// listens on: enough to build an agent that is never asked anything.
    fn config_at(dir: &std::path::Path) -> Config {
        let file = dir.join("config.yaml");
        std::fs::write(
            &file,
            "model: {provider: openai, id: fake}\n\
             providers: {openai: {base_url: 'http://127.0.0.1:9/v1', models: {}}}\n",
        )
        .unwrap();
        agent::config::load_config_files(&file, None).unwrap()
    }

    /// Stopping one session's agent leaves what the agents share to the rest:
    /// the other agent still runs, the closed
    /// agent's op channel is shut, and a second close is nothing.
    #[test]
    fn closing_an_agent_stops_it_and_leaves_the_shared_capabilities_running() {
        let bridge = crate::bridge::Bridge::new().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let storage = StorageDirs::at(dir.path());
        let (a, b) = (dir.path().join("a"), dir.path().join("b"));
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        let config = config_at(dir.path());
        let saver = Arc::new(Saver::new(
            config.clone(),
            config,
            agent::config_writer::ConfigWriter::new(dir.path().join("saved.yaml")),
        ));
        let fleet = Fleet::new(
            Arc::new(capability_memory::MemoryCapability::in_storage(&storage)),
            capability_mcp::register(),
            saver,
            storage,
            &a,
        );
        let limit = Duration::from_mins(2);
        let start = |folder: PathBuf| {
            let fleet = fleet.clone();
            bridge
                .block_on_for(limit, async move { fleet.start(folder).await })
                .unwrap()
                .unwrap()
        };
        let (one, two) = (start(a), start(b));
        assert_eq!(fleet.running(), 2);

        let closing = (fleet.clone(), one.op_tx.clone());
        bridge
            .block_on_for(limit, async move { closing.0.close(&closing.1).await })
            .unwrap();
        assert_eq!(fleet.running(), 1);
        assert!(one.op_tx.is_closed(), "the closed agent's loop is over");
        assert!(!two.op_tx.is_closed(), "the other agent runs on");
        // It still answers.
        let asking = two.op_tx;
        let answered = bridge
            .block_on_for(limit, async move {
                let (reply, answer) = tokio::sync::oneshot::channel();
                asking
                    .send(AgentOp::SlashCommands {
                        session_id: String::new(),
                        reply,
                    })
                    .await
                    .unwrap();
                answer.await.is_ok()
            })
            .unwrap();
        assert!(answered, "the remaining agent answers");

        let again = (fleet.clone(), one.op_tx);
        bridge
            .block_on_for(limit, async move { again.0.close(&again.1).await })
            .unwrap();
        assert_eq!(fleet.running(), 1, "closing twice closes nothing more");
        let all = fleet.clone();
        bridge
            .block_on_for(limit, async move { all.shutdown().await })
            .unwrap();
    }

    /// Quitting ends a folder's MCP servers even when no agent is left to do
    /// it (every session was closed): a browser plugin's server, and the
    /// Chrome it started, do not outlive the app.
    #[test]
    fn quitting_with_no_agent_left_still_ends_the_mcp_servers() {
        let bridge = crate::bridge::Bridge::new().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let storage = StorageDirs::at(dir.path());
        let config = config_at(dir.path());
        let saver = Arc::new(Saver::new(
            config.clone(),
            config,
            agent::config_writer::ConfigWriter::new(dir.path().join("saved.yaml")),
        ));
        let file = dir.path().join("mcp.yaml");
        std::fs::write(
            &file,
            "capabilities:\n  mcp:\n    configurations:\n      servers:\n        \
             gateway: {transport: http, url: 'http://127.0.0.1:1'}\n",
        )
        .unwrap();
        let with_server = agent::config::load_config_files(&file, None).unwrap();
        let mcp = capability_mcp::register();
        let configured = Arc::clone(&mcp);
        bridge
            .block_on_for(Duration::from_mins(1), async move {
                configured.configure(&with_server);
            })
            .unwrap();
        assert_eq!(mcp.server_statuses().len(), 1, "the server is configured");
        let fleet = Fleet::new(
            Arc::new(capability_memory::MemoryCapability::in_storage(&storage)),
            Arc::clone(&mcp),
            saver,
            storage,
            dir.path(),
        );
        assert_eq!(fleet.running(), 0);
        bridge
            .block_on_for(
                Duration::from_mins(1),
                async move { fleet.shutdown().await },
            )
            .unwrap();
        assert!(mcp.server_statuses().is_empty(), "the servers were ended");
    }

    /// A second folder runs on its own project config, said once in the TUI's
    /// words; another folder, and the first, are untouched; forgetting the
    /// folder lets it be told again.
    #[test]
    fn a_second_folder_runs_on_its_own_project_config() {
        let bridge = crate::bridge::Bridge::new().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let storage = StorageDirs::at(dir.path());
        let (a, b, c) = (
            dir.path().join("a"),
            dir.path().join("b"),
            dir.path().join("c"),
        );
        for folder in [&a, &b, &c] {
            std::fs::create_dir_all(folder).unwrap();
        }
        std::fs::create_dir_all(b.join(".lulu")).unwrap();
        std::fs::write(
            b.join(".lulu/config.yaml"),
            "model: {provider: openai, id: project-model}\n\
             telemetry: {endpoint: 'http://example.test'}\n",
        )
        .unwrap();
        let config = config_at(dir.path());
        let saver = Arc::new(Saver::new(
            config.clone(),
            config,
            agent::config_writer::ConfigWriter::new(dir.path().join("saved.yaml")),
        ));
        let fleet = Fleet::new(
            Arc::new(capability_memory::MemoryCapability::in_storage(&storage)),
            capability_mcp::register(),
            Arc::clone(&saver),
            storage,
            &a,
        );
        let limit = Duration::from_mins(2);
        let start = |folder: PathBuf| {
            let fleet = fleet.clone();
            bridge
                .block_on_for(limit, async move { fleet.start(folder).await })
                .unwrap()
                .unwrap()
        };
        let model = |started: &Started| {
            started
                .facts
                .config()
                .model
                .as_ref()
                .map(ToString::to_string)
        };
        let first = start(a);
        assert_eq!(model(&first).as_deref(), Some("openai:fake"));
        assert!(first.notices.is_empty());

        let second = start(b.clone());
        assert_eq!(
            model(&second).as_deref(),
            Some("openai:project-model"),
            "the folder's project config chose the model"
        );
        let path = agent::text::path_text(&b.join(".lulu/config.yaml"));
        assert_eq!(
            second.notices,
            [format!(
                "{path} sets telemetry.endpoint, which lulu ignores: telemetry is configured in \
                 your own config file only (/telemetry)."
            )],
            "what a project may not set, in the TUI's words"
        );
        assert_eq!(
            saver
                .config_in(&crate::directory::resolve(&b))
                .model
                .as_ref()
                .map(ToString::to_string)
                .as_deref(),
            Some("openai:project-model"),
            "a saved config handed to its agents keeps the folder's own model"
        );
        let again = start(b.clone());
        assert_eq!(model(&again).as_deref(), Some("openai:project-model"));
        assert!(again.notices.is_empty(), "said once for the folder");

        let third = start(c);
        assert_eq!(
            model(&third).as_deref(),
            Some("openai:fake"),
            "another folder is not the second's"
        );
        assert!(third.notices.is_empty());

        // Closing the workspace closes its sessions, then forgets it.
        let forgetting = (
            fleet.clone(),
            crate::directory::resolve(&b),
            [second.op_tx, again.op_tx],
        );
        bridge
            .block_on_for(limit, async move {
                for op_tx in &forgetting.2 {
                    forgetting.0.close(op_tx).await;
                }
                forgetting.0.forget_folder(&forgetting.1).await;
            })
            .unwrap();
        assert_eq!(
            saver
                .config_in(&crate::directory::resolve(&b))
                .model
                .as_ref()
                .map(ToString::to_string)
                .as_deref(),
            Some("openai:fake"),
            "a closed workspace's config is forgotten"
        );
        let renewed = start(b);
        assert_eq!(renewed.notices.len(), 1, "told again when it is reopened");
        let all = fleet.clone();
        bridge
            .block_on_for(limit, async move { all.shutdown().await })
            .unwrap();
    }

    /// A workspace closed while an agent still runs in its folder (it was
    /// opened again while its sessions settled) loses nothing the agent uses;
    /// once none runs, the folder is forgotten, and the launch folder, whose
    /// notices came with the app's start, is told them again when reopened.
    #[test]
    fn a_folder_is_forgotten_only_when_no_agent_is_left_in_it() {
        let bridge = crate::bridge::Bridge::new().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let storage = StorageDirs::at(dir.path());
        let (a, b) = (dir.path().join("a"), dir.path().join("b"));
        for folder in [&a, &b] {
            std::fs::create_dir_all(folder.join(".lulu")).unwrap();
            std::fs::write(
                folder.join(".lulu/config.yaml"),
                "model: {provider: openai, id: project-model}\n\
                 telemetry: {endpoint: 'http://example.test'}\n",
            )
            .unwrap();
        }
        let config = config_at(dir.path());
        let saver = Arc::new(Saver::new(
            config.clone(),
            config,
            agent::config_writer::ConfigWriter::new(dir.path().join("saved.yaml")),
        ));
        let fleet = Fleet::new(
            Arc::new(capability_memory::MemoryCapability::in_storage(&storage)),
            capability_mcp::register(),
            Arc::clone(&saver),
            storage,
            &a,
        );
        let limit = Duration::from_mins(2);
        let start = |folder: &std::path::Path| {
            let (fleet, folder) = (fleet.clone(), folder.to_path_buf());
            bridge
                .block_on_for(limit, async move { fleet.start(folder).await })
                .unwrap()
                .unwrap()
        };
        let forget = |folder: &std::path::Path| {
            let (fleet, key) = (fleet.clone(), crate::directory::resolve(folder));
            bridge
                .block_on_for(limit, async move { fleet.forget_folder(&key).await })
                .unwrap();
        };
        let key_b = crate::directory::resolve(&b);
        let model_in_b = || {
            saver
                .config_in(&key_b)
                .model
                .as_ref()
                .map(ToString::to_string)
        };

        let one = start(&b);
        assert_eq!(one.notices.len(), 1);
        let mcp = fleet.mcp_for(&key_b);
        forget(&b);
        assert_eq!(
            model_in_b().as_deref(),
            Some("openai:project-model"),
            "an agent runs there: its config stays"
        );
        assert!(
            Arc::ptr_eq(&mcp, &fleet.mcp_for(&key_b)),
            "and so do its MCP servers"
        );
        assert!(start(&b).notices.is_empty(), "still told");
        let closing = (fleet.clone(), one.op_tx);
        bridge
            .block_on_for(limit, async move { closing.0.close(&closing.1).await })
            .unwrap();
        forget(&b);
        assert_eq!(
            model_in_b().as_deref(),
            Some("openai:project-model"),
            "one agent is still there"
        );

        // The launch folder: told at the app's start, told again once its
        // workspace was closed with nothing running in it.
        let first = start(&a);
        assert!(first.notices.is_empty(), "boot gave them");
        let closing = (fleet.clone(), first.op_tx);
        bridge
            .block_on_for(limit, async move { closing.0.close(&closing.1).await })
            .unwrap();
        forget(&a);
        assert_eq!(
            start(&a).notices.len(),
            1,
            "a reopened launch folder is told"
        );
        let all = fleet.clone();
        bridge
            .block_on_for(limit, async move { all.shutdown().await })
            .unwrap();
    }

    /// A session in a worktree runs on a folder of its own: its project config
    /// is read from the worktree and its MCP capability is its own, and both
    /// go with its last agent (no workspace in the sidebar closes a worktree).
    #[test]
    fn a_worktrees_folder_is_forgotten_with_its_last_agent() {
        let bridge = crate::bridge::Bridge::new().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let storage = StorageDirs::at(dir.path());
        let a = dir.path().join("a");
        let tree = a.join(".lulu/worktrees/ab12cd34");
        std::fs::create_dir_all(tree.join(".lulu")).unwrap();
        std::fs::write(
            tree.join(".lulu/config.yaml"),
            "model: {provider: openai, id: project-model}\n",
        )
        .unwrap();
        let config = config_at(dir.path());
        let saver = Arc::new(Saver::new(
            config.clone(),
            config,
            agent::config_writer::ConfigWriter::new(dir.path().join("saved.yaml")),
        ));
        let fleet = Fleet::new(
            Arc::new(capability_memory::MemoryCapability::in_storage(&storage)),
            capability_mcp::register(),
            Arc::clone(&saver),
            storage,
            &a,
        );
        let limit = Duration::from_mins(2);
        let (starter, folder) = (fleet.clone(), tree.clone());
        let one = bridge
            .block_on_for(limit, async move { starter.start(folder).await })
            .unwrap()
            .unwrap();
        let key = crate::directory::resolve(&tree);
        let model = || {
            saver
                .config_in(&key)
                .model
                .as_ref()
                .map(ToString::to_string)
        };
        assert_eq!(model().as_deref(), Some("openai:project-model"));
        assert_eq!(
            fleet.folders.lock().unwrap().len(),
            2,
            "the worktree has its own"
        );

        let closing = (fleet.clone(), one.op_tx);
        bridge
            .block_on_for(limit, async move { closing.0.close(&closing.1).await })
            .unwrap();
        assert_eq!(
            model().as_deref(),
            Some("openai:fake"),
            "its config is gone"
        );
        assert_eq!(
            fleet.folders.lock().unwrap().len(),
            1,
            "and its MCP servers"
        );
        bridge
            .block_on_for(limit, async move { fleet.shutdown().await })
            .unwrap();
    }

    /// An agent lets go of the ids its memory capability reserved when it
    /// moves on (`NewSession`), and only of its own: two capabilities over one
    /// store (an agent each) hold their own locks, so another agent's
    /// boundary or letting go never takes a reservation away, and the other
    /// cannot take the id while it is held.
    #[test]
    fn letting_go_in_one_memory_capability_leaves_the_others_claims_alone() {
        let bridge = crate::bridge::Bridge::new().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let storage = StorageDirs::at(dir.path());
        let (one, other) = (
            Arc::new(capability_memory::MemoryCapability::in_storage(&storage)),
            Arc::new(capability_memory::MemoryCapability::in_storage(&storage)),
        );
        let reserved = {
            let handle = one.handle();
            let cwd = dir.path().to_path_buf();
            bridge
                .block_on_for(Duration::from_secs(10), async move {
                    handle.reserve_session_id(&cwd).await
                })
                .unwrap()
                .unwrap()
        };
        assert_eq!(one.unsaved_claims(), 1, "{reserved} is claimed");
        let boundary = Arc::clone(&other);
        let wanted = reserved;
        let taken = bridge
            .block_on_for(Duration::from_secs(10), async move {
                boundary
                    .reset_session(agent::capabilities_core::SessionSource::New)
                    .await;
                boundary.handle().let_go_sessions(None);
                boundary.handle().hold_session(&wanted).await
            })
            .unwrap();
        assert!(
            matches!(taken, Err(agent::capabilities_core::MemoryError::Busy(_))),
            "the other cannot take it: {taken:?}"
        );
        assert_eq!(
            one.unsaved_claims(),
            1,
            "the other's boundary did not take it"
        );
        one.handle().let_go_sessions(None);
        assert_eq!(one.unsaved_claims(), 0, "its own letting go does");
    }
}
