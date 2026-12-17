//! A store that keeps its secrets in the process.

use std::collections::HashMap;
use std::fmt;
use std::sync::Mutex;

use poisoned_lock::RecoverPoisonedLock;
use secrecy::{ExposeSecret, SecretString};

use crate::{CredentialError, CredentialStore};

/// An in-process store: for tests, and for a host that embeds the SDK and has
/// no keyring. Nothing leaves the process, and nothing outlives it.
pub struct MemoryStore {
    pub(crate) entries: Mutex<HashMap<String, SecretString>>,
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
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let entries = self.entries.lock().recover_poisoned().len();
        formatter
            .debug_struct("MemoryStore")
            .field("entries", &entries)
            .field("unavailable", &self.unavailable)
            .finish()
    }
}

impl CredentialStore for MemoryStore {
    fn get(&self, account: &str) -> Result<Option<SecretString>, CredentialError> {
        self.guard()?;
        let entries = self.entries.lock().recover_poisoned();
        Ok(entries
            .get(account)
            .map(|secret| SecretString::from(secret.expose_secret().to_string())))
    }

    fn set(&self, account: &str, secret: &SecretString) -> Result<(), CredentialError> {
        self.guard()?;
        let copy = SecretString::from(secret.expose_secret().to_string());
        self.entries
            .lock()
            .recover_poisoned()
            .insert(account.to_string(), copy);
        Ok(())
    }

    fn delete(&self, account: &str) -> Result<(), CredentialError> {
        self.guard()?;
        self.entries.lock().recover_poisoned().remove(account);
        Ok(())
    }

    fn is_available(&self) -> bool {
        !self.unavailable
    }

    fn accounts(&self) -> Result<Option<Vec<String>>, CredentialError> {
        self.guard()?;
        let entries = self.entries.lock().recover_poisoned();
        let mut accounts: Vec<String> = entries.keys().cloned().collect();
        accounts.sort();
        Ok(Some(accounts))
    }
}
