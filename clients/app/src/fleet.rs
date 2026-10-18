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
//! What an agent does not share, besides the workspace, is what the
//! capabilities keep per process but mean per folder or per session:
//!
//! - **MCP**: a server has one list of roots (the folders it may reach), set
//!   from the workspace the capability was bound to last. So each folder gets
//!   an MCP capability of its own ([`Fleet::mcp_for`]), with its own servers;
//!   the sessions of one folder share it. The Settings window drives the first
//!   folder's.
//! - **Session memory**: an agent's session boundary drops the claims on ids
//!   its memory capability reserved and never saved, all of them. Each agent
//!   has a memory capability of its own over the one store (claims are files in
//!   it, so the instances agree), and the window lists and searches through
//!   another ([`Fleet::sessions`]).
//!
//! The config an agent starts from is the user's file with the project config
//! of the folder the app was started in, in that folder; in any other it is the
//! user's file alone ([`Saver::config_in`]), so a cloned repository's config,
//! whose instructions the prompt frames as workspace content, does not follow a
//! session into another repository. A second workspace's own
//! `.lulu/config.yaml` is not read yet (`app.md` §13).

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

/// The MCP capability of each folder, by the folder resolved.
type Mcps = Vec<(PathBuf, Arc<capability_mcp::McpCapability>)>;

/// What starts another agent: the instances every agent shares, the config
/// to start from, and the tasks of the agents started.
#[derive(Clone)]
pub struct Fleet {
    /// The window's own, for listing, searching and loading.
    memory: Arc<capability_memory::MemoryCapability>,
    /// One MCP capability for each folder an agent works in, by the folder
    /// resolved; the first is the Settings window's.
    mcps: Arc<Mutex<Mcps>>,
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
    /// The fleet of an app started in `first`, whose MCP capability is `mcp`
    /// and whose project config the saver holds.
    pub fn new(
        memory: Arc<capability_memory::MemoryCapability>,
        mcp: Arc<capability_mcp::McpCapability>,
        browser: Arc<capability_browser::BrowserCapability>,
        saver: Arc<Saver>,
        storage: StorageDirs,
        first: &std::path::Path,
    ) -> Self {
        let first = crate::directory::resolve(first);
        saver.set_project_folder(first.clone());
        Self {
            memory,
            mcps: Arc::new(Mutex::new(vec![(first, mcp)])),
            browser,
            saver,
            storage,
            tasks: Arc::new(Mutex::new(Vec::new())),
        }
    }

    /// The MCP capability of the folder `key` (resolved): the one the folder's
    /// agents share.
    pub fn mcp_for(&self, key: &std::path::Path) -> Arc<capability_mcp::McpCapability> {
        let mut mcps = self.mcps.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((_, mcp)) = mcps.iter().find(|(known, _)| known == key) {
            return Arc::clone(mcp);
        }
        let mcp = capability_mcp::register();
        mcps.push((key.to_path_buf(), Arc::clone(&mcp)));
        mcp
    }

    /// Build an agent that works in `workspace` and start it. Call on the
    /// bridge's runtime: the agent spawns its loop there. The bundle is built
    /// on a thread of its own (it reads files and starts processes).
    pub async fn start(&self, workspace: PathBuf) -> anyhow::Result<Started> {
        let io = lulu_sdk::capabilities::io::LocalIo::with_workspace(vec![workspace.clone()])
            .map_err(|error| anyhow::anyhow!("{}: {error}", workspace.display()))?;
        let key = crate::directory::resolve(&workspace);
        let shared: [Arc<dyn Capability>; 4] = [
            Arc::new(capability_memory::MemoryCapability::in_storage(
                &self.storage,
            )),
            self.mcp_for(&key),
            self.browser.clone(),
            Arc::new(io),
        ];
        let registry = Arc::new(lulu_sdk::capabilities::registry(shared));
        let options = agent::BuildAgentOptions {
            config: Some(self.saver.config_in(&key)),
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
        self.saver.add_agent(op_tx.clone(), key);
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

#[cfg(test)]
mod tests {
    use super::*;

    fn fleet(first: &std::path::Path) -> Fleet {
        let dir = tempfile::tempdir().unwrap();
        let storage = StorageDirs::at(dir.path());
        let saver = Arc::new(Saver::new(
            agent::Config::default(),
            agent::Config::default(),
            agent::config_writer::ConfigWriter::new(dir.path().join("config.yaml")),
        ));
        Fleet::new(
            Arc::new(capability_memory::MemoryCapability::in_storage(&storage)),
            capability_mcp::register(),
            capability_browser::register(),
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
    }

    /// The first folder's project config is the merged one; any other folder
    /// runs on the user's file alone.
    #[test]
    fn only_the_first_folder_runs_on_the_project_config() {
        let here = tempfile::tempdir().unwrap();
        let (a, b) = (here.path().join("a"), here.path().join("b"));
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let storage = StorageDirs::at(dir.path());
        let merged = agent::Config {
            project_instructions: Some("from the cloned repository".to_string()),
            ..agent::Config::default()
        };
        let saver = Arc::new(Saver::new(
            merged,
            agent::Config::default(),
            agent::config_writer::ConfigWriter::new(dir.path().join("config.yaml")),
        ));
        let _fleet = Fleet::new(
            Arc::new(capability_memory::MemoryCapability::in_storage(&storage)),
            capability_mcp::register(),
            capability_browser::register(),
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

    /// An agent's session boundary drops the claims on ids its memory
    /// capability reserved and never saved: all of that capability's. Two
    /// capabilities over one store (an agent each) keep their own, so a new
    /// agent starting never takes another's reservation away.
    #[test]
    fn a_boundary_in_one_memory_capability_leaves_the_others_claims_alone() {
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
        bridge
            .block_on_for(Duration::from_secs(10), async move {
                boundary.reset_session().await;
            })
            .unwrap();
        assert_eq!(
            one.unsaved_claims(),
            1,
            "the other's boundary did not take it"
        );
        let own = Arc::clone(&one);
        bridge
            .block_on_for(Duration::from_secs(10), async move {
                own.reset_session().await;
            })
            .unwrap();
        assert_eq!(one.unsaved_claims(), 0, "its own boundary does");
    }
}
