//! Secrets in the operating system's keyring, never in a file.
//!
//! A provider's API key lives in the macOS Keychain, the Linux Secret Service
//! or the Windows Credential Manager, under the service of the Lulu home
//! ([`service_for_home`]: `lulu-coding-agent:<canonical path of the home>`)
//! and the account `provider:<name>` ([`provider_account`]); an MCP server's
//! secret under `mcp:<server>:<variable>` ([`mcp_server_account`]). This crate is the
//! storage layer only: it knows nothing of providers' config, and it never
//! falls back to a file: with no keyring a call answers
//! [`CredentialError::Unavailable`] (or [`CredentialError::Off`], where the
//! person chose to leave it alone) and the caller decides what to tell the
//! user.
//!
//! - [`CredentialStore`] is the trait: `get`, `set`, `delete`, `is_available`,
//!   and `accounts` (the names kept, where the platform can list them).
//! - [`KeyringStore`] is the real OS keyring. The native store for the
//!   platform is compiled in explicitly (`keyring-core` plus one store crate
//!   per OS); there is no mock fallback, and an unsupported platform is
//!   `Unavailable`. [`KeyringStore::new`] takes the service, so every home
//!   can use its own.
//! - [`BoundKey`] is what a provider's entry holds: the key with the address it
//!   was entered for, in one small versioned text (`encode`, `decode`), so a key
//!   is used only where it was entered. The store itself keeps plain strings.
//! - [`MemoryStore`] is an in-process store for tests and for a host that
//!   embeds the SDK; [`MemoryStore::unavailable`] is one that has no keyring,
//!   for the callers' no-keyring paths.
//!
//! # Blocking
//!
//! The trait is synchronous: Keychain and Secret Service calls block, and may
//! wait for the user (a Keychain prompt, an unlock dialog). Every call of
//! [`KeyringStore`] can block, `is_available` and `backend_name` included
//! (the first call opens the store: on Linux a D-Bus connection that may start
//! the Secret Service and wait up to the bus timeout). Call them from a thread
//! meant to wait (`spawn_blocking`, boot, a settings save), never from a render
//! path or while holding an async executor thread. Build one [`KeyringStore`]
//! per service and share it: each one opens its own connection.
//!
//! A failed open is not final: it is remembered for [`RETRY_AFTER`] so
//! `is_available` stays cheap, then tried again, so a Secret Service started
//! later is found. An operation that fails for any reason but the user's refusal
//! drops the open store, so one whose daemon restarted is reopened by the next
//! call.
//!
//! # Limits
//!
//! A secret must fit the platform: a Windows credential blob holds 2560 bytes
//! (about 1280 UTF-16 units); an API key is far shorter.
//!
//! # Tests
//!
//! The suite runs against [`MemoryStore`] and a scripted fake backend; on
//! macOS and Windows one test also builds the native store, which does no
//! I/O. The tests against the real keyring need a logged-in desktop session
//! and are `#[ignore]`d:
//!
//! ```text
//! cargo test -p credential-store -- --ignored
//! ```

mod account;
mod bound;
mod error;
mod memory_store;
mod store;

use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use keyring_core::api::CredentialStore as PlatformStore;
use poisoned_lock::RecoverPoisonedLock;
use secrecy::{ExposeSecret, SecretString};
use zeroize::Zeroize;

pub use account::{
    mcp_server_account, parse_mcp_server_account, provider_account, service_for_home,
    DEFAULT_SERVICE, MCP_ACCOUNT_PREFIX,
};
pub use bound::{BindError, BoundKey, KeyAddress};
pub use error::CredentialError;
pub use memory_store::MemoryStore;
pub use store::CredentialStore;

/// How long a failed open is remembered before the store is tried again.
pub const RETRY_AFTER: Duration = Duration::from_secs(10);

/// Opens the platform's store.
type Opener = Box<dyn Fn() -> Result<Arc<PlatformStore>, CredentialError> + Send + Sync>;

/// The open store, or when and why opening last failed.
#[derive(Default)]
struct OpenedStore {
    store: Option<Arc<PlatformStore>>,
    failure: Option<(Instant, CredentialError)>,
}

/// The OS keyring under one service.
///
/// The platform's store is opened on first use (see the crate docs on retrying
/// and blocking).
pub struct KeyringStore {
    service: String,
    opener: Opener,
    backend: Mutex<OpenedStore>,
}

impl KeyringStore {
    /// The keyring under `service`: sandboxed homes use their own, so they
    /// neither share nor read each other's entries.
    #[must_use]
    pub fn new(service: impl Into<String>) -> Self {
        Self::with_opener(service, Box::new(platform::open))
    }

    fn with_opener(service: impl Into<String>, opener: Opener) -> Self {
        Self {
            service: service.into(),
            opener,
            backend: Mutex::new(OpenedStore::default()),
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

    /// The open store, opening it if it is not, unless opening failed within
    /// [`RETRY_AFTER`].
    fn backend(&self) -> Result<Arc<PlatformStore>, CredentialError> {
        let mut backend = self.backend.lock().recover_poisoned();
        if let Some(store) = &backend.store {
            return Ok(Arc::clone(store));
        }
        if let Some((at, error)) = &backend.failure {
            if at.elapsed() < RETRY_AFTER {
                return Err(error.clone());
            }
        }
        match (self.opener)() {
            Ok(store) => {
                backend.store = Some(Arc::clone(&store));
                backend.failure = None;
                Ok(store)
            }
            Err(error) => {
                backend.failure = Some((Instant::now(), error.clone()));
                Err(error)
            }
        }
    }

    /// Drop the open store: its connection may be stale (a daemon that
    /// restarted), so the next call opens it again.
    fn reset(&self) {
        self.backend.lock().recover_poisoned().store = None;
    }

    /// `result`, with the open store dropped when it failed in a way that may
    /// mean the connection is gone (`Unavailable`, `Backend`); a refusal by the
    /// user (`Denied`) says the connection is fine.
    fn settle<T>(&self, result: Result<T, CredentialError>) -> Result<T, CredentialError> {
        if matches!(
            result,
            Err(CredentialError::Unavailable(_) | CredentialError::Backend(_))
        ) {
            self.reset();
        }
        result
    }

    fn entry(&self, account: &str) -> Result<keyring_core::Entry, CredentialError> {
        let modifiers = platform::modifiers();
        self.backend()?
            .build(&self.service, account, modifiers.as_ref())
            .map_err(classify)
    }
}

impl fmt::Debug for KeyringStore {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("KeyringStore")
            .field("service", &self.service)
            .finish_non_exhaustive()
    }
}

impl CredentialStore for KeyringStore {
    /// With duplicate items answering to the account (the Secret Service) this
    /// fails as `Backend`; `set` and `delete` clear them.
    fn get(&self, account: &str) -> Result<Option<SecretString>, CredentialError> {
        let result = self
            .entry(account)
            .and_then(|entry| match entry.get_password() {
                Ok(secret) => Ok(Some(into_secret(secret))),
                Err(keyring_core::Error::NoEntry) => Ok(None),
                Err(error) => Err(classify(error)),
            });
        self.settle(result)
    }

    fn set(&self, account: &str, secret: &SecretString) -> Result<(), CredentialError> {
        let result = self.entry(account).and_then(|entry| {
            match entry.set_password(secret.expose_secret()) {
                Ok(()) => Ok(()),
                // More than one item answers to the account: forget them all
                // and write once, so `set` keeps its "replacing what was
                // there" contract.
                Err(keyring_core::Error::Ambiguous(entries)) => {
                    delete_all(&entries)?;
                    self.entry(account).and_then(|entry| {
                        entry.set_password(secret.expose_secret()).map_err(classify)
                    })
                }
                Err(error) => Err(classify(error)),
            }
        });
        self.settle(result)
    }

    fn delete(&self, account: &str) -> Result<(), CredentialError> {
        let result = self
            .entry(account)
            .and_then(|entry| match entry.delete_credential() {
                Ok(()) | Err(keyring_core::Error::NoEntry) => Ok(()),
                // More than one item answers to the account (the Secret
                // Service may hold a second one from another collection or
                // tool): forget every one of them, or the account could never
                // be cleared.
                Err(keyring_core::Error::Ambiguous(entries)) => delete_all(&entries),
                Err(error) => Err(classify(error)),
            });
        self.settle(result)
    }

    fn is_available(&self) -> bool {
        self.backend().is_ok()
    }

    fn keyring_service(&self) -> Option<&str> {
        Some(&self.service)
    }

    /// Searches the platform store for the service's items: the macOS Keychain
    /// and the Linux Secret Service can; a store that rejects the search (the
    /// Windows Credential Manager's takes a pattern, not a service) answers
    /// `Ok(None)`. Only the entries' names are read, never a secret.
    fn accounts(&self) -> Result<Option<Vec<String>>, CredentialError> {
        let result = self.backend().and_then(|store| {
            let spec = HashMap::from([("service", self.service.as_str())]);
            match store.search(&spec) {
                Ok(entries) => {
                    let mut accounts: Vec<String> = entries
                        .iter()
                        .filter_map(keyring_core::Entry::get_specifiers)
                        .filter(|(service, _)| *service == self.service)
                        .map(|(_, account)| account)
                        .collect();
                    accounts.sort();
                    accounts.dedup();
                    Ok(Some(accounts))
                }
                Err(
                    keyring_core::Error::NotSupportedByStore(_) | keyring_core::Error::Invalid(..),
                ) => Ok(None),
                Err(error) => Err(classify(error)),
            }
        });
        self.settle(result)
    }
}

/// Move a password the backend returned into a [`SecretString`] without
/// leaving a copy behind: `SecretString::from(String)` reallocates when the
/// string has spare capacity and frees the old buffer unwiped.
fn into_secret(mut password: String) -> SecretString {
    let exact: Box<str> = password.as_str().into();
    password.zeroize();
    SecretString::new(exact)
}

/// Forget every one of `entries`; one a store reports as gone is fine.
fn delete_all(entries: &[keyring_core::Entry]) -> Result<(), CredentialError> {
    entries
        .iter()
        .try_for_each(|entry| match entry.delete_credential() {
            Ok(()) | Err(keyring_core::Error::NoEntry) => Ok(()),
            Err(error) => Err(classify(error)),
        })
}

/// Map the backend's error: nothing to ask or locked without a prompt is
/// `Unavailable`, a refusal is `Denied`, the rest `Backend`.
///
/// The stores say which it is by TYPE where they can (an `OSStatus`, a Secret
/// Service error), which a locale cannot change; an error the platform module
/// does not recognise by type (an untyped one, or a status it has no rule for)
/// falls back to its words, in English. The text of a platform error never
/// holds the secret, and the bytes a store hands back with `BadEncoding` or
/// `BadDataFormat` are wiped.
fn classify(error: keyring_core::Error) -> CredentialError {
    use keyring_core::Error as KeyringError;
    match error {
        KeyringError::BadEncoding(mut bytes) => {
            bytes.zeroize();
            return CredentialError::Backend("the stored secret is not valid UTF-8".to_string());
        }
        KeyringError::BadDataFormat(mut bytes, _) => {
            bytes.zeroize();
            return CredentialError::Backend(
                "the stored secret is not in the format the store expects".to_string(),
            );
        }
        _ => {}
    }
    let text = error.to_string();
    match &error {
        KeyringError::NoDefaultStore => return CredentialError::Unavailable(text),
        KeyringError::NoStorageAccess(inner) | KeyringError::PlatformFailure(inner) => {
            if let Some(typed) = platform::refine(inner.as_ref(), &text) {
                return typed;
            }
        }
        _ => {}
    }
    match error {
        KeyringError::NoStorageAccess(_) if says_denied(&text) => CredentialError::Denied(text),
        KeyringError::NoStorageAccess(_) => CredentialError::Unavailable(text),
        KeyringError::PlatformFailure(_) if says_denied(&text) => CredentialError::Denied(text),
        KeyringError::PlatformFailure(_) if says_no_service(&text) => {
            CredentialError::Unavailable(text)
        }
        _ => CredentialError::Backend(text),
    }
}

/// The words of an error nobody typed: a refusal, in English.
fn says_denied(text: &str) -> bool {
    let text = text.to_ascii_lowercase();
    [
        "denied",
        "cancel",
        "dismissed",
        "not authorized",
        "authorization failed",
    ]
    .iter()
    .any(|word| text.contains(word))
}

/// The words of an error nobody typed: no service to ask, in English.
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
        "interaction is not allowed",
    ]
    .iter()
    .any(|word| text.contains(word))
}

/// The native store this platform has, opened explicitly: never a mock.
#[cfg(target_os = "macos")]
mod platform {
    use super::{classify, Arc, CredentialError, HashMap, PlatformStore};

    pub(super) const NAME: Option<&str> = Some("apple-native-keyring-store");

    /// Opening is free of I/O here; any failure is "no keyring".
    pub(super) fn open() -> Result<Arc<PlatformStore>, CredentialError> {
        let store: Arc<PlatformStore> = apple_native_keyring_store::keychain::Store::new()
            .map_err(|error| CredentialError::Unavailable(classify(error).reason().to_string()))?;
        Ok(store)
    }

    pub(super) fn modifiers() -> Option<HashMap<&'static str, &'static str>> {
        None
    }

    /// `OSStatus` codes (`SecBase.h`): `-128` the user cancelled, `-25293` the
    /// authorization failed, `-25299` the item exists (what `set` meets when
    /// the user refused the read that would have updated it, or when another
    /// writer added it first), `-25308` no user interaction is allowed (a
    /// locked keychain in an SSH or launchd session).
    pub(super) fn refine(
        inner: &(dyn std::error::Error + Send + Sync + 'static),
        text: &str,
    ) -> Option<CredentialError> {
        let code = inner
            .downcast_ref::<security_framework::base::Error>()?
            .code();
        match code {
            -128 | -25293 => Some(CredentialError::Denied(text.to_string())),
            // Also what two writers racing to add the same item meet; the words
            // cover both rather than saying only "the item exists".
            -25299 => Some(CredentialError::Denied(
                "an entry already exists that the Keychain would not let lulu read, or another \
                 program added it at the same moment; it was not replaced"
                    .to_string(),
            )),
            -25308 => Some(CredentialError::Unavailable(text.to_string())),
            _ => None,
        }
    }
}

#[cfg(target_os = "windows")]
mod platform {
    use super::{classify, Arc, CredentialError, HashMap, PlatformStore};

    pub(super) const NAME: Option<&str> = Some("windows-native-keyring-store");

    /// Opening is free of I/O here; any failure is "no keyring".
    pub(super) fn open() -> Result<Arc<PlatformStore>, CredentialError> {
        let store: Arc<PlatformStore> = windows_native_keyring_store::Store::new()
            .map_err(|error| CredentialError::Unavailable(classify(error).reason().to_string()))?;
        Ok(store)
    }

    /// Local persistence: the store's default (`Enterprise`) copies the entry
    /// to the user's roaming profile on other domain machines.
    #[expect(
        clippy::allow_attributes,
        reason = "not linted on the Mac that runs clippy"
    )]
    #[allow(
        clippy::unnecessary_wraps,
        reason = "the signature every platform module shares"
    )]
    pub(super) fn modifiers() -> Option<HashMap<&'static str, &'static str>> {
        Some(HashMap::from([("persistence", "Local")]))
    }

    /// The store keeps only the Win32 code, as "Windows error code N":
    /// `5` access denied, `1223` the user cancelled.
    pub(super) fn refine(
        _inner: &(dyn std::error::Error + Send + Sync + 'static),
        text: &str,
    ) -> Option<CredentialError> {
        let code: u32 = text
            .rsplit("Windows error code ")
            .next()
            .filter(|rest| *rest != text)?
            .trim()
            .parse()
            .ok()?;
        matches!(code, 5 | 1223).then(|| CredentialError::Denied(text.to_string()))
    }
}

#[cfg(any(
    target_os = "linux",
    target_os = "freebsd",
    target_os = "openbsd",
    target_os = "netbsd",
    target_os = "dragonfly"
))]
mod platform {
    use super::{classify, Arc, CredentialError, HashMap, PlatformStore};

    pub(super) const NAME: Option<&str> = Some("zbus-secret-service-keyring-store");

    /// Opening connects to the session bus and opens a Secret Service session:
    /// every failure there is "no keyring to ask".
    pub(super) fn open() -> Result<Arc<PlatformStore>, CredentialError> {
        let store: Arc<PlatformStore> = zbus_secret_service_keyring_store::Store::new()
            .map_err(|error| CredentialError::Unavailable(classify(error).reason().to_string()))?;
        Ok(store)
    }

    pub(super) fn modifiers() -> Option<HashMap<&'static str, &'static str>> {
        None
    }

    /// The Secret Service's own errors: a dismissed prompt is the user's "no";
    /// a locked collection, no result or a session that is gone mean there is
    /// nothing to ask right now.
    pub(super) fn refine(
        inner: &(dyn std::error::Error + Send + Sync + 'static),
        text: &str,
    ) -> Option<CredentialError> {
        use secret_service::Error as SecretServiceError;
        match inner.downcast_ref::<SecretServiceError>()? {
            SecretServiceError::Prompt => Some(CredentialError::Denied(text.to_string())),
            SecretServiceError::Locked
            | SecretServiceError::NoResult
            | SecretServiceError::Unavailable
            | SecretServiceError::PromptDisconnected => {
                Some(CredentialError::Unavailable(text.to_string()))
            }
            _ => None,
        }
    }
}

#[cfg(not(any(
    target_os = "macos",
    target_os = "windows",
    target_os = "linux",
    target_os = "freebsd",
    target_os = "openbsd",
    target_os = "netbsd",
    target_os = "dragonfly"
)))]
mod platform {
    use super::{Arc, CredentialError, HashMap, PlatformStore};

    pub(super) const NAME: Option<&str> = None;

    pub(super) fn open() -> Result<Arc<PlatformStore>, CredentialError> {
        Err(CredentialError::Unavailable(
            "this platform has no supported OS keyring".to_string(),
        ))
    }

    pub(super) fn modifiers() -> Option<HashMap<&'static str, &'static str>> {
        None
    }

    pub(super) fn refine(
        _inner: &(dyn std::error::Error + Send + Sync + 'static),
        _text: &str,
    ) -> Option<CredentialError> {
        None
    }
}

#[cfg(test)]
mod tests;
