//! A platform with no supported OS keyring: every call is `Unavailable`.

use std::collections::HashMap;
use std::sync::Arc;

use keyring_core::api::CredentialStore as PlatformStore;

use crate::CredentialError;

pub(crate) const NAME: Option<&str> = None;

pub(crate) fn open() -> Result<Arc<PlatformStore>, CredentialError> {
    Err(CredentialError::Unavailable(
        "this platform has no supported OS keyring".to_string(),
    ))
}

pub(crate) fn modifiers() -> Option<HashMap<&'static str, &'static str>> {
    None
}

pub(crate) fn refine(
    _inner: &(dyn std::error::Error + Send + Sync + 'static),
    _text: &str,
) -> Option<CredentialError> {
    None
}
