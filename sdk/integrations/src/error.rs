//! How a canonical tool's call and a plugin's alias of it fail: each sentence
//! is the one the model or the plugin's row reads.

use thiserror::Error;

use crate::{MAX_RESULTS_ARG, MAX_SECRET_LABEL};

/// A requested result count outside `1..=max`.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("{} must be between 1 and {max} (got {requested})", MAX_RESULTS_ARG)]
pub struct ResultsLimitError {
    pub requested: u64,
    pub max: u64,
}

/// What is wrong with a call of a canonical tool, in words for the model.
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum ReadCallError {
    /// The arguments do not decode into the contract's type. The words are
    /// `ToolFault::Arguments`' own: a call through an alias reads the same.
    #[error("tool argument decode failed: {error}")]
    Arguments { error: serde_json::Error },
    #[error("tool arguments must be a JSON object")]
    NotAnObject,
    #[error(transparent)]
    Results(ResultsLimitError),
}

/// Why an entry of a plugin's `tools` stanza cannot be used, in words for
/// the plugin's row.
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum ToolAliasError {
    /// `shown` is the name from the file, cut to a name's length.
    #[error("{shown:?} is not a canonical tool lulu knows (it knows {known})")]
    UnknownTool { shown: String, known: String },
    #[error(transparent)]
    Declaration(serde_json::Error),
    #[error("{what} {value:?} is not a plain name")]
    NotPlainName { what: &'static str, value: String },
    #[error("args maps {from:?}, which {tool} does not take")]
    UnknownArgument { from: String, tool: &'static str },
    #[error("args maps {from:?} to {to:?}, which is not a plain name")]
    ArgumentNotPlain { from: String, to: String },
    #[error("args maps two arguments to {to:?}; each needs its own")]
    SharedArgument { to: String },
    #[error("args does not map {missing:?}, which {tool} requires")]
    Unmapped { missing: String, tool: &'static str },
}

/// Why a secret's declaration cannot be used, in words for the row that
/// shows it.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[non_exhaustive]
pub enum SecretSpecError {
    #[error("env must be a variable name of capital letters, digits and _ (TAVILY_API_KEY)")]
    EnvShape,
    /// `why` is the reserved name's own reason (lulu sets it, or a process
    /// needs it).
    #[error("env names {env}: {why}")]
    EnvReserved { env: String, why: String },
    #[error("label is empty")]
    LabelEmpty,
    #[error("label is longer than {} characters", MAX_SECRET_LABEL)]
    LabelTooLong,
    #[error("label must be one line")]
    LabelLines,
    #[error("url is not an address: {error}")]
    UrlUnparsed { error: url::ParseError },
    #[error("url must be an https address")]
    UrlNotHttps,
    #[error("url holds a user name or password")]
    UrlCredentials,
    #[error("url has no host")]
    UrlNoHost,
}

/// Why the entry of a server the user configured cannot be used.
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum McpUserServerError {
    /// The entry has no readable `transport`, or a field is missing or of
    /// the wrong type.
    #[error(transparent)]
    Entry(serde_json::Error),
    #[error("secret {env}: {error}")]
    Secret { env: String, error: SecretSpecError },
    #[error("secret {env} is also set in env, so it cannot come from the credential store")]
    SetInEnv { env: String },
    #[error("secret {env} is declared twice")]
    DeclaredTwice { env: String },
}

/// Why a plugin's server may not start, or how it was to start failed: the
/// supplier's error (the plugins capability's trust check and egress proxy,
/// the io capability's sandbox), whole. This crate cannot name the
/// supplier's type, so it holds it in a box and prints it as it is.
#[derive(Debug, Error)]
#[error(transparent)]
pub struct SpawnError(Box<dyn std::error::Error + Send + Sync>);

impl SpawnError {
    /// The supplier's `error`, whole. Words box as an error that prints them.
    pub fn new(error: impl Into<Box<dyn std::error::Error + Send + Sync>>) -> Self {
        Self(error.into())
    }
}
