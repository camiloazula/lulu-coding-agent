//! The Secret Service (Linux and the BSDs), over D-Bus.

use std::collections::HashMap;
use std::sync::Arc;

use keyring_core::api::CredentialStore as PlatformStore;

use crate::keyring_store::classify;
use crate::CredentialError;

pub(crate) const NAME: Option<&str> = Some("zbus-secret-service-keyring-store");

/// Opening connects to the session bus and opens a Secret Service session:
/// every failure there is "no keyring to ask".
pub(crate) fn open() -> Result<Arc<PlatformStore>, CredentialError> {
    let store: Arc<PlatformStore> = zbus_secret_service_keyring_store::Store::new()
        .map_err(|error| CredentialError::Unavailable(classify(error).reason().to_string()))?;
    Ok(store)
}

pub(crate) fn modifiers() -> Option<HashMap<&'static str, &'static str>> {
    None
}

/// The Secret Service's own errors: a dismissed prompt is the user's "no";
/// a locked collection, no result or a session that is gone mean there is
/// nothing to ask right now.
pub(crate) fn refine(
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
