//! Starting the agent for the window: the Lulu home, the config, the keys,
//! the registry, the bundle, and the agent's op and event channels.
//!
//! The steps the TUI takes before it starts, through the same SDK calls: the
//! registry from `lulu_sdk::capabilities`, the keys and their notices from
//! `agent::boot_keys`. The home is `LULU_HOME` or `~/.lulu`, keys come from
//! the OS keyring under the home's service (`LULU_KEYRING=memory` or
//! `unavailable` as in the TUI), and nothing here writes a config file.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use agent::boot_keys::KeySource;
use agent::capabilities_core::{Capability, SessionMemory};
use agent::{Agent, AgentEvent, AgentOp, AgentTask, Config, StorageDirs};
use tokio::sync::mpsc;

use crate::catalog::Catalog;
use crate::facts::Facts;
use crate::settings::Saver;
use crate::views::settings::Integrations;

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
    /// What saves a choice as the default (`⌘S` in a popover).
    pub saver: Arc<Saver>,
    /// What the Settings window's integration pages act on.
    pub integrations: Integrations,
    /// The skills and tools the palette and Help list.
    pub catalog: Catalog,
    /// One-time notices from the start (an ignored `api_key:` line, a key a
    /// project config may not use, what a project config was refused), as
    /// the TUI shows them.
    pub notices: Vec<String>,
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

/// Where this process keeps provider keys: the OS keyring under the Lulu
/// home's own service, unless `LULU_KEYRING` says `memory` or `unavailable`
/// (the client reads its own environment; the SDK reads none).
pub fn key_source() -> KeySource {
    KeySource::from_setting_in(
        std::env::var(agent::boot_keys::KEYRING_ENV).ok().as_deref(),
        agent::credentials::service_for_home(StorageDirs::lulu_home().root()),
    )
}

/// Build the agent and start it, with keys from [`key_source`]. Call on the
/// bridge's runtime: the agent spawns its loop there.
pub async fn boot() -> anyhow::Result<Booted> {
    boot_with(key_source()).await
}

/// [`boot`] with provider keys from `keys`: a test hands it a source in
/// memory, so it never reaches the OS keyring (on macOS the Keychain is not
/// scoped by the Lulu home). The config files and the capabilities'
/// factories are read on threads of their own; the keys are fetched as the
/// TUI fetches them (`agent::boot_keys::prepare_off_thread`), with the same
/// one-time notices.
pub async fn boot_with(keys: KeySource) -> anyhow::Result<Booted> {
    let credentials = keys.run_store();
    let storage = StorageDirs::lulu_home();
    let memory_capability = Arc::new(capability_memory::MemoryCapability::in_storage(&storage));
    let (mcp, browser) = (capability_mcp::register(), capability_browser::register());
    let shared: [Arc<dyn Capability>; 3] =
        [memory_capability.clone(), mcp.clone(), browser.clone()];
    let registry = Arc::new(lulu_sdk::capabilities::registry(shared));
    let integrations = Integrations {
        registry: Arc::clone(&registry),
        mcp,
        browser,
    };

    let logs = storage.logs();
    let (cfg, global, ignored, telemetry) = tokio::task::spawn_blocking(move || {
        let first_start = !agent::config::user_config_path().exists();
        let mut cfg = agent::config::load_config();
        let mut global = agent::config::load_global_config();
        if first_start {
            // The first start gets the default providers, as the TUI's does;
            // the TUI is what writes them to the file.
            global.with_default_providers();
            for (name, section) in &global.providers {
                cfg.providers
                    .entry(name.clone())
                    .or_insert_with(|| section.clone());
            }
        }
        let telemetry = agent::telemetry::init(&cfg, &logs);
        (cfg, global, agent::config::ignored_api_keys(), telemetry)
    })
    .await?;
    let telemetry = telemetry.map_err(|error| anyhow::anyhow!("logging: {error}"))?;
    let (cfg, global, mut notices) =
        agent::boot_keys::prepare_off_thread(cfg, global, keys, &ignored, None)
            .await
            .map_err(|error| anyhow::anyhow!(error))?;
    notices.extend(project_notices(cfg.clone(), global.clone()).await?);
    let mut writer = agent::config_writer::ConfigWriter::new(agent::config::user_config_path());
    writer.set_credentials(credentials);
    let saver = Arc::new(Saver::new(cfg.clone(), global, writer));

    let (reply, built) = tokio::sync::oneshot::channel();
    let options = agent::BuildAgentOptions {
        config: Some(cfg),
        registry: Some(registry),
        storage: Some(storage),
        ..agent::BuildAgentOptions::default()
    };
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
    let workspace = bundle
        .workspace_dirs()
        .first()
        .cloned()
        .map_or_else(std::env::current_dir, Ok)?;
    let memory = bundle
        .session_memory()
        .unwrap_or_else(|| memory_capability.handle());
    let facts = Facts::new((*bundle.config).clone(), bundle.model.clone());
    let catalog = Catalog::of(&bundle);
    let (op_tx, events, task) = Agent::new(bundle).start();
    Ok(Booted {
        op_tx,
        events,
        task,
        memory,
        workspace,
        facts,
        saver,
        integrations,
        catalog,
        notices: notices.iter().map(|notice| shown(notice)).collect(),
        telemetry,
    })
}

/// What a project's config tried and was refused, each said once, as the
/// TUI says it: telemetry it cannot configure, settings it cannot set, and
/// a slot it switched off for itself.
async fn project_notices(cfg: Config, global: Config) -> anyhow::Result<Vec<String>> {
    Ok(tokio::task::spawn_blocking(move || {
        let path = |path: &Path| path.display().to_string();
        let mut notices = Vec::new();
        notices.extend(
            agent::config::project_telemetry()
                .map(|ignored| ignored.notice_naming(&path(&ignored.path))),
        );
        notices.extend(
            agent::config::project_settings(&global)
                .map(|ignored| ignored.notice_naming(&path(&ignored.path))),
        );
        notices.extend(
            agent::config::project_forbids(&cfg)
                .map(|forbids| forbids.notice_naming(&path(&forbids.path))),
        );
        notices
    })
    .await?)
}

/// A notice as the window shows it: it names paths and providers read from
/// disk, so control characters are dropped before it is drawn.
fn shown(notice: &str) -> String {
    notice.chars().filter(|c| !c.is_control()).collect()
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
