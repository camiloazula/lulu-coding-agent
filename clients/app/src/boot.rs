//! Starting the agent for the window: the Lulu home, the config, the keys,
//! the registry, the bundle, and the agent's op and event channels.
//!
//! The steps the TUI takes before it starts, through the same SDK calls: the
//! registry from `lulu_sdk::capabilities`, the logs and the capture switches
//! the user saved from `lulu_sdk::boot::services`, the keys and their notices
//! from `agent::boot_keys`. The home is `LULU_HOME` or `~/.lulu`, keys come
//! from the OS keyring under the home's service, or the environment when the
//! user's config says `key_store: env` (`LULU_KEYRING` as in the TUI), and the
//! first start writes the capabilities' defaults into the user's config, as
//! the TUI's does (`lulu_sdk::boot::write_capability_defaults`). The agents
//! themselves are started by the [`Fleet`], the first one here and the others
//! as sessions open (`app.md` §13).

use std::path::PathBuf;
use std::sync::Arc;

use agent::boot_keys::KeySource;
use agent::capabilities_core::{Capability, SessionMemory};
use agent::{AgentEvent, AgentOp, Config, StorageDirs};
use tokio::sync::mpsc;

use crate::catalog::Catalog;
use crate::facts::Facts;
use crate::fleet::{Fleet, Started};
use crate::settings::Saver;
use crate::views::settings::Integrations;

/// A started agent, and what the window shows about it.
pub struct Booted {
    pub op_tx: mpsc::Sender<AgentOp>,
    pub events: mpsc::Receiver<AgentEvent>,
    /// What starts the agents of the other sessions, and stops them all.
    pub fleet: Fleet,
    /// The memory capability's sessions: the sidebar lists them.
    pub memory: Arc<dyn SessionMemory>,
    /// The folder the agent works in.
    pub workspace: PathBuf,
    /// Every folder it works in, the workspace first ([`Started::folders`]).
    pub folders: Vec<PathBuf>,
    /// The tray's facts at the configured defaults.
    pub facts: Facts,
    /// What saves a choice as the default (`⌘S` in a popover).
    pub saver: Arc<Saver>,
    /// What the Settings sheet's integration pages act on.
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

/// Where this process keeps provider keys: `saved` (the user's own config
/// file's `key_store`, read from its YAML alone so that a file that does not
/// load as a whole still keeps the choice) under the Lulu home's own service,
/// unless `LULU_KEYRING` says `keyring`, `memory` or `unavailable` (the client
/// reads its own environment; the SDK reads none).
pub fn key_source(saved: &agent::config::SavedKeyStore) -> KeySource {
    key_source_with(
        std::env::var(agent::boot_keys::KEYRING_ENV).ok().as_deref(),
        saved,
    )
}

/// [`key_source`] with the variable's value given: what the tests drive, since
/// the environment is the process's and shared by every test in it.
fn key_source_with(variable: Option<&str>, saved: &agent::config::SavedKeyStore) -> KeySource {
    KeySource::choose_saved(
        variable,
        saved,
        agent::credentials::service_for_home(StorageDirs::lulu_home().root()),
    )
}

/// Build the agent and start it in `workspace`, with keys from
/// [`key_source`] (the user's own config is read first, once, on a blocking
/// thread, for where it says keys are kept, and boot goes on with that read).
/// Call on the bridge's runtime: the agent spawns its loop there.
pub async fn boot(workspace: PathBuf) -> anyhow::Result<Booted> {
    let (global, saved) = tokio::task::spawn_blocking(|| {
        (
            agent::config::load_global_config(),
            agent::config::saved_global_key_store(),
        )
    })
    .await?;
    boot_from(key_source(&saved), workspace, Some(global)).await
}

/// [`boot`] with provider keys from `keys` and the folder the process runs in
/// as the workspace.
pub async fn boot_with(keys: KeySource) -> anyhow::Result<Booted> {
    boot_in(keys, std::env::current_dir()?).await
}

/// [`boot`] with provider keys from `keys`: a test hands it a source in
/// memory, so it never reaches the OS keyring (on macOS the Keychain is not
/// scoped by the Lulu home). The config files and the capabilities'
/// factories are read on threads of their own; the keys are fetched as the
/// TUI fetches them (`agent::boot_keys::prepare_off_thread`), with the same
/// one-time notices.
pub async fn boot_in(keys: KeySource, workspace: PathBuf) -> anyhow::Result<Booted> {
    boot_from(keys, workspace, None).await
}

/// [`boot_in`] with the user's own config as `boot` already read it (`None`:
/// read it here).
async fn boot_from(
    keys: KeySource,
    workspace: PathBuf,
    global: Option<Config>,
) -> anyhow::Result<Booted> {
    let credentials = keys.run_store();
    let storage = StorageDirs::lulu_home();
    let memory_capability = Arc::new(capability_memory::MemoryCapability::in_storage(&storage));
    let mcp = capability_mcp::register();
    let shared: [Arc<dyn Capability>; 2] = [memory_capability.clone(), mcp.clone()];
    let registry = Arc::new(lulu_sdk::capabilities::registry(shared));
    let integrations = Integrations {
        registry,
        mcp: mcp.clone(),
    };

    let folder = workspace.clone();
    let start_storage = storage.clone();
    let (cfg, global, ignored, services) = tokio::task::spawn_blocking(move || {
        let global = global.unwrap_or_else(agent::config::load_global_config);
        // The project config of the workspace itself, not of the folder the
        // process happens to run in (the Finder starts an app in `/`).
        let read = agent::project_config::read_folder(&folder, &global);
        // The `api_key:` lines to say are the user's file's and the
        // workspace's own, not the working directory's.
        let mut ignored: Vec<_> = agent::config::ignored_api_keys()
            .into_iter()
            .filter(|file| file.global)
            .collect();
        ignored.extend(
            read.file
                .as_ref()
                .and_then(|file| file.ignored(&global, &read.config).api_keys),
        );
        let cfg = read.config;
        // The logs, then the capture switches the user saved, as the TUI's
        // start applies them.
        let services = lulu_sdk::boot::services(&start_storage, &cfg);
        (cfg, global, ignored, services)
    })
    .await?;
    let telemetry = services
        .map_err(|error| anyhow::anyhow!("logging: {error}"))?
        .telemetry;
    let (cfg, global, mut notices) =
        agent::boot_keys::prepare_off_thread(cfg, global, keys, &ignored, None)
            .await
            .map_err(|error| anyhow::anyhow!(error))?;
    notices.extend(project_notices(workspace.clone(), cfg.clone(), global.clone()).await?);
    notices.extend(telemetry.export_notice().map(str::to_string));
    notices.extend(start_notices(&global));
    // The user's own config made explicit with each capability's defaults,
    // as the TUI's start does; the rules, and why a file with an `api_key:`
    // line is not rewritten, are `write_capability_defaults`'s. It runs every
    // capability's factory; the step is best-effort, so a panic in one is
    // logged and the start goes on with the config as it was.
    let registry = Arc::clone(&integrations.registry);
    let global = tokio::task::spawn_blocking(move || {
        let mut written = global.clone();
        let caught = agent::panics::catch(|| {
            lulu_sdk::boot::write_capability_defaults(
                &mut written,
                &registry,
                agent::config::user_config_path,
                &ignored,
            )
        });
        match caught {
            Ok(_) => written,
            Err(payload) => {
                tracing::warn!(
                    panic = %crate::bridge::panic_message(payload.as_ref()),
                    "writing the capabilities' defaults panicked; the config is left as it was"
                );
                global
            }
        }
    })
    .await?;
    let file = agent::config::user_config_path();
    let mut writer = agent::config_writer::ConfigWriter::new(file.clone());
    writer.set_credentials(credentials);
    let saver = Arc::new(Saver::new(cfg, global, writer).reading(file));

    let fleet = Fleet::new(
        memory_capability.clone(),
        mcp,
        saver.clone(),
        storage,
        &workspace,
    );
    let Started {
        op_tx,
        events,
        workspace,
        folders,
        facts,
        catalog,
        // The launch folder's project notices came above; what the start adds
        // is the sandbox's, which every session says (`start_notice`).
        notices: sandbox,
        hidden_command,
    } = fleet.start(workspace).await?;
    Ok(Booted {
        op_tx,
        events,
        memory: fleet.sessions(),
        fleet,
        workspace,
        folders,
        facts,
        saver,
        integrations,
        catalog,
        notices: notices
            .iter()
            .map(|notice| shown(notice))
            .chain(sandbox.iter().map(|notice| shown(notice)))
            .chain(hidden_command)
            .collect(),
        telemetry,
    })
}

/// What the project config of `workspace` tried and was refused, each said
/// once, as the TUI says it: telemetry it cannot configure, settings it cannot
/// set, and a slot it switched off for itself. The keys it took away are said
/// with the keys' notices.
async fn project_notices(
    workspace: PathBuf,
    cfg: Config,
    global: Config,
) -> anyhow::Result<Vec<String>> {
    Ok(tokio::task::spawn_blocking(move || {
        let Ok(Some(file)) = agent::config::ProjectFile::find(&workspace) else {
            return Vec::new();
        };
        let path = agent::text::path_text(file.path());
        let ignored = file.ignored(&global, &cfg);
        let mut notices = Vec::new();
        notices.extend(ignored.telemetry.map(|found| found.notice_naming(&path)));
        notices.extend(ignored.settings.map(|found| found.notice_naming(&path)));
        notices.extend(ignored.forbids.map(|found| found.notice_naming(&path)));
        notices
    })
    .await?)
}

/// What the start says of the user's own config `global` besides its keys
/// and the project config: each of the user's projects the SDK skips
/// (`agent::project::unusable`), once, with the start's notices. An agent
/// started later in the window ([`Fleet::start`]) says none of them again.
#[must_use]
pub fn start_notices(global: &Config) -> Vec<String> {
    agent::project::unusable(global)
}

/// A notice as the window shows it: it names paths and providers read from
/// disk, so control characters are dropped before it is drawn.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn shown(notice: &str) -> String {
    notice.chars().filter(|c| !c.is_control()).collect()
}

#[cfg(test)]
mod tests {
    use agent::config::KeysInForce;

    use super::*;

    /// The saved setting of a config file holding `text`, read as boot reads it.
    fn saved_in(text: &str) -> agent::config::SavedKeyStore {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.yaml");
        std::fs::write(&path, text).unwrap();
        agent::config::saved_key_store(&path)
    }

    /// The window keeps the user's choice of where keys are kept: `env` leaves
    /// the OS keyring unconstructed, also when the file does not load as a
    /// whole (a provider with no protocol), and an unreadable file fails closed
    /// to the environment with a notice. `LULU_KEYRING` still wins.
    #[test]
    fn the_app_honours_key_store() {
        let env = key_source_with(None, &saved_in("key_store: env\n"));
        assert_eq!(env.in_force(), KeysInForce::Env { by_variable: false });
        assert!(env.store.keyring_service().is_none());
        assert!(env.warnings().is_empty());

        let default = key_source_with(None, &saved_in("model: a:b\n"));
        assert_eq!(default.in_force(), KeysInForce::Keyring);
        assert!(default.store.keyring_service().is_some());

        let no_protocol = "key_store: env\nproviders:\n  Mine:\n    base_url: http://localhost:1\n";
        let kept = key_source_with(None, &saved_in(no_protocol));
        assert_eq!(kept.in_force(), KeysInForce::Env { by_variable: false });
        assert!(kept.store.keyring_service().is_none());

        let unreadable = key_source_with(None, &saved_in("key_store: [env\n"));
        assert_eq!(
            unreadable.in_force(),
            KeysInForce::Env { by_variable: false }
        );
        assert!(unreadable.store.keyring_service().is_none());
        assert_eq!(unreadable.warnings().len(), 1);

        let typo = key_source_with(None, &saved_in("key_store: envv\n"));
        assert_eq!(typo.in_force(), KeysInForce::Keyring);
        assert_eq!(typo.warnings().len(), 1);

        let forced = key_source_with(Some("KEYRING"), &saved_in("key_store: env\n"));
        assert_eq!(forced.in_force(), KeysInForce::Keyring);
    }

    /// A project the SDK skips is said once at the start, in its words; a
    /// config with none says nothing.
    #[test]
    fn the_start_says_each_skipped_project_once() {
        assert!(start_notices(&Config::default()).is_empty());
        let config = Config {
            projects: vec![
                agent::config::ProjectConfig {
                    name: "lulu".to_string(),
                    folders: vec![PathBuf::from("/work/lulu")],
                    guides: None,
                },
                agent::config::ProjectConfig {
                    name: String::new(),
                    folders: vec![PathBuf::from("/work/guards")],
                    guides: None,
                },
            ],
            ..Config::default()
        };
        assert_eq!(
            start_notices(&config),
            ["Project number 2 in your config is skipped: it has no name."]
        );
    }
}
