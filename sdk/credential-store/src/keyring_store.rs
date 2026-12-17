//! The OS keyring under one service: opened on first use, a failed open
//! remembered for a while, and the keyring's errors read as a `CredentialError`.

use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use keyring_core::api::CredentialStore as PlatformStore;
use poisoned_lock::RecoverPoisonedLock;
use secrecy::{ExposeSecret, SecretString};
use zeroize::Zeroize;

use crate::{platform, CredentialError, CredentialStore};

/// How long a failed open is remembered before the store is tried again.
pub const RETRY_AFTER: Duration = Duration::from_secs(10);

/// Opens the platform's store.
type Opener = Box<dyn Fn() -> Result<Arc<PlatformStore>, CredentialError> + Send + Sync>;

/// The open store, or when and why opening last failed.
#[derive(Default)]
pub(crate) struct OpenedStore {
    store: Option<Arc<PlatformStore>>,
    pub(crate) failure: Option<(Instant, CredentialError)>,
}

/// The OS keyring under one service.
///
/// The platform's store is opened on first use (see the crate docs on retrying
/// and blocking).
pub struct KeyringStore {
    service: String,
    opener: Opener,
    pub(crate) backend: Mutex<OpenedStore>,
}

impl KeyringStore {
    /// The keyring under `service`: sandboxed homes use their own, so they
    /// neither share nor read each other's entries.
    #[must_use]
    pub fn new(service: impl Into<String>) -> Self {
        Self::with_opener(service, Box::new(platform::open))
    }

    pub(crate) fn with_opener(service: impl Into<String>, opener: Opener) -> Self {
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
pub(crate) fn classify(error: keyring_core::Error) -> CredentialError {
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
