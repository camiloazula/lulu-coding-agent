//! A connection test: ask a server for its models with a key and an address
//! nothing has saved.
//!
//! The provider form's `Test connection` (design spec §9.12) uses it. It is the
//! request `/model` makes ([`crate::resolver::list_models`]), given the pieces
//! directly instead of a saved config, and it answers with words a person can
//! act on instead of a transport error.
//!
//! The key goes to the address it is given and nowhere else: that is the
//! caller's rule to keep (`config::Config::key_for_route` decides which key
//! belongs to an address), and the client never follows a redirect off the host
//! it asked (`crate::http`). A cleartext `http` address outside the local
//! network is refused as it is for a turn, before any request is made. Nothing
//! is written anywhere.

use std::fmt;
use std::time::Duration;

use model::{BackendProtocol, ModelError, ProviderName};
use secrecy::{ExposeSecret, SecretString};

use crate::resolver::{check_base_url_transport, endpoint_of, fetch_model_ids};

/// What to ask, and with what.
pub struct ProbeTarget<'a> {
    /// Names the provider in the transport check's words.
    pub provider: &'a ProviderName,
    pub protocol: BackendProtocol,
    /// The server's address; `None` is the protocol's own cloud.
    pub base_url: Option<&'a str>,
    /// The provider opted into a cleartext `http` address outside the local
    /// network.
    pub allow_insecure_http: bool,
    /// The key to send, if any. Never shown, in a message or in `Debug`.
    pub api_key: Option<SecretString>,
}

/// Why a probe did not list the server's models. `Display` is the words the
/// person reads; none of them holds the key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProbeError {
    /// Nothing was asked: the provider cannot be asked as configured (its
    /// protocol cannot be resolved, or its address is one lulu does not send a
    /// key to: cleartext `http` to a host outside the local network, or not an
    /// address at all). No request was made.
    NotSent(String),
    /// The protocol's own cloud needs a key and there is none. No request was
    /// made.
    NoKey,
    /// The server refused the credentials (HTTP 401 or 403), or wanted some
    /// and got none.
    AuthRefused { status: u16, key_sent: bool },
    /// The server could not be reached, or the connection broke.
    Unreachable(String),
    /// The server answered with something that is not a model list.
    NotAModelList,
    /// The server redirected the request off the host and port that were asked,
    /// down to `http`, or in a loop. It is not followed: the key must not go where the server says.
    Redirected,
    /// Any other answer, in the server's own words.
    Failed(String),
    /// No answer in time.
    TimedOut(Duration),
}

impl fmt::Display for ProbeError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotSent(words) | Self::Failed(words) => formatter.write_str(words),
            Self::NoKey => formatter.write_str("no API key: this address needs one"),
            Self::AuthRefused {
                status,
                key_sent: true,
            } => write!(formatter, "{status}: the key was refused"),
            Self::AuthRefused {
                status,
                key_sent: false,
            } => write!(
                formatter,
                "{status}: the server wants an API key, and none was sent"
            ),
            Self::Unreachable(cause) => write!(formatter, "could not connect: {cause}"),
            Self::NotAModelList => {
                formatter.write_str("the server answered, but not with a model list")
            }
            Self::Redirected => formatter.write_str(crate::http::REDIRECT_REFUSED),
            Self::TimedOut(after) if after.as_secs() >= 1 => {
                write!(formatter, "timed out after {} s", after.as_secs())
            }
            Self::TimedOut(after) => write!(formatter, "timed out after {} ms", after.as_millis()),
        }
    }
}

impl std::error::Error for ProbeError {}

/// The first sentence of `words` without its full stop, and whether more
/// follows it: a refusal's reason up front, and its fix behind it.
fn sentence(words: &str) -> (&str, bool) {
    match words.split_once(". ") {
        Some((first, _)) => (first, true),
        None => (words.trim_end_matches('.'), false),
    }
}

impl ProbeError {
    /// A short line of what is wrong, for a pill: it names the `host` (host and
    /// port, see [`crate::resolver::host_of`]) and never holds the key or the
    /// server's own words ([`Self::detail`] has those).
    #[must_use]
    pub fn summary(&self, host: &str) -> String {
        match self {
            Self::Unreachable(_) => format!("Not reachable at {host}"),
            Self::TimedOut(after) if after.as_secs() >= 1 => {
                format!("No answer from {host} after {} s", after.as_secs())
            }
            Self::TimedOut(after) => {
                format!("No answer from {host} after {} ms", after.as_millis())
            }
            Self::AuthRefused {
                status,
                key_sent: true,
            } => format!("The key was refused ({status})"),
            Self::AuthRefused {
                status,
                key_sent: false,
            } => format!("The server wants an API key ({status})"),
            Self::NoKey => "No API key".to_string(),
            Self::NotAModelList => format!("{host} answered, but not with a model list"),
            Self::Redirected => format!("{host} redirected the request"),
            Self::NotSent(words) => sentence(words).0.to_string(),
            Self::Failed(_) => format!("{host} answered with an error"),
        }
    }

    /// The raw words behind the [`summary`](Self::summary), when there are any
    /// (the transport's cause, the server's own words, the refusal's reason),
    /// for a person who asks. Scrubbed of the key like `Display`.
    #[must_use]
    pub fn detail(&self) -> Option<&str> {
        match self {
            Self::Unreachable(words) | Self::Failed(words) => Some(words),
            // The words are the summary; what follows its first sentence is
            // the rest of them.
            Self::NotSent(words) => sentence(words).1.then_some(words.as_str()),
            Self::Redirected => Some(crate::http::REDIRECT_REFUSED),
            Self::NoKey | Self::AuthRefused { .. } | Self::NotAModelList | Self::TimedOut(_) => {
                None
            }
        }
    }
}

/// List the models `target` offers, bare ids, within `timeout`.
///
/// # Errors
///
/// See [`ProbeError`].
pub async fn probe_models(
    target: ProbeTarget<'_>,
    timeout: Duration,
) -> Result<Vec<String>, ProbeError> {
    let secrets = secrets_in(&target);
    if let Some(base_url) = target.base_url {
        check_base_url_transport(target.provider, base_url, target.allow_insecure_http)
            .map_err(|error| ProbeError::NotSent(scrubbed(&error.to_string(), &secrets)))?;
    } else if target.api_key.is_none() {
        return Err(ProbeError::NoKey);
    }
    let key_sent = target
        .api_key
        .as_ref()
        .is_some_and(|key| !key.expose_secret().is_empty());
    let base_url = endpoint_of(target.protocol, target.base_url.map(str::to_string));
    let fetch = fetch_model_ids(
        target.protocol,
        &base_url,
        target.api_key,
        target.base_url.is_none(),
    );
    match tokio::time::timeout(timeout, fetch).await {
        Ok(Ok(ids)) => Ok(ids),
        Ok(Err(error)) => Err(classified(&error, key_sent, &secrets)),
        Err(_) => Err(ProbeError::TimedOut(timeout)),
    }
}

/// The answer's error as a [`ProbeError`], with every secret taken out of its
/// words (a server may echo what it was sent, and a transport error names the
/// address, userinfo included).
pub(crate) fn classified(error: &ModelError, key_sent: bool, secrets: &[String]) -> ProbeError {
    match error {
        ModelError::Auth { status, .. } => ProbeError::AuthRefused {
            status: *status,
            key_sent,
        },
        ModelError::Request { message } if message.contains("decoding response body") => {
            ProbeError::NotAModelList
        }
        ModelError::Request { message } if message == crate::http::REDIRECT_REFUSED => {
            ProbeError::Redirected
        }
        ModelError::Request { message } => ProbeError::Unreachable(scrubbed(message, secrets)),
        other => ProbeError::Failed(scrubbed(&other.to_string(), secrets)),
    }
}

/// Everything in `target` that must not show: the key, and the password of an
/// address that carries one.
fn secrets_in(target: &ProbeTarget<'_>) -> Vec<String> {
    secrets_of(target.api_key.as_ref(), target.base_url)
}

/// The key, and the password of the address when it carries one: what must not
/// show in words about a request to `base_url`.
pub fn secrets_of(key: Option<&SecretString>, base_url: Option<&str>) -> Vec<String> {
    let mut secrets = Vec::new();
    if let Some(key) = key {
        secrets.push(key.expose_secret().to_string());
    }
    if let Some(password) = base_url
        .and_then(|address| reqwest::Url::parse(address).ok())
        .and_then(|address| address.password().map(str::to_string))
    {
        secrets.push(password);
    }
    secrets.retain(|secret| !secret.is_empty());
    secrets
}

/// `words` with each secret replaced by `…`.
pub(crate) fn scrubbed(words: &str, secrets: &[String]) -> String {
    secrets.iter().fold(words.to_string(), |words, secret| {
        words.replace(secret, "…")
    })
}

#[cfg(test)]
mod tests;
