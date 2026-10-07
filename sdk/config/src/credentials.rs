//! Provider keys: from the OS keyring into a [`Config`], and back.
//!
//! A config file cannot hold a key. A provider's key lives in the OS keyring
//! (`credential-store`), and a [`Config`] carries only the keys this process
//! has fetched ([`Config::api_key`] reads them). This module is the two doors:
//!
//! - [`hydrate_keys`] fetches the key of every provider the user-global file
//!   says has one (`has_keyring_secret`), and no other: a provider that never
//!   had a key (a local engine) never touches the keyring, so it never meets a
//!   prompt or waits offline.
//! - [`set_provider_key`] is the one function that sets or removes a provider's
//!   key. It writes the keyring first and changes nothing when that fails: there
//!   is no plaintext fallback, ever.
//!
//! Both are blocking (see `credential_store`): call them from a thread meant to
//! wait. The client picks the store (`KeyringStore`); an SDK host passes keys
//! programmatically and uses `MemoryStore`.

pub use credential_store::{
    provider_account, service_for_home, CredentialError, CredentialStore, KeyringStore,
    MemoryStore, DEFAULT_SERVICE, RETRY_AFTER,
};
use model::ProviderName;
pub use secrecy::{ExposeSecret, SecretString};

use crate::Config;

/// What [`hydrate_keys`] could not do, for the notice a client shows (the
/// "no keyring" experience). Everything else it did.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Hydration {
    /// The keyring itself could not be asked (none on this machine, not
    /// running, locked without a prompt): the remaining providers were not
    /// asked, and their keys are unset.
    pub unavailable: Option<CredentialError>,
    /// Providers whose lookup failed for another reason (a refusal, a backend
    /// failure), with that reason.
    pub failed: Vec<(ProviderName, CredentialError)>,
    /// Providers marked `has_keyring_secret` whose entry is not in the keyring
    /// (the keyring answered and has no such entry).
    pub missing: Vec<ProviderName>,
    /// Providers whose key was not fetched because the keyring was unavailable
    /// (the one whose read failed and every one after it); their marks must
    /// stay, since nothing says their keys are gone.
    pub not_asked: Vec<ProviderName>,
}

impl Hydration {
    /// Whether every provider that should have a key has one.
    #[must_use]
    pub fn is_complete(&self) -> bool {
        self.unavailable.is_none()
            && self.failed.is_empty()
            && self.missing.is_empty()
            && self.not_asked.is_empty()
    }
}

/// Fetch the key of every provider marked `has_keyring_secret` into `cfg`.
///
/// A provider without the mark is never asked. An unavailable keyring leaves
/// the keys unset and stops asking; it never panics and never writes anything.
/// A key `cfg` already holds wins over the keyring and is not asked for (a
/// host's explicit key, a key set this session): precedence is the held key, then
/// the keyring, then the environment.
pub fn hydrate_keys(cfg: &mut Config, store: &dyn CredentialStore) -> Hydration {
    hydrate_keys_for(cfg, store, None)
}

/// [`hydrate_keys`] where `selected` is the model the run uses when it is not
/// the config's own (`--model` on the command line): it decides whether the
/// keyring is probed (see [`Config::keyring_unavailable`]).
pub fn hydrate_keys_for(
    cfg: &mut Config,
    store: &dyn CredentialStore,
    selected: Option<&model::ModelRef>,
) -> Hydration {
    let mut outcome = Hydration::default();
    cfg.keyring_service = store.keyring_service().map(str::to_string);
    let marked: Vec<ProviderName> = cfg
        .providers
        .iter()
        .filter(|(name, section)| {
            section.has_keyring_secret && !cfg.resolved_keys.contains_key(*name)
        })
        .map(|(name, _)| name.clone())
        .collect();
    for (index, name) in marked.iter().enumerate() {
        match store.get(&provider_account(name.as_str())) {
            Ok(Some(key)) => cfg.set_resolved_key(name, Some(key)),
            Ok(None) => outcome.missing.push(name.clone()),
            Err(error @ CredentialError::Unavailable(_)) => {
                tracing::warn!(%error, "the OS keyring is unavailable; provider keys are unset");
                outcome.unavailable = Some(error);
                // Nothing more to ask: the rest are unset too.
                outcome.not_asked.extend(marked[index..].iter().cloned());
                break;
            }
            Err(error) => {
                tracing::warn!(provider = %name, %error, "could not read a provider key");
                outcome.failed.push((name.clone(), error));
            }
        }
    }
    // Frontends say "keyring unavailable" beside a key that is missing. A
    // locked or absent keyring shows itself when a read fails; otherwise it is
    // probed only when the selected model is one that cannot run without a key
    // (the official cloud, no key yet), so a setup that needs no key never opens
    // the keyring (on Linux that can wait on the Secret Service).
    cfg.set_keyring_unavailable(
        cfg.keyring_unavailable()
            || outcome.unavailable.is_some()
            || (selection_needs_key(cfg, selected) && !store.is_available()),
    );
    outcome
}

/// Whether the selected model's provider cannot run yet for want of a key: the
/// official cloud (no `base_url`) with none held or in the environment.
fn selection_needs_key(cfg: &Config, selected: Option<&model::ModelRef>) -> bool {
    selected.or(cfg.model.as_ref()).is_some_and(|selected| {
        cfg.provider_base_url(&selected.provider).is_none()
            && cfg.api_key(&selected.provider).is_none()
    })
}

/// Hydrate the merged runtime config and the user-global one from ONE round
/// of keyring reads: the global file's marks decide which providers are asked
/// (a project file's are ignored by the merge), and the merged config takes the
/// keys the global one fetched.
pub fn hydrate_pair(
    merged: &mut Config,
    global: &mut Config,
    store: &dyn CredentialStore,
) -> Hydration {
    hydrate_pair_for(merged, global, store, None)
}

/// [`hydrate_pair`] with the run's own selection ([`hydrate_keys_for`]).
pub fn hydrate_pair_for(
    merged: &mut Config,
    global: &mut Config,
    store: &dyn CredentialStore,
    selected: Option<&model::ModelRef>,
) -> Hydration {
    let outcome = hydrate_keys_for(global, store, selected);
    merged.keyring_service.clone_from(&global.keyring_service);
    let fetched: Vec<(ProviderName, SecretString)> = global
        .resolved_keys
        .iter()
        .filter(|(name, _)| {
            merged
                .providers
                .get(*name)
                .is_some_and(|section| section.has_keyring_secret)
        })
        .map(|(name, key)| {
            (
                name.clone(),
                SecretString::from(ExposeSecret::expose_secret(key).to_string()),
            )
        })
        .collect();
    for (name, key) in fetched {
        // A key the merged config already holds (an old project file's, a
        // host's) wins, as `hydrate_keys` documents.
        if !merged.resolved_keys.contains_key(&name) {
            merged.set_resolved_key(&name, Some(key));
        }
    }
    // The merged selection may differ from the global one (a project's model).
    merged.set_keyring_unavailable(
        merged.keyring_unavailable()
            || global.keyring_unavailable()
            || (selection_needs_key(merged, selected) && !store.is_available()),
    );
    outcome
}

/// Refuse a provider whose entry could not be saved with its mark: one with no
/// resolvable protocol (it is not configured), whose key would then sit in the
/// keyring with nothing in the file to fetch it.
pub fn ensure_recordable(cfg: &Config, provider: &ProviderName) -> Result<(), KeyChangeError> {
    if cfg.protocol_of(provider).is_none() {
        return Err(KeyChangeError::NotRecordable(format!(
            "provider \"{provider}\" has no protocol, so a key for it cannot be recorded"
        )));
    }
    Ok(())
}

/// Why [`set_provider_key`] changed nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyChangeError {
    /// The provider could not have its mark saved (see [`ensure_recordable`]);
    /// the keyring was not touched.
    NotRecordable(String),
    /// The keyring refused or failed; nothing was written anywhere.
    Keyring(CredentialError),
}

impl std::fmt::Display for KeyChangeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotRecordable(why) => f.write_str(why),
            Self::Keyring(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for KeyChangeError {}

impl From<CredentialError> for KeyChangeError {
    fn from(error: CredentialError) -> Self {
        Self::Keyring(error)
    }
}

/// Write `provider`'s key into the keyring (`Some`) or delete it (`None`) and
/// touch nothing else: the half of [`set_provider_key`] a caller that applies
/// the change to several configs itself ([`Config::apply_key_change`]) runs
/// once. The error comes back as is: there is no plaintext fallback.
pub fn write_provider_key(
    store: &dyn CredentialStore,
    provider: &ProviderName,
    key: Option<&SecretString>,
) -> Result<(), CredentialError> {
    let account = provider_account(provider.as_str());
    match key {
        Some(key) => store.set(&account, key),
        None => store.delete(&account),
    }
}

/// Set (`Some`) or remove (`None`) `provider`'s key: the keyring first, then
/// `cfg` (it holds the key and `has_keyring_secret` follows). `cfg` must be
/// the user-global config: the caller saves it, and the file records only the
/// mark, never the key.
///
/// When the keyring cannot be written the error comes back and NOTHING
/// changes, not the keyring, not `cfg`: there is no plaintext fallback. A
/// provider `cfg` knows no protocol for is refused first, before the keyring is
/// touched: its section could not be saved, so the mark would be lost and the
/// key never fetched.
pub fn set_provider_key(
    store: &dyn CredentialStore,
    cfg: &mut Config,
    provider: &ProviderName,
    key: Option<SecretString>,
) -> Result<(), KeyChangeError> {
    ensure_recordable(cfg, provider)?;
    write_provider_key(store, provider, key.as_ref())?;
    cfg.apply_key_change(provider, key);
    Ok(())
}

#[cfg(test)]
mod tests;
