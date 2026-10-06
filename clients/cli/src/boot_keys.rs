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
    hydrate_pair, migrate_legacy_keys, CredentialStore, KeyringStore, MemoryStore,
};
use agent::{Config, ProviderName};

/// The environment variable that keeps provider keys in memory only: nothing is
/// written to the OS keyring and an older file's plaintext keys are NOT moved.
/// For a spawned `lulu` in a test, or a machine where the keyring must not be
/// touched; a key typed in the Model tab then lives until the process exits.
pub(crate) const KEYRING_ENV: &str = "LULU_KEYRING";

/// Where this process keeps provider keys.
pub(crate) struct KeySource {
    pub(crate) store: Arc<dyn CredentialStore>,
    /// Whether an older file's plaintext keys are moved into `store`.
    pub(crate) migrate: bool,
}

impl KeySource {
    /// The OS keyring, unless [`KEYRING_ENV`] says `memory`.
    pub(crate) fn from_env() -> Self {
        if std::env::var(KEYRING_ENV).is_ok_and(|value| value == "memory") {
            return Self {
                store: Arc::new(MemoryStore::new()),
                migrate: false,
            };
        }
        Self {
            store: Arc::new(KeyringStore::default()),
            migrate: true,
        }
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
                    boot.notices.push(format!(
                        "Your API keys were copied to the OS keyring, but config.yaml could not be \
                         rewritten ({error}); they are still in the file."
                    ));
                }
            }
        }
    }
    if let Some((path, providers)) = project_keys {
        let names: Vec<&str> = providers.iter().map(ProviderName::as_str).collect();
        boot.notices.push(format!(
            "{} holds an API key for {} in plaintext. It is used for this session only and \
             never moved: put it in the OS keyring (/model) and remove it from that file.",
            path.display(),
            names.join(", ")
        ));
    }
    boot
}

#[cfg(test)]
mod tests;
