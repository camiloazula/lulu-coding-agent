//! Starting the agent for the window: the Lulu home, the config, the keys,
//! the registry, the bundle, and the agent's op and event channels.
//!
//! What `clients/cli/src/main.rs` does before its TUI starts, restated for a
//! client that is not a terminal: the home is `LULU_HOME` or `~/.lulu`, keys
//! come from the OS keyring under the home's service (`LULU_KEYRING=memory`
//! or `unavailable` as in the TUI), and nothing here writes a config file.
//! #453 moves the shared part into the SDK.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use agent::capabilities_core::SessionMemory;
use agent::credentials::{CredentialStore, KeyringStore, MemoryStore};
use agent::{Agent, AgentEvent, AgentOp, AgentTask, StorageDirs};
use tokio::sync::mpsc;

use crate::facts::Facts;

/// How long the agent gets to tear down when the window closes.
const SHUTDOWN_LIMIT: Duration = Duration::from_secs(5);

/// A started agent, and what the window shows about it.
pub struct Booted {
    pub op_tx: mpsc::Sender<AgentOp>,
    pub events: mpsc::Receiver<AgentEvent>,
    pub task: AgentTask,
    /// The memory capability's sessions: the sidebar lists them.
    pub memory: Arc<dyn SessionMemory>,
    /// The folder the agent works in.
    pub workspace: PathBuf,
    /// The tray's facts at the configured defaults.
    pub facts: Facts,
    /// Keeps the log file open while the app runs.
    pub telemetry: agent::telemetry::TelemetryGuard,
}

impl std::fmt::Debug for Booted {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Booted")
            .field("workspace", &self.workspace)
            .finish_non_exhaustive()
    }
}

/// Choose the Lulu home from `LULU_HOME` (empty counts as unset), before
/// anything reads a location. The client's choice, as the TUI's `--home`
/// is: the SDK reads no environment.
pub fn apply_home() -> anyhow::Result<()> {
    let Some(value) = std::env::var_os("LULU_HOME").filter(|value| !value.is_empty()) else {
        return Ok(());
    };
    let root = std::env::current_dir()?.join(PathBuf::from(value));
    StorageDirs::at(&root).create().map_err(|error| {
        anyhow::anyhow!("cannot use {} as the Lulu home: {error}", root.display())
    })?;
    StorageDirs::set_lulu_home_override(root)?;
    Ok(())
}

/// Where this process keeps provider keys: the OS keyring under the home's
/// own service, unless `LULU_KEYRING` says `memory` or `unavailable`.
fn key_store(home: &Path) -> Arc<dyn CredentialStore> {
    match std::env::var("LULU_KEYRING").ok().as_deref() {
        Some("memory") => Arc::new(MemoryStore::new()),
        Some("unavailable") => Arc::new(MemoryStore::unavailable()),
        _ => Arc::new(KeyringStore::new(agent::credentials::service_for_home(
            home,
        ))),
    }
}

/// Build the agent and start it, with keys from the OS keyring. Call on the
/// bridge's runtime: the agent spawns its loop there.
pub async fn boot() -> anyhow::Result<Booted> {
    let storage = StorageDirs::lulu_home();
    boot_with(key_store(storage.root())).await
}

/// [`boot`] with provider keys from `keys`: a test hands it a store in
/// memory, so it never reaches the OS keyring (on macOS the Keychain is not
/// scoped by the Lulu home). The blocking parts (the config files, the
/// keys, the capabilities' factories) run on a thread of their own.
pub async fn boot_with(keys: Arc<dyn CredentialStore>) -> anyhow::Result<Booted> {
    let storage = StorageDirs::lulu_home();
    let memory_capability = Arc::new(capability_memory::MemoryCapability::in_storage(&storage));
    let registry = Arc::new(crate::registration::capability_registry(
        memory_capability.clone(),
        capability_mcp::register(),
        capability_browser::register(),
    ));
    let (reply, built) = tokio::sync::oneshot::channel();
    let build_storage = storage.clone();
    let build_registry = Arc::clone(&registry);
    std::thread::Builder::new()
        .name("lulu-app-boot".to_string())
        .spawn(move || {
            let first_start = !agent::config::user_config_path().exists();
            let mut cfg = agent::config::load_config();
            if first_start {
                // The first start gets the default providers, as the TUI's
                // does; the TUI is what writes them to the file.
                cfg.with_default_providers();
            }
            let telemetry = agent::telemetry::init(&cfg, &build_storage.logs());
            let options = agent::BuildAgentOptions {
                config: Some(cfg),
                registry: Some(build_registry),
                storage: Some(build_storage.clone()),
                credentials: Some(keys),
                ..agent::BuildAgentOptions::default()
            };
            let bundle = agent::panics::catch(|| agent::build_agent(options));
            let _ = reply.send((telemetry, bundle));
        })?;
    let (telemetry, bundle) = built.await?;
    let telemetry = telemetry.map_err(|error| anyhow::anyhow!("logging: {error}"))?;
    let bundle = bundle
        .map_err(|_| anyhow::anyhow!("building the agent panicked"))?
        .map_err(|error| anyhow::anyhow!("cannot build the agent: {error}"))?;
    let workspace = bundle
        .workspace_dirs()
        .first()
        .cloned()
        .map_or_else(std::env::current_dir, Ok)?;
    let memory = bundle
        .session_memory()
        .unwrap_or_else(|| memory_capability.handle());
    let facts = Facts::new((*bundle.config).clone(), bundle.model.clone());
    let (op_tx, events, task) = Agent::new(bundle).start();
    Ok(Booted {
        op_tx,
        events,
        task,
        memory,
        workspace,
        facts,
        telemetry,
    })
}

/// Ask the agent to tear down and wait for it, for [`SHUTDOWN_LIMIT`] at
/// most; past it the loop is stopped where it is.
pub async fn shutdown(task: AgentTask) {
    task.request_shutdown();
    let abort = task.abort_handle();
    if tokio::time::timeout(SHUTDOWN_LIMIT, task).await.is_err() {
        tracing::warn!("the agent did not stop in time; stopping it");
        abort.abort();
    }
}
