//! Secrets in the operating system's keyring, never in a file.
//!
//! A provider's API key lives in the macOS Keychain, the Linux Secret Service
//! or the Windows Credential Manager, under the service `lulu-coding-agent`
//! and the account `provider:<name>` ([`provider_account`]). This crate is the
//! storage layer only: it knows nothing of providers' config, and it never
//! falls back to a file: with no keyring a call answers
//! [`CredentialError::Unavailable`] and the caller decides what to tell the
//! user.
//!
//! - [`CredentialStore`] is the trait: `get`, `set`, `delete`, `is_available`.
//! - [`KeyringStore`] is the real OS keyring. The native store for the
//!   platform is compiled in explicitly (`keyring-core` plus one store crate
//!   per OS); there is no mock fallback, and an unsupported platform is
//!   `Unavailable`. [`KeyringStore::new`] takes the service so a sandboxed
//!   home can use its own (see `lulu-coding-agent:<path>` in the epic).
//! - [`MemoryStore`] is an in-process store for tests and for a host that
//!   embeds the SDK; [`MemoryStore::unavailable`] is one that has no keyring,
//!   for the callers' no-keyring paths.
//!
//! # Blocking
//!
//! The trait is synchronous: Keychain and Secret Service calls block, and may
//! wait for the user (a Keychain prompt, an unlock dialog). Call `get` and `set`
//! from a thread meant to wait (`spawn_blocking`, boot, a settings save), never
//! from a render path or while holding an async executor thread.
//!
//! # Tests
//!
//! The suite runs against [`MemoryStore`] only. The tests against the real
//! keyring need a logged-in desktop session and are `#[ignore]`d:
//!
//! ```text
//! cargo test -p credential-store -- --ignored
//! ```

use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use keyring_core::api::CredentialStore as PlatformStore;
use secrecy::{ExposeSecret, SecretString};

/// The keyring service lulu keeps its secrets under.
pub const DEFAULT_SERVICE: &str = "lulu-coding-agent";

/// The account a provider's API key is kept under: `provider:<name>`.
#[must_use]
pub fn provider_account(name: &str) -> String {
    format!("provider:{name}")
}

/// Why a secret could not be read, written or deleted. The text never holds a
/// secret.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CredentialError {
    /// There is no keyring to ask: no backend on this platform, no Secret
    /// Service running, or the store is locked and cannot prompt.
    Unavailable(String),
    /// The keyring refused: the user denied access.
    Denied(String),
    /// Anything else the backend reported.
    Backend(String),
}

impl fmt::Display for CredentialError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unavailable(why) => write!(f, "no OS keyring is available: {why}"),
            Self::Denied(why) => write!(f, "the OS keyring denied access: {why}"),
            Self::Backend(why) => write!(f, "the OS keyring failed: {why}"),
        }
    }
}

impl std::error::Error for CredentialError {}

/// Where secrets are kept.
///
/// `account` is the entry's name within the store's service, for a provider
/// [`provider_account`]. See the crate docs on blocking.
pub trait CredentialStore: Send + Sync {
    /// The secret kept under `account`, or `Ok(None)` when there is none.
    fn get(&self, account: &str) -> Result<Option<SecretString>, CredentialError>;

    /// Keep `secret` under `account`, replacing what was there.
    fn set(&self, account: &str, secret: &SecretString) -> Result<(), CredentialError>;

    /// Forget `account`; `Ok` when there was nothing to forget.
    fn delete(&self, account: &str) -> Result<(), CredentialError>;

    /// Whether the store can be used at all: a cheap probe, cached by the real
    /// store. `false` means every call answers [`CredentialError::Unavailable`].
    fn is_available(&self) -> bool;
}

/// An in-process store: for tests, and for a host that embeds the SDK and has
/// no keyring. Nothing leaves the process, and nothing outlives it.
pub struct MemoryStore {
    entries: Mutex<HashMap<String, SecretString>>,
    unavailable: bool,
}

impl MemoryStore {
    /// An empty, working store.
    #[must_use]
    pub fn new() -> Self {
        Self {
            entries: Mutex::new(HashMap::new()),
            unavailable: false,
        }
    }

    /// A store standing in for a machine with no keyring: it is not available
    /// and every call answers [`CredentialError::Unavailable`].
    #[must_use]
    pub fn unavailable() -> Self {
        Self {
            unavailable: true,
            ..Self::new()
        }
    }

    fn guard(&self) -> Result<(), CredentialError> {
        if self.unavailable {
            Err(CredentialError::Unavailable(
                "the in-memory store was built without a keyring".to_string(),
            ))
        } else {
            Ok(())
        }
    }
}

impl Default for MemoryStore {
    fn default() -> Self {
        Self::new()
    }
}

/// Counts, never contents.
impl fmt::Debug for MemoryStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let entries = self
            .entries
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .len();
        f.debug_struct("MemoryStore")
            .field("entries", &entries)
            .field("unavailable", &self.unavailable)
            .finish()
    }
}

impl CredentialStore for MemoryStore {
    fn get(&self, account: &str) -> Result<Option<SecretString>, CredentialError> {
        self.guard()?;
        let entries = self.entries.lock().unwrap_or_else(PoisonError::into_inner);
        Ok(entries
            .get(account)
            .map(|secret| SecretString::from(secret.expose_secret().to_string())))
    }

    fn set(&self, account: &str, secret: &SecretString) -> Result<(), CredentialError> {
        self.guard()?;
        let copy = SecretString::from(secret.expose_secret().to_string());
        self.entries
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(account.to_string(), copy);
        Ok(())
    }

    fn delete(&self, account: &str) -> Result<(), CredentialError> {
        self.guard()?;
        self.entries
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(account);
        Ok(())
    }

    fn is_available(&self) -> bool {
        !self.unavailable
    }
}

/// The OS keyring under one service.
///
/// The platform's store is opened on first use and the outcome is kept, so a
/// machine with no keyring answers [`CredentialStore::is_available`] without
/// trying again.
pub struct KeyringStore {
    service: String,
    backend: OnceLock<Result<Arc<PlatformStore>, CredentialError>>,
}

impl KeyringStore {
    /// The keyring under `service`: sandboxed homes use their own, so they
    /// neither share nor read each other's entries.
    #[must_use]
    pub fn new(service: impl Into<String>) -> Self {
        Self {
            service: service.into(),
            backend: OnceLock::new(),
        }
    }

    /// The service entries are kept under.
    #[must_use]
    pub fn service(&self) -> &str {
        &self.service
    }

    /// The vendor of the native store in use (a crate URL), or why there is
    /// none. Opens the store if it has not been.
    pub fn backend_name(&self) -> Result<String, CredentialError> {
        self.backend().map(|store| store.vendor())
    }

    /// What this build compiles in for the platform it runs on, whether or not
    /// a keyring is running: the native store's crate, or `None` on a
    /// platform with none (every call is then `Unavailable`).
    #[must_use]
    pub const fn platform_backend() -> Option<&'static str> {
        platform::NAME
    }

    fn backend(&self) -> Result<&Arc<PlatformStore>, CredentialError> {
        self.backend
            .get_or_init(platform::open)
            .as_ref()
            .map_err(Clone::clone)
    }

    fn entry(&self, account: &str) -> Result<keyring_core::Entry, CredentialError> {
        self.backend()?
            .build(&self.service, account, None)
            .map_err(classify)
    }
}

impl Default for KeyringStore {
    /// The keyring under [`DEFAULT_SERVICE`].
    fn default() -> Self {
        Self::new(DEFAULT_SERVICE)
    }
}

impl fmt::Debug for KeyringStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("KeyringStore")
            .field("service", &self.service)
            .finish_non_exhaustive()
    }
}

impl CredentialStore for KeyringStore {
    fn get(&self, account: &str) -> Result<Option<SecretString>, CredentialError> {
        match self.entry(account)?.get_password() {
            Ok(secret) => Ok(Some(SecretString::from(secret))),
            Err(keyring_core::Error::NoEntry) => Ok(None),
            Err(error) => Err(classify(error)),
        }
    }

    fn set(&self, account: &str, secret: &SecretString) -> Result<(), CredentialError> {
        self.entry(account)?
            .set_password(secret.expose_secret())
            .map_err(classify)
    }

    fn delete(&self, account: &str) -> Result<(), CredentialError> {
        match self.entry(account)?.delete_credential() {
            Ok(()) | Err(keyring_core::Error::NoEntry) => Ok(()),
            Err(error) => Err(classify(error)),
        }
    }

    fn is_available(&self) -> bool {
        self.backend().is_ok()
    }
}

/// Map the backend's error: nothing to ask or locked without a prompt is
/// `Unavailable`, a refusal is `Denied`, the rest `Backend`.
///
/// The platform error carries its reason only as text, so the two refusal
/// cases are told apart by it: the words a user's "no" and a missing service
/// use. The text of a platform error never holds the secret.
fn classify(error: keyring_core::Error) -> CredentialError {
    use keyring_core::Error as E;
    let text = error.to_string();
    match error {
        E::NoDefaultStore => CredentialError::Unavailable(text),
        E::NoStorageAccess(_) if says_denied(&text) => CredentialError::Denied(text),
        E::NoStorageAccess(_) => CredentialError::Unavailable(text),
        E::PlatformFailure(_) if says_denied(&text) => CredentialError::Denied(text),
        E::PlatformFailure(_) if says_no_service(&text) => CredentialError::Unavailable(text),
        _ => CredentialError::Backend(text),
    }
}

fn says_denied(text: &str) -> bool {
    let text = text.to_ascii_lowercase();
    [
        "denied",
        "cancel",
        "not authorized",
        "authorization failed",
        "access is denied",
    ]
    .iter()
    .any(|word| text.contains(word))
}

fn says_no_service(text: &str) -> bool {
    let text = text.to_ascii_lowercase();
    [
        "no secret service",
        "not provided by any",
        "serviceunknown",
        "service unknown",
        "not running",
        "connection refused",
        "no such file or directory",
        "failed to connect",
        "locked",
    ]
    .iter()
    .any(|word| text.contains(word))
}

/// The native store this platform has, opened explicitly: never a mock.
#[cfg(target_os = "macos")]
mod platform {
    use super::{classify, Arc, CredentialError, PlatformStore};

    pub(super) const NAME: Option<&str> = Some("apple-native-keyring-store");

    pub(super) fn open() -> Result<Arc<PlatformStore>, CredentialError> {
        let store: Arc<PlatformStore> =
            apple_native_keyring_store::keychain::Store::new().map_err(classify)?;
        Ok(store)
    }
}

#[cfg(target_os = "windows")]
mod platform {
    use super::{classify, Arc, CredentialError, PlatformStore};

    pub(super) const NAME: Option<&str> = Some("windows-native-keyring-store");

    pub(super) fn open() -> Result<Arc<PlatformStore>, CredentialError> {
        let store: Arc<PlatformStore> =
            windows_native_keyring_store::Store::new().map_err(classify)?;
        Ok(store)
    }
}

#[cfg(all(
    unix,
    not(any(target_os = "macos", target_os = "ios", target_os = "android"))
))]
mod platform {
    use super::{classify, Arc, CredentialError, PlatformStore};

    pub(super) const NAME: Option<&str> = Some("zbus-secret-service-keyring-store");

    pub(super) fn open() -> Result<Arc<PlatformStore>, CredentialError> {
        let store: Arc<PlatformStore> =
            zbus_secret_service_keyring_store::Store::new().map_err(classify)?;
        Ok(store)
    }
}

#[cfg(not(any(
    target_os = "macos",
    target_os = "windows",
    all(
        unix,
        not(any(target_os = "macos", target_os = "ios", target_os = "android"))
    )
)))]
mod platform {
    use super::{Arc, CredentialError, PlatformStore};

    pub(super) const NAME: Option<&str> = None;

    pub(super) fn open() -> Result<Arc<PlatformStore>, CredentialError> {
        Err(CredentialError::Unavailable(
            "this platform has no supported OS keyring".to_string(),
        ))
    }
}

#[cfg(test)]
mod tests;
