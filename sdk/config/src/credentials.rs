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
//! # A key is bound to the address it was entered for
//!
//! The entry in the keyring is not the bare key: it is a [`BoundKey`], the key
//! with the `base_url` (normalised as `key_route` compares addresses) and the
//! protocol it was entered for. Every writer records the address with the key
//! ([`bound_key`]), and hydration uses a key only where the recorded address is
//! the provider's own now ([`same_key_address`]): a mismatch, or an entry that
//! is not in the format (a bare key, a damaged value), is not used and is
//! recorded as a [`KeyRefusal`] for the client to say once. So no sequence of
//! lulu processes, however they interleave their keyring and file writes, can
//! send a key to a server it was not entered for: the keyring entry itself says
//! where its key goes, and the file's `has_keyring_secret` only says there is
//! one to ask for.
//!
//! The comparison is by the normalised address (`HTTPS://Host:443/v1/` is
//! `https://host/v1`), and conservative where it cannot be sure: no `base_url`
//! (the protocol's own cloud) is not the same as that cloud written out, so a
//! key entered one way is refused the other way and entered again.
//!
//! Both doors are blocking (see `credential_store`): call them from a thread
//! meant to wait. The client picks the store (`KeyringStore`); an SDK host
//! passes keys programmatically ([`Config::set_resolved_key`]) or stores them
//! with [`set_provider_key`], and uses `MemoryStore`.

pub use credential_store::{
    mcp_server_account, parse_mcp_server_account, provider_account, service_for_home, BindError,
    BoundKey, CredentialError, CredentialStore, KeyAddress, KeyringStore, MemoryStore,
    DEFAULT_SERVICE, MCP_ACCOUNT_PREFIX, RETRY_AFTER,
};
use model::ProviderName;
pub use secrecy::{ExposeSecret, SecretString};

use crate::Config;

/// Why a saved key was found in the keyring and not used.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyRefusal {
    /// It was entered for another address than the provider has now (another
    /// lulu process re-pointed the provider, or the file was edited), or the
    /// provider's own address cannot be told: the user enters the key again.
    OtherAddress,
    /// It is not in the format lulu writes: a bare key from before keys were
    /// bound, a value something else wrote, a damaged one, or one a newer lulu
    /// wrote. It is never used, and its text is never shown.
    Unreadable,
    /// A newer lulu wrote it (a later version of the format): it is not used,
    /// and entering the key again would replace the newer lulu's entry.
    NewerLulu,
}

/// The address `provider` has in `cfg`: where its key is sent, as a keyring
/// entry records it (the `base_url` normalised, the protocol resolved). `None`
/// when the provider has no protocol (it is not configured).
#[must_use]
pub fn key_address(cfg: &Config, provider: &ProviderName) -> Option<KeyAddress> {
    crate::schema::Address::of(cfg, provider).for_key()
}

/// Whether `recorded` (read from a keyring entry) is the address `current`
/// names. Both `base_url`s are normalised again here, so a spelling that does
/// not change the destination (a trailing slash, the case of the host, a default
/// port) matches; no `base_url` (the protocol's own cloud) matches only no
/// `base_url`.
#[must_use]
pub fn same_key_address(recorded: &KeyAddress, current: &KeyAddress) -> bool {
    recorded.protocol == current.protocol
        && crate::loader::key_route::same_address(
            recorded.base_url.as_deref(),
            current.base_url.as_deref(),
        )
}

/// `key` bound to the address `provider` has in `cfg`: what a writer stores.
/// Refused when the provider has no protocol or an address an entry could not
/// record (see [`ensure_recordable`]).
pub fn bound_key(
    cfg: &Config,
    provider: &ProviderName,
    key: SecretString,
) -> Result<BoundKey, KeyChangeError> {
    ensure_recordable(cfg, provider)?;
    key_address(cfg, provider)
        .map(|address| BoundKey::new(key, address))
        .ok_or_else(|| not_recordable(provider))
}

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
    /// Providers whose saved key was read and NOT used, with why: it was entered
    /// for another address, or is not in the format lulu writes. A client says
    /// so once ([`Config::refused_keys`] holds the same, for its notice).
    pub refused: Vec<(ProviderName, KeyRefusal)>,
}

impl Hydration {
    /// Whether every provider that should have a key has one.
    #[must_use]
    pub fn is_complete(&self) -> bool {
        self.unavailable.is_none()
            && self.failed.is_empty()
            && self.missing.is_empty()
            && self.not_asked.is_empty()
            && self.refused.is_empty()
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

/// [`hydrate_keys`] where `selected_model` is the model the run uses when it is not
/// the config's own (`--model` on the command line): it decides whether the
/// keyring is probed (see [`Config::keyring_unavailable`]).
pub fn hydrate_keys_for(
    cfg: &mut Config,
    store: &dyn CredentialStore,
    selected_model: Option<&model::ModelRef>,
) -> Hydration {
    let mut outcome = Hydration::default();
    cfg.held_keys.keyring_service = store.keyring_service().map(str::to_string);
    let marked: Vec<ProviderName> = cfg
        .providers
        .iter()
        .filter(|(name, section)| {
            section.has_keyring_secret && !cfg.held_keys.resolved_keys.contains_key(*name)
        })
        .map(|(name, _)| name.clone())
        .collect();
    for name in &marked {
        cfg.held_keys.refused_keys.remove(name);
    }
    for (index, name) in marked.iter().enumerate() {
        match store.get(&provider_account(name.as_str())) {
            Ok(Some(stored)) => match unbind(cfg, name, &stored) {
                Ok(key) => cfg.set_resolved_key(name, Some(key)),
                Err(refusal) => {
                    // The text of the entry is never logged or shown.
                    tracing::warn!(provider = %name, ?refusal, "a saved provider key is not used");
                    cfg.held_keys.refused_keys.insert(name.clone(), refusal);
                    outcome.refused.push((name.clone(), refusal));
                }
            },
            Ok(None) => outcome.missing.push(name.clone()),
            Err(error) if error.is_unavailable() => {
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
            || (selection_needs_key(cfg, selected_model) && !store.is_available()),
    );
    outcome
}

/// The key inside `stored`, when it was entered for the address `provider` has in
/// `cfg`.
fn unbind(
    cfg: &Config,
    provider: &ProviderName,
    stored: &SecretString,
) -> Result<SecretString, KeyRefusal> {
    let bound = BoundKey::decode(stored).map_err(|error| match error {
        BindError::NewerVersion => KeyRefusal::NewerLulu,
        _ => KeyRefusal::Unreadable,
    })?;
    match key_address(cfg, provider) {
        Some(current) if same_key_address(bound.address(), &current) => Ok(bound.into_key()),
        _ => Err(KeyRefusal::OtherAddress),
    }
}

/// Whether the selected model's provider cannot run yet for want of a key: the
/// official cloud (no `base_url`) with none held or in the environment.
fn selection_needs_key(cfg: &Config, selected_model: Option<&model::ModelRef>) -> bool {
    selected_model
        .or(cfg.model.as_ref())
        .is_some_and(|selected_model| {
            cfg.provider_base_url(&selected_model.provider).is_none()
                && cfg.api_key(&selected_model.provider).is_none()
        })
}

/// Hydrate the merged runtime config and the user-global one from ONE round
/// of keyring reads: the global file's marks decide which providers are asked
/// (a project file's are ignored by the merge), and the merged config takes the
/// keys the global one fetched.
pub fn hydrate_pair(
    merged_cfg: &mut Config,
    global_cfg: &mut Config,
    store: &dyn CredentialStore,
) -> Hydration {
    hydrate_pair_for(merged_cfg, global_cfg, store, None)
}

/// [`hydrate_pair`] with the run's own selection ([`hydrate_keys_for`]).
pub fn hydrate_pair_for(
    merged_cfg: &mut Config,
    global_cfg: &mut Config,
    store: &dyn CredentialStore,
    selected_model: Option<&model::ModelRef>,
) -> Hydration {
    let held_before: Vec<ProviderName> =
        global_cfg.held_keys.resolved_keys.keys().cloned().collect();
    let outcome = hydrate_keys_for(global_cfg, store, selected_model);
    merged_cfg
        .held_keys
        .keyring_service
        .clone_from(&global_cfg.held_keys.keyring_service);
    let fetched: Vec<(ProviderName, SecretString)> = global_cfg
        .held_keys
        .resolved_keys
        .iter()
        .filter(|(name, _)| {
            merged_cfg
                .providers
                .get(*name)
                .is_some_and(|section| section.has_keyring_secret)
        })
        // A key the keyring gave was entered for the global document's address:
        // the merged view holds it only while it has that address too, or while a
        // project config that moved it has it withheld (`Config::api_key` then
        // answers `None`, and the key is still there for what restores it: a
        // failed delete, the form's warning, the flag at the saved address).
        .filter(|(name, _)| {
            held_before.contains(name)
                || merged_cfg.key_withheld(name).is_some()
                || same_route(global_cfg, merged_cfg, name)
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
        if !merged_cfg.held_keys.resolved_keys.contains_key(&name) {
            merged_cfg.set_resolved_key(&name, Some(key));
        }
    }
    for (name, refusal) in &global_cfg.held_keys.refused_keys {
        if merged_cfg.providers.contains_key(name)
            && !merged_cfg.held_keys.resolved_keys.contains_key(name)
        {
            merged_cfg
                .held_keys
                .refused_keys
                .insert(name.clone(), *refusal);
        }
    }
    // The merged selection may differ from the global one (a project's model).
    merged_cfg.set_keyring_unavailable(
        merged_cfg.keyring_unavailable()
            || global_cfg.keyring_unavailable()
            || (selection_needs_key(merged_cfg, selected_model) && !store.is_available()),
    );
    outcome
}

/// Whether `provider` has the same address in `global_cfg` and `merged_cfg`.
fn same_route(global_cfg: &Config, merged_cfg: &Config, provider: &ProviderName) -> bool {
    match (
        key_address(global_cfg, provider),
        key_address(merged_cfg, provider),
    ) {
        (Some(global_address), Some(merged_address)) => {
            same_key_address(&global_address, &merged_address)
        }
        _ => false,
    }
}

fn not_recordable(provider: &ProviderName) -> KeyChangeError {
    KeyChangeError::NotRecordable(format!(
        "provider \"{provider}\" has no protocol, so a key for it cannot be recorded"
    ))
}

/// Refuse a provider whose key could not be recorded: one with no resolvable
/// protocol (it is not configured), whose key would then sit in the keyring with
/// nothing in the file to fetch it, or whose address an entry cannot hold (a
/// line break in its `base_url`).
pub fn ensure_recordable(cfg: &Config, provider: &ProviderName) -> Result<(), KeyChangeError> {
    let address = key_address(cfg, provider).ok_or_else(|| not_recordable(provider))?;
    BoundKey::new(SecretString::from(String::new()), address)
        .encode()
        .map(|_| ())
        .map_err(|error| {
            KeyChangeError::NotRecordable(format!(
                "provider \"{provider}\": {error}, so a key for it cannot be recorded"
            ))
        })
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
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotRecordable(why) => formatter.write_str(why),
            Self::Keyring(error) => error.fmt(formatter),
        }
    }
}

impl std::error::Error for KeyChangeError {}

impl From<CredentialError> for KeyChangeError {
    fn from(error: CredentialError) -> Self {
        Self::Keyring(error)
    }
}

/// Write `provider`'s key into the keyring (`Some`, with the address it is
/// entered for) or delete it (`None`) and touch nothing else: the half of
/// [`set_provider_key`] a caller that applies the change to several configs
/// itself ([`Config::apply_key_change`]) runs once. The error comes back as is:
/// there is no plaintext fallback.
pub fn write_provider_key(
    store: &dyn CredentialStore,
    provider: &ProviderName,
    key: Option<&BoundKey>,
) -> Result<(), CredentialError> {
    let account = provider_account(provider.as_str());
    match key {
        Some(bound) => {
            let stored = bound
                .encode()
                .map_err(|error| CredentialError::Backend(error.to_string()))?;
            store.set(&account, &stored)
        }
        None => store.delete(&account),
    }
}

/// Keep `key` in the keyring as `provider`'s key, bound to the address `cfg`
/// has for it, and touch nothing else (no config changes): for a host that has
/// its config already and only needs the entry written, and for a test that
/// seeds a store.
pub fn store_provider_key(
    store: &dyn CredentialStore,
    cfg: &Config,
    provider: &ProviderName,
    key: SecretString,
) -> Result<(), KeyChangeError> {
    let bound = bound_key(cfg, provider, key)?;
    write_provider_key(store, provider, Some(&bound))?;
    Ok(())
}

/// The key `provider` has saved in the keyring, with the address it was entered
/// for: `Ok(None)` when there is no entry. An entry that is not in the format
/// lulu writes is `Err(BindError)` inside, never the text.
pub fn read_provider_key(
    store: &dyn CredentialStore,
    provider: &ProviderName,
) -> Result<Option<Result<BoundKey, BindError>>, CredentialError> {
    Ok(store
        .get(&provider_account(provider.as_str()))?
        .map(|stored| BoundKey::decode(&stored)))
}

/// Set (`Some`) or remove (`None`) `provider`'s key: the keyring first, then
/// `cfg` (it holds the key and `has_keyring_secret` follows). `cfg` must be
/// the user-global config: the caller saves it, and the file records only the
/// mark, never the key. The entry records the address `cfg` has for the provider
/// ([`key_address`]): the key is used only where it was entered.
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
    if let Some(key) = key {
        let bound = bound_key(cfg, provider, key)?;
        write_provider_key(store, provider, Some(&bound))?;
        cfg.apply_key_change(provider, Some(bound.into_key()));
    } else {
        write_provider_key(store, provider, None)?;
        cfg.apply_key_change(provider, None);
    }
    Ok(())
}

#[cfg(test)]
mod tests;
