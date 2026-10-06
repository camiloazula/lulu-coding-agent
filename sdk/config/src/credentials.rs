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
    provider_account, CredentialError, CredentialStore, KeyringStore, MemoryStore, DEFAULT_SERVICE,
    RETRY_AFTER,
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
    /// Providers marked `has_keyring_secret` whose entry is not in the keyring.
    pub missing: Vec<ProviderName>,
}

impl Hydration {
    /// Whether every provider that should have a key has one.
    #[must_use]
    pub fn is_complete(&self) -> bool {
        self.unavailable.is_none() && self.failed.is_empty() && self.missing.is_empty()
    }
}

/// Fetch the key of every provider marked `has_keyring_secret` into `cfg`.
///
/// A provider without the mark is never asked. An unavailable keyring leaves
/// the keys unset and stops asking; it never panics and never writes anything.
/// Keys `cfg` already holds for unmarked providers (a host's, an old file's)
/// are left alone.
pub fn hydrate_keys(cfg: &mut Config, store: &dyn CredentialStore) -> Hydration {
    let mut outcome = Hydration::default();
    let marked: Vec<ProviderName> = cfg
        .providers
        .iter()
        .filter(|(_, section)| section.has_keyring_secret)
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
                outcome.missing.extend(marked[index..].iter().cloned());
                break;
            }
            Err(error) => {
                tracing::warn!(provider = %name, %error, "could not read a provider key");
                outcome.failed.push((name.clone(), error));
            }
        }
    }
    outcome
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
    let outcome = hydrate_keys(global, store);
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
        merged.set_resolved_key(&name, Some(key));
    }
    outcome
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
/// changes, not the keyring, not `cfg`: there is no plaintext fallback.
pub fn set_provider_key(
    store: &dyn CredentialStore,
    cfg: &mut Config,
    provider: &ProviderName,
    key: Option<SecretString>,
) -> Result<(), CredentialError> {
    write_provider_key(store, provider, key.as_ref())?;
    cfg.apply_key_change(provider, key);
    Ok(())
}

#[cfg(test)]
mod tests;
