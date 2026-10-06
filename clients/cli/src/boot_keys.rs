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
    hydrate_pair, migrate_legacy_keys, CredentialError, CredentialStore, KeyringStore, MemoryStore,
    SecretString,
};
use agent::{Config, ProviderName};

/// The environment variable that keeps provider keys in memory only: nothing is
/// written to the OS keyring and an older file's plaintext keys are NOT moved.
/// For a spawned `lulu` in a test, or a machine where the keyring must not be
/// touched. A key typed in the Model tab is refused in this mode (there is
/// nowhere to keep it that outlives the process, and the file must not claim it
/// is in the keyring). Only `memory` is recognised; any other value is reported
/// and the keyring is used.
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
}

impl KeySource {
    /// The OS keyring, unless [`KEYRING_ENV`] says `memory`.
    pub(crate) fn from_env() -> Self {
        Self::from_setting(std::env::var(KEYRING_ENV).ok().as_deref())
    }

    fn from_setting(value: Option<&str>) -> Self {
        let mut warning = None;
        match value {
            Some("memory") => {
                return Self {
                    store: Arc::new(MemoryStore::new()),
                    migrate: false,
                    writable: false,
                    warning,
                };
            }
            Some(other) if !other.is_empty() => {
                warning = Some(format!(
                    "{KEYRING_ENV}={other} is not recognised (the only value is `memory`); \
                     using the OS keyring."
                ));
            }
            _ => {}
        }
        Self {
            store: Arc::new(KeyringStore::default()),
            migrate: true,
            writable: true,
            warning,
        }
    }

    /// The store a running session writes keys to: the keyring, or in memory
    /// mode one that refuses ("no OS keyring is available") so a key typed in
    /// the Model tab fails loudly instead of being marked as kept in a file.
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
    let outcome = hydrate_pair(cfg, global, source.store.as_ref());
    if !outcome.is_complete() {
        tracing::warn!(?outcome, "some provider keys could not be fetched");
    }
    if source.migrate {
        let report = migrate_legacy_keys(global, source.store.as_ref());
        report.apply_to(cfg);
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

#[cfg(test)]
mod tests;
