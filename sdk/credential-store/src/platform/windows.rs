//! The Windows Credential Manager.

use std::collections::HashMap;
use std::sync::Arc;

use keyring_core::api::CredentialStore as PlatformStore;

use crate::keyring_store::classify;
use crate::CredentialError;

pub(crate) const NAME: Option<&str> = Some("windows-native-keyring-store");

/// Opening is free of I/O here; any failure is "no keyring".
pub(crate) fn open() -> Result<Arc<PlatformStore>, CredentialError> {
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
pub(crate) fn modifiers() -> Option<HashMap<&'static str, &'static str>> {
    Some(HashMap::from([("persistence", "Local")]))
}

/// The store keeps only the Win32 code, as "Windows error code N":
/// `5` access denied, `1223` the user cancelled.
pub(crate) fn refine(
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
