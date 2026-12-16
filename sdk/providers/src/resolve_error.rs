//! Why a provider cannot be resolved or asked as configured: each sentence
//! names what to do, and is the one the user or the model reads.

use std::path::PathBuf;

use model::ProviderName;
use thiserror::Error;

#[derive(Debug, Error)]
#[non_exhaustive]
pub enum ResolveError {
    #[error(
        "provider \"{provider}\" has no `protocol`; set `protocol: openai-compatible` \
         or `anthropic-compatible`"
    )]
    NoProtocol { provider: ProviderName },
    /// `configured` names the providers that are, joined with `, `.
    #[error("no provider named \"{provider}\" is configured (configured: {configured})")]
    UnknownProvider {
        provider: ProviderName,
        configured: String,
    },
    #[error("providers.{provider}.base_url `{base_url}` is invalid: {error}")]
    InvalidBaseUrl {
        provider: ProviderName,
        base_url: String,
        error: url::ParseError,
    },
    /// A plain-`http` `base_url` to a host outside loopback and private
    /// networks, with no opt-in. `config_file` is where the opt-in goes.
    #[error(
        "providers.{provider}.base_url `{base_url}` sends the API key over cleartext http to a \
         non-local host. Use an `https://` URL, or set `providers.{provider}.allow_insecure_http: \
         true` in {} to accept that.",
        .config_file.display()
    )]
    CleartextKey {
        provider: ProviderName,
        base_url: String,
        config_file: PathBuf,
    },
    /// The official cloud, with no API key.
    #[error("{}", crate::missing_key_message(.provider.as_str(), *.keyring_note))]
    MissingKey {
        provider: ProviderName,
        keyring_note: Option<&'static str>,
    },
}
