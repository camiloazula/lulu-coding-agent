//! How a canonical tool's call and a plugin's alias of it fail: each sentence
//! is the one the model or the plugin's row reads.

use thiserror::Error;

use crate::MAX_RESULTS_ARG;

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
