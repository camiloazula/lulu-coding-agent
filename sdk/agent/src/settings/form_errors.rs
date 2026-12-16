//! Why a settings form refuses what was typed: the provider form's checks,
//! and a field of an MCP server's form. Each sentence is what the form shows.

use config::ProviderName;
use providers::ResolveError;

use super::mcp_config::{NOT_A_TOKEN, NOT_A_VARIABLE};

/// Why the provider form refuses a value, or cannot create or test the
/// provider yet.
#[derive(Debug, thiserror::Error)]
pub enum ProviderFormError {
    /// The provider has no cloud of its own, and no address was typed or
    /// comes with its engine.
    #[error(
        "A base URL is needed: the server this provider talks to (or pick an \
         engine with a usual address)."
    )]
    NoBaseUrl,
    /// The base URL typed is one the resolver would refuse at the first
    /// request, in its words.
    #[error(transparent)]
    BaseUrl(ResolveError),
    /// The key's variable is not a name a key may be read from.
    #[error(
        "API key variable: use letters, digits and `_`, not starting with a digit, and not a \
         system variable such as PATH or HOME."
    )]
    KeyVariable,
    /// The draft has no name to test the connection under.
    #[error("Name the provider first.")]
    Unnamed,
    /// The draft has no address to test the connection against.
    #[error("Set a base URL first: there is no server to ask yet.")]
    NoServerToAsk,
    /// The configured provider has no protocol to test the connection with.
    #[error("{provider} has no protocol: choose one first.")]
    NoProtocol { provider: ProviderName },
}

/// Why a field of an MCP server's form is not saved.
#[derive(Debug, thiserror::Error)]
pub enum McpFieldError {
    /// A bearer token with a space in it.
    #[error("{}", NOT_A_TOKEN)]
    NotAToken,
    /// A bearer token's variable that is not a variable name.
    #[error("{}", NOT_A_VARIABLE)]
    NotAVariable,
    /// A server renamed to nothing.
    #[error("Server id cannot be empty.")]
    EmptyId,
    /// A server renamed to the name of another.
    #[error("Server `{id}` already exists.")]
    Taken { id: String },
}
