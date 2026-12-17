//! The trait every store of secrets implements.

use secrecy::SecretString;

use crate::CredentialError;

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

    /// Why this store leaves the OS keyring alone by the person's choice
    /// (`key_store: env`), the words `The OS keyring is off (<why>)` reads
    /// with; `None` for a store that is a keyring, or stands in for a machine
    /// with none. What a frontend says of a server's key, which only a keyring
    /// can keep.
    fn off_because(&self) -> Option<&str> {
        None
    }

    /// The OS keyring service the entries are kept under, for a store that has
    /// one (shown in `/status`, so an orphaned sandbox's entries can be found).
    fn keyring_service(&self) -> Option<&str> {
        None
    }

    /// Every account kept in this store, or `Ok(None)` when the store cannot
    /// list its entries (the Windows Credential Manager through this crate,
    /// a store whose backend has no search): the caller then works from the
    /// names it already knows. Never reads a secret. An account is any entry
    /// under the store's service, not only a [`provider_account`].
    fn accounts(&self) -> Result<Option<Vec<String>>, CredentialError> {
        Ok(None)
    }
}
