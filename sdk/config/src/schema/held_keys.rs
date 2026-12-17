//! The provider keys a config holds for this process, and the OS keyring as
//! this process found it: a part of [`Config`](super::Config) that is never
//! saved.

use std::collections::BTreeMap;

use model::ProviderName;
use secrecy::SecretString;

/// The keys of [`Config::held_keys`](super::Config::held_keys): what this
/// process holds and refused, and whether and where it reaches the OS keyring.
/// Each describes this process, so none is read from or written to a file.
#[derive(Clone, Default)]
pub struct HeldKeys {
    /// The provider keys this process holds: hydrated from the OS keyring at
    /// boot ([`crate::credentials::hydrate_keys`]), handed over by an embedding
    /// host. NEVER serialized (`serde(skip)` is the guarantee no write path can
    /// emit a key), never printed by `Debug` (names only). Read through
    /// [`Config::api_key`](super::Config::api_key); change through
    /// [`Config::set_resolved_key`](super::Config::set_resolved_key) or
    /// [`crate::credentials::set_provider_key`]. Public only because a struct
    /// with a private field cannot be built with `..Default::default()` by
    /// another crate, which every client and test does.
    pub resolved_keys: BTreeMap<ProviderName, SecretString>,
    /// The providers whose saved key was found in the keyring and NOT used: it
    /// was entered for another address, or is not in the format lulu writes
    /// (see [`crate::credentials::KeyRefusal`]). Set by hydration, cleared when
    /// a key is held for the provider again. Never saved. Public for the same
    /// reason as `resolved_keys`.
    pub refused_keys: BTreeMap<ProviderName, crate::credentials::KeyRefusal>,
    /// Whether the OS keyring could not be asked when keys were fetched (none
    /// on this machine, not running, locked without a prompt), as far as this
    /// process has found out; sticky across a reload. Not saved: it describes
    /// this process. Frontends say so beside a missing key. Public only because
    /// a struct with a private field cannot be built with
    /// `..Default::default()` by another crate; read it through
    /// [`Config::keyring_unavailable`](super::Config::keyring_unavailable).
    pub keyring_unavailable: bool,
    /// The OS keyring service this process keeps provider keys in, when it uses
    /// one (`/status` shows it: every home has its own, and the entries of a
    /// deleted sandbox can be found by it). Not saved.
    pub keyring_service: Option<String>,
}
