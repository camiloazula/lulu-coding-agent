//! The macOS Keychain.

use std::collections::HashMap;
use std::sync::Arc;

use keyring_core::api::CredentialStore as PlatformStore;

use crate::keyring_store::classify;
use crate::CredentialError;

pub(crate) const NAME: Option<&str> = Some("apple-native-keyring-store");

/// Opening is free of I/O here; any failure is "no keyring".
pub(crate) fn open() -> Result<Arc<PlatformStore>, CredentialError> {
    let store: Arc<PlatformStore> = apple_native_keyring_store::keychain::Store::new()
        .map_err(|error| CredentialError::Unavailable(classify(error).reason().to_string()))?;
    Ok(store)
}

pub(crate) fn modifiers() -> Option<HashMap<&'static str, &'static str>> {
    None
}

/// `OSStatus` codes (`SecBase.h`): `-128` the user cancelled, `-25293` the
/// authorization failed, `-25299` the item exists (what `set` meets when
/// the user refused the read that would have updated it, or when another
/// writer added it first), `-25308` no user interaction is allowed (a
/// locked keychain in an SSH or launchd session).
pub(crate) fn refine(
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
