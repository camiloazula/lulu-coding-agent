//! Provider keys at boot: fetch them from the OS keyring, and move an older
//! config file's plaintext keys into it.
//!
//! Runs once per start, on a blocking thread, before the agent is built and
//! before anything lists models (a Keychain prompt or an unlock dialog may
//! wait on the user). The outcome is a few one-time notices every frontend
//! shows in its own way: the TUI as system messages, one-shot on stderr, ACP
//! as a message at the start of the first reply.

use std::path::PathBuf;
use std::sync::Arc;

use agent::credentials::{
    hydrate_pair_for, migrate_legacy_keys, CredentialError, CredentialStore, KeyringStore,
    MemoryStore, SecretString,
};
use agent::{Config, ProviderName};

/// The environment variable that keeps provider keys in memory only: nothing is
/// written to the OS keyring and an older file's plaintext keys are NOT moved.
/// For a spawned `lulu` in a test, or a machine where the keyring must not be
/// touched. A key typed in a settings sheet is refused in this mode (there is
/// nowhere to keep it that outlives the process, and the file must not claim it
/// is in the keyring). `unavailable` behaves as a machine with no OS keyring
/// (for tests of that path, and CI that must never reach one): nothing is moved
/// or stored and the keys come from the environment. Any other value is
/// reported and the keyring is used.
pub(crate) const KEYRING_ENV: &str = "LULU_KEYRING";

/// Where this process keeps provider keys.
pub(crate) struct KeySource {
    pub(crate) store: Arc<dyn CredentialStore>,
    /// Whether an older file's plaintext keys are moved into `store`.
    pub(crate) migrate: bool,
    /// Whether keys typed at run time can be kept: `false` in memory mode.
    writable: bool,
    /// A one-time notice about how this source was chosen.
    warning: Option<String>,
    /// The model this run uses when it is not the config's (`--model`).
    selected: Option<agent::ModelRef>,
}

impl KeySource {
    /// The OS keyring, unless [`KEYRING_ENV`] says `memory` or `unavailable`.
    /// Under the service of the Lulu home in force: the default home keeps
    /// lulu's own, another home (`--home`, `LULU_HOME`) has one of its own, so
    /// a sandbox neither reads nor overwrites the user's keys.
    pub(crate) fn from_env() -> Self {
        Self::from_setting_in(
            std::env::var(KEYRING_ENV).ok().as_deref(),
            home_keyring_service(),
        )
    }

    #[cfg(test)]
    fn from_setting(value: Option<&str>) -> Self {
        Self::from_setting_in(value, agent::credentials::DEFAULT_SERVICE.to_string())
    }

    /// [`Self::from_env`] with the keyring `service` and the setting given.
    fn from_setting_in(value: Option<&str>, service: String) -> Self {
        let mut warning = None;
        match value {
            Some("memory") => {
                return Self {
                    store: Arc::new(MemoryStore::new()),
                    migrate: false,
                    writable: false,
                    warning,
                    selected: None,
                };
            }
            Some("unavailable") => {
                return Self {
                    store: Arc::new(MemoryStore::unavailable()),
                    migrate: true,
                    writable: true,
                    warning,
                    selected: None,
                };
            }
            Some(other) if !other.is_empty() => {
                warning = Some(format!(
                    "{KEYRING_ENV}={other} is not recognised (use `memory` or `unavailable`); \
                     using the OS keyring."
                ));
            }
            _ => {}
        }
        Self {
            store: Arc::new(KeyringStore::new(service)),
            migrate: true,
            writable: true,
            warning,
            selected: None,
        }
    }

    /// Say which model this run uses when it is not the config's: it decides
    /// whether the keyring is probed.
    #[must_use]
    pub(crate) fn selecting(mut self, selected: Option<agent::ModelRef>) -> Self {
        self.selected = selected;
        self
    }

    /// The store a running session writes keys to: the keyring, or in memory
    /// mode one that refuses ("no OS keyring is available") so a key typed in
    /// a settings sheet fails loudly instead of being marked as kept in a file.
    pub(crate) fn run_store(&self) -> Arc<dyn CredentialStore> {
        if self.writable {
            Arc::clone(&self.store)
        } else {
            Arc::new(MemoryModeStore)
        }
    }

    /// The warning about how this source was chosen, if there is one.
    pub(crate) fn warning(&self) -> Option<&str> {
        self.warning.as_deref()
    }
}

/// The store a memory-mode session writes keys to: it takes none, and says why.
struct MemoryModeStore;

impl MemoryModeStore {
    fn refusal() -> CredentialError {
        CredentialError::Unavailable(format!(
            "{KEYRING_ENV}=memory keeps keys in memory only; unset it to save a key"
        ))
    }
}

impl CredentialStore for MemoryModeStore {
    fn get(&self, _account: &str) -> Result<Option<SecretString>, CredentialError> {
        Err(Self::refusal())
    }

    fn set(&self, _account: &str, _secret: &SecretString) -> Result<(), CredentialError> {
        Err(Self::refusal())
    }

    fn delete(&self, _account: &str) -> Result<(), CredentialError> {
        Err(Self::refusal())
    }

    fn is_available(&self) -> bool {
        false
    }
}

/// The keyring service of the Lulu home in force: lulu's own for the default
/// home, `lulu-coding-agent:<canonical path>` for any other. A `LULU_HOME` that
/// names the default folder is the default home (compared canonicalised).
pub(crate) fn home_keyring_service() -> String {
    keyring_service_for(
        agent::StorageDirs::lulu_home().root(),
        agent::StorageDirs::default_lulu_home().root(),
    )
}

/// [`home_keyring_service`] for `home`, given the default home `default_home`.
fn keyring_service_for(home: &std::path::Path, default_home: &std::path::Path) -> String {
    let canonical =
        |path: &std::path::Path| std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let is_default = canonical(home) == canonical(default_home);
    agent::credentials::service_for_home(home, is_default)
}

/// What the boot did that the user should hear about, once.
#[derive(Debug, Default)]
pub(crate) struct BootKeys {
    pub(crate) notices: Vec<String>,
}

/// Fetch the keys of the providers the global file marks into `cfg` (the merged
/// runtime config) and `global`, then move the global file's plaintext keys
/// into the keyring, verified by reading each back; `save_global` rewrites the
/// global file, and runs only when something moved. A key that does not verify
/// is left in the file and keeps serving the session; the next start tries
/// again. `project_keys` is a project config file holding a plaintext key: it
/// is warned about, never moved and never rewritten.
pub(crate) fn prepare(
    cfg: &mut Config,
    global: &mut Config,
    source: &KeySource,
    save_global: impl FnOnce(&Config) -> Result<(), String>,
    project_keys: Option<(PathBuf, Vec<ProviderName>)>,
) -> BootKeys {
    let mut boot = BootKeys::default();
    boot.notices.extend(source.warning.clone());
    let outcome = hydrate_pair_for(cfg, global, source.store.as_ref(), source.selected.as_ref());
    if !outcome.is_complete() {
        tracing::warn!(?outcome, "some provider keys could not be fetched");
    }
    if source.migrate {
        let report = migrate_legacy_keys(global, source.store.as_ref());
        report.apply_to(cfg);
        if report.keyring_unavailable() {
            cfg.set_keyring_unavailable(true);
            global.set_keyring_unavailable(true);
        }
        if report.migrated.is_empty() {
            boot.notices.extend(report.notices());
        } else {
            match save_global(global) {
                Ok(()) => {
                    tracing::info!(
                        moved = report.migrated.len(),
                        "moved API keys to the OS keyring"
                    );
                    boot.notices.extend(report.notices());
                }
                Err(error) => {
                    // The keys are in the keyring, but the file still holds them
                    // (the next start finds them verified and removes them).
                    tracing::warn!(%error, "could not rewrite config.yaml after moving keys");
                    let names: Vec<&str> =
                        report.migrated.iter().map(ProviderName::as_str).collect();
                    let plural = names.len() != 1;
                    boot.notices.push(format!(
                        "Your API key{} for {} {} copied to the OS keyring, but config.yaml could \
                         not be rewritten ({error}); the file still holds {}.",
                        if plural { "s" } else { "" },
                        names.join(", "),
                        if plural { "were" } else { "was" },
                        if plural { "them" } else { "it" },
                    ));
                    boot.notices.extend(report.kept_notice());
                }
            }
        }
    }
    if let Some((path, providers)) = project_keys {
        let names: Vec<&str> = providers.iter().map(ProviderName::as_str).collect();
        boot.notices.push(format!(
            "{} holds an API key for {} in plaintext, and lulu keeps using it while it stays \
             there: put the key in the OS keyring and remove it from that file.",
            path.display(),
            names.join(", ")
        ));
    }
    boot
}

/// How long a non-interactive run (`-1`, `acp`) waits for the OS keyring at
/// boot. A locked Keychain over SSH, or a Secret Service that never answers,
/// would otherwise hang a script or an editor with nobody to unlock it; after
/// this the run goes on with the environment's keys and says so. Observed
/// behaviour is documented in the README: a keyring with no UI to prompt
/// answers "unavailable" at once, so this bound is for the one that neither
/// answers nor refuses.
pub(crate) const HEADLESS_WAIT: std::time::Duration = std::time::Duration::from_secs(15);

/// [`prepare`] on its own OS thread (not the runtime's blocking pool, whose
/// shutdown waits for it: a keyring call that never returns must not keep the
/// process alive), for `wait` at most when given. Past the limit the configs
/// come back as loaded, the keyring marked unavailable, and the thread's own
/// rewrite of the global file is called off.
pub(crate) async fn prepare_off_thread(
    cfg: Config,
    global: Config,
    source: KeySource,
    project_keys: Option<(PathBuf, Vec<ProviderName>)>,
    save_global: impl FnOnce(&Config) -> Result<(), String> + Send + 'static,
    wait: Option<std::time::Duration>,
) -> Result<(Config, Config, Vec<String>), String> {
    use std::sync::atomic::{AtomicBool, Ordering};

    let fallback = wait.map(|_| (cfg.clone(), global.clone()));
    // The thread takes the source: remember the service its store keeps keys
    // in, for the configs the timeout returns.
    let service = source.store.keyring_service().map(str::to_string);
    let abandoned = Arc::new(AtomicBool::new(false));
    let (reply, result) = tokio::sync::oneshot::channel();
    let called_off = Arc::clone(&abandoned);
    std::thread::Builder::new()
        .name("lulu-boot-keys".to_string())
        .spawn(move || {
            let (mut cfg, mut global) = (cfg, global);
            let boot = prepare(
                &mut cfg,
                &mut global,
                &source,
                |global| {
                    if called_off.load(Ordering::SeqCst) {
                        return Err("the boot stopped waiting for the keyring".to_string());
                    }
                    save_global(global)
                },
                project_keys,
            );
            let _ = reply.send((cfg, global, boot.notices));
        })
        .map_err(|error| format!("could not start the key boot thread: {error}"))?;
    let stopped = || "fetching provider keys failed unexpectedly".to_string();
    let Some(limit) = wait else {
        return result.await.map_err(|_| stopped());
    };
    if let Ok(outcome) = tokio::time::timeout(limit, result).await {
        return outcome.map_err(|_| stopped());
    }
    abandoned.store(true, Ordering::SeqCst);
    let (mut cfg, mut global) = fallback.ok_or_else(stopped)?;
    cfg.set_keyring_unavailable(true);
    global.set_keyring_unavailable(true);
    cfg.keyring_service.clone_from(&service);
    global.keyring_service = service;
    Ok((
        cfg,
        global,
        vec![format!(
            "The OS keyring did not answer within {} s; keys come from the environment \
             this time.",
            limit.as_secs()
        )],
    ))
}

/// Fetch the keys of `cfg`'s marked providers on an OS thread, for at most
/// `wait` (`lulu engine check`: a non-interactive command that must not hang on
/// a keyring that never answers). Past the limit `cfg` comes back without them,
/// the keyring marked unavailable.
pub(crate) async fn hydrate_off_thread(
    cfg: Config,
    source: KeySource,
    wait: std::time::Duration,
) -> Result<Config, String> {
    let fallback = cfg.clone();
    let (reply, result) = tokio::sync::oneshot::channel();
    std::thread::Builder::new()
        .name("lulu-engine-keys".to_string())
        .spawn(move || {
            let mut cfg = cfg;
            agent::credentials::hydrate_keys_for(
                &mut cfg,
                source.store.as_ref(),
                source.selected.as_ref(),
            );
            let _ = reply.send(cfg);
        })
        .map_err(|error| format!("could not start the key thread: {error}"))?;
    if let Ok(outcome) = tokio::time::timeout(wait, result).await {
        return outcome.map_err(|_| "fetching provider keys failed unexpectedly".to_string());
    }
    let mut cfg = fallback;
    cfg.set_keyring_unavailable(true);
    Ok(cfg)
}

#[cfg(test)]
mod tests;
