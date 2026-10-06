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
/// host's explicit key, a key set this session, an old file's key): precedence
/// is the held key, then the keyring, then the environment.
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

/// Why a legacy key stayed in the file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeptReason {
    /// The keyring could not be asked (none on this machine, not running,
    /// locked without a prompt).
    KeyringUnavailable(String),
    /// The keyring refused or failed the write or the read-back.
    KeyringRefused(String),
    /// The write was accepted but reading the entry back gave another value.
    ReadBackMismatch,
    /// The write was accepted but reading the entry back found nothing.
    ReadBackMissing,
}

impl std::fmt::Display for KeptReason {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::KeyringUnavailable(why) => write!(f, "the OS keyring is unavailable ({why})"),
            Self::KeyringRefused(why) => write!(f, "the OS keyring could not store it ({why})"),
            Self::ReadBackMismatch => f.write_str("the keyring returned a different value"),
            Self::ReadBackMissing => f.write_str("the keyring did not return it"),
        }
    }
}

/// What [`migrate_legacy_keys`] did, per provider.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct MigrationReport {
    /// Keys now in the keyring (verified by reading them back), no longer in
    /// the file.
    pub migrated: Vec<ProviderName>,
    /// Keys left in the file, each with the reason. They keep serving the
    /// session and are tried again on the next start.
    pub kept_in_file: Vec<(ProviderName, KeptReason)>,
}

impl MigrationReport {
    /// Nothing was found to migrate.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.migrated.is_empty() && self.kept_in_file.is_empty()
    }

    /// Whether the keyring could not be asked for some key (a locked or absent
    /// one only shows itself when an entry is read or written).
    #[must_use]
    pub fn keyring_unavailable(&self) -> bool {
        self.kept_in_file
            .iter()
            .any(|(_, why)| matches!(why, KeptReason::KeyringUnavailable(_)))
    }

    /// Carry the migrated providers over to another config of the same user
    /// (the merged runtime config next to the global one): the mark set and the
    /// old plaintext field dropped. The key stays held for the session.
    pub fn apply_to(&self, cfg: &mut Config) {
        for name in &self.migrated {
            if let Some(section) = cfg.providers.get_mut(name) {
                section.has_keyring_secret = true;
                section.take_legacy_api_key();
            }
        }
    }

    /// The one-time notices to show, in the words of the ticket: what moved,
    /// and what could not (the longer experience for a missing keyring is the
    /// no-keyring ticket's).
    #[must_use]
    pub fn notices(&self) -> Vec<String> {
        self.moved_notice()
            .into_iter()
            .chain(self.kept_notice())
            .collect()
    }

    /// What moved into the keyring, if anything.
    #[must_use]
    pub fn moved_notice(&self) -> Option<String> {
        if self.migrated.is_empty() {
            return None;
        }
        let names: Vec<&str> = self.migrated.iter().map(ProviderName::as_str).collect();
        let count = names.len();
        Some(format!(
            "Moved {count} API key{} from config.yaml to the OS keyring ({}).",
            if count == 1 { "" } else { "s" },
            names.join(", ")
        ))
    }

    /// What stayed in the file, naming each provider and why, if anything.
    #[must_use]
    pub fn kept_notice(&self) -> Option<String> {
        if self.kept_in_file.is_empty() {
            return None;
        }
        let plural = self.kept_in_file.len() != 1;
        let (keys, verb, still) = if plural {
            ("keys", "are", "they are")
        } else {
            ("key", "is", "it is")
        };
        let unavailable = self
            .kept_in_file
            .iter()
            .all(|(_, why)| matches!(why, KeptReason::KeyringUnavailable(_)));
        let providers: Vec<String> = self
            .kept_in_file
            .iter()
            .map(|(name, _)| name.to_string())
            .collect();
        if unavailable {
            return Some(format!(
                "Could not reach the OS keyring; your API {keys} for {} {verb} still in config.yaml.",
                providers.join(", ")
            ));
        }
        let detail: Vec<String> = self
            .kept_in_file
            .iter()
            .map(|(name, why)| format!("{name}: {why}"))
            .collect();
        Some(format!(
            "Could not move your API {keys} into the OS keyring: {}; {still} still in config.yaml.",
            detail.join("; "),
        ))
    }
}

/// Move the plaintext `api_key`s an older config file holds into the keyring.
///
/// `cfg` must be the user-global config. For each provider with a legacy key:
/// write it to the keyring, READ IT BACK and compare, and only when it matches
/// mark the provider (`has_keyring_secret`) and drop the plaintext field; the
/// caller then saves the config, which is what removes the key from the file.
/// A key that does not verify stays: the field is kept (a save carries it
/// forward unchanged), it keeps serving the session, and the next start tries
/// again. Providers are independent: what verifies is migrated, the rest kept.
///
/// Idempotent: a config with no legacy key does not touch the store, and a
/// second run finds nothing. It does no I/O of its own beyond the store, and
/// must run only from a client's boot path, never from loading a config.
pub fn migrate_legacy_keys(cfg: &mut Config, store: &dyn CredentialStore) -> MigrationReport {
    let mut report = MigrationReport::default();
    let legacy: Vec<(ProviderName, SecretString)> = cfg
        .providers
        .iter()
        .filter_map(|(name, section)| Some((name.clone(), section.legacy_key()?)))
        .collect();
    let mut unavailable: Option<CredentialError> = None;
    for (name, key) in legacy {
        if let Some(error) = &unavailable {
            // The keyring cannot be asked: do not ask again for each provider.
            report.kept_in_file.push((
                name,
                KeptReason::KeyringUnavailable(error.reason().to_string()),
            ));
            continue;
        }
        let account = provider_account(name.as_str());
        match store.set(&account, &key) {
            Ok(()) => {}
            Err(error @ CredentialError::Unavailable(_)) => {
                report.kept_in_file.push((
                    name,
                    KeptReason::KeyringUnavailable(error.reason().to_string()),
                ));
                unavailable = Some(error);
                continue;
            }
            Err(error) => {
                report
                    .kept_in_file
                    .push((name, KeptReason::KeyringRefused(error.reason().to_string())));
                continue;
            }
        }
        match store.get(&account) {
            Ok(Some(back))
                if ExposeSecret::expose_secret(&back) == ExposeSecret::expose_secret(&key) =>
            {
                cfg.apply_key_change(&name, Some(key));
                report.migrated.push(name);
            }
            Ok(Some(_)) => report
                .kept_in_file
                .push((name, KeptReason::ReadBackMismatch)),
            Ok(None) => report
                .kept_in_file
                .push((name, KeptReason::ReadBackMissing)),
            Err(error @ CredentialError::Unavailable(_)) => {
                report.kept_in_file.push((
                    name,
                    KeptReason::KeyringUnavailable(error.reason().to_string()),
                ));
                unavailable = Some(error);
            }
            Err(error) => report
                .kept_in_file
                .push((name, KeptReason::KeyringRefused(error.reason().to_string()))),
        }
    }
    report
}

#[cfg(test)]
mod tests;
