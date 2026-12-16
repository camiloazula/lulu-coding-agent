//! Why mcp could not connect to a server or finish a request. One enum, and
//! `Clone`: a failure is kept and handed to every waiter, so a cause that is
//! not `Clone` sits in an `Arc`.

use std::path::PathBuf;
use std::sync::Arc;

use capabilities_core::{CanonicalTool, SpawnError};
use config::schema::is_variable_name;
use model::ToolFault;
use serde_json::Value;

use crate::names::ServerNames;
use crate::secrets::SecretRefusal;
use crate::server_config::NameRefusal;
use crate::tools::{reserved_tool, unknown_server};

/// Why mcp could not do what it was asked: connect to a server, run a
/// request on it, reload its config or close its connections. What a person
/// or the model reads is its `Display`.
#[derive(Debug, Clone, thiserror::Error)]
#[non_exhaustive]
pub enum McpError {
    /// The folder of the workspace, where a stdio server was to start, is gone.
    #[error(
        "the folder of this project is gone ({}); MCP stdio server `{command}` was not started",
        .folder.display()
    )]
    WorkspaceFolderGone { command: String, folder: PathBuf },
    /// The working folder a stdio server's config names is gone.
    #[error(
        "the working folder of MCP stdio server `{command}` is gone ({}); it was not started",
        .folder.display()
    )]
    ServerFolderGone { command: String, folder: PathBuf },
    #[error("MCP stdio server `{command}` was not started: the egress proxy cannot run: {why}")]
    Egress {
        command: String,
        why: Arc<SpawnError>,
    },
    #[error(
        "MCP stdio server `{command}` was not started: the sandbox could not be applied ({why})"
    )]
    Sandbox {
        command: String,
        why: Arc<SpawnError>,
    },
    #[error("failed to start MCP stdio server `{command}`: {error}")]
    Spawn {
        command: String,
        error: Arc<std::io::Error>,
    },
    /// The sandbox's launcher refused the plan: `why` is the line it wrote.
    #[error(
        "MCP stdio server `{command}` did not start: the sandbox could not be applied ({why})"
    )]
    LauncherRefused { command: String, why: String },
    /// The handshake with the server failed, in rmcp's words.
    #[error(transparent)]
    Initialize(Arc<rmcp::service::ClientInitializeError>),
    /// A request to the server failed, in rmcp's words (the server's own
    /// message inside them).
    #[error(transparent)]
    Service(Arc<rmcp::ServiceError>),
    /// The server is configured under a name lulu does not use.
    #[error(transparent)]
    Refused(NameRefusal),
    /// `error` is the `http` crate's words for the header's name.
    #[error("invalid MCP HTTP header name `{key}`: {error}")]
    HeaderName { key: String, error: String },
    /// `error` is the `http` crate's words for the header's value.
    #[error("invalid MCP HTTP header value for `{key}`: {error}")]
    HeaderValue { key: String, error: String },
    /// A header's value read from `variable`, which `http` refused.
    #[error(
        "invalid MCP HTTP header value for `{key}`, read from {}: {error}",
        read_from(.variable)
    )]
    HeaderValueFrom {
        key: String,
        variable: String,
        error: String,
    },
    /// The variable `name` a value is read from is not set (`what` says
    /// which value); `hint` follows a name that is not a variable's.
    #[error("{}", unset(.what, .name, .hint))]
    Unset {
        what: String,
        name: String,
        hint: &'static str,
    },
    #[error("MCP request timed out after {seconds}s")]
    TimedOut { seconds: u64 },
    #[error("the plugin's trust check failed: {error}")]
    TrustCheck { error: Arc<tokio::task::JoinError> },
    /// The plugin's folder is not what it was when the plugin was trusted.
    #[error(transparent)]
    Distrusted(Arc<SpawnError>),
    #[error(
        "{what} of MCP stdio server `{command}` cannot be found ({}): {error}; it was not started",
        .path.display()
    )]
    NotFound {
        what: &'static str,
        command: String,
        path: PathBuf,
        error: Arc<std::io::Error>,
    },
    #[error(
        "the plugin folder of MCP stdio server `{command}` is no longer the folder that was loaded; it was not started"
    )]
    PluginFolderChanged { command: String },
    #[error(
        "the program of MCP stdio server `{command}` resolves outside its plugin; it was not started"
    )]
    ProgramOutside { command: String },
    #[error(
        "the working folder of MCP stdio server `{command}` resolves outside its plugin; it was not started"
    )]
    FolderOutside { command: String },
    /// The runtime mcp's work runs on could not be built.
    #[error("failed to initialize MCP runtime: {error}")]
    Runtime { error: Arc<std::io::Error> },
    /// The capability shut down: it takes no more work.
    #[error("MCP capability is shut down")]
    ShutDown,
    /// A shutdown or a new configuration ended the generation the request
    /// was made in.
    #[error("MCP operation superseded by lifecycle change")]
    Superseded,
    /// A required secret the connection's spawn did not find: the request
    /// never reached the server.
    #[error(transparent)]
    SecretMissing(Box<SecretRefusal>),
    /// The operation was cancelled before it started.
    #[error("MCP operation cancelled before start")]
    CancelledBeforeStart,
    /// A shutdown or a new configuration cancelled the running operation.
    #[error("MCP operation cancelled by lifecycle change")]
    Cancelled,
    /// The task that ran the operation failed (it panicked).
    #[error("MCP worker failed: {error}")]
    Worker { error: Arc<tokio::task::JoinError> },
    /// The task that read the config files for a reload failed.
    #[error("MCP config reload worker failed: {error}")]
    ReloadWorker { error: Arc<tokio::task::JoinError> },
    /// The task that closed the connections failed.
    #[error("MCP disconnect worker failed: {error}")]
    DisconnectWorker { error: Arc<tokio::task::JoinError> },
    /// The global config could not be read, in the config's own words.
    #[error(transparent)]
    Config(Arc<config::ConfigError>),
    /// A server's answer did not encode as JSON.
    #[error(transparent)]
    Json(Arc<serde_json::Error>),
    /// The server to test is not one the config runs.
    #[error("MCP server `{id}` is not in the config, or MCP is turned off")]
    NotConfigured { id: String },
    /// No server is configured under the name the model gave.
    #[error(transparent)]
    UnknownServer(UnknownServer),
    /// The model called a server's tool with arguments that are not an
    /// object.
    #[error("MCP dynamic tool arguments must be a JSON object, got {got}")]
    ArgumentsNotObject { got: Value },
    /// The config switches off the canonical name the tool's alias names.
    #[error(
        "lulu did not call `{tool}` on the MCP server `{name}`: it serves a \
         tool the config switches off here"
    )]
    SwitchedOff { tool: String, name: String },
    /// Another plugin's server serves the canonical name the tool's alias
    /// names.
    #[error(
        "lulu did not call `{tool}` on the MCP server `{name}`: \
         {} is served by {plugin}. Next: call {}.",
        .canonical.as_str(),
        .canonical.as_str()
    )]
    ServedBy {
        tool: String,
        name: String,
        canonical: CanonicalTool,
        plugin: String,
    },
    /// The tool of `server` (by the name the model is shown) is reserved
    /// for `canonical`; `available` says whether that is published.
    #[error("{}", reserved_tool(.server, .tool, *.canonical, *.available))]
    Reserved {
        server: String,
        tool: String,
        canonical: CanonicalTool,
        available: bool,
    },
}

impl From<McpError> for ToolFault {
    fn from(error: McpError) -> Self {
        Self::failed(error)
    }
}

impl From<serde_json::Error> for McpError {
    fn from(error: serde_json::Error) -> Self {
        Self::Json(Arc::new(error))
    }
}

/// A server the model named that is not configured: the words say which
/// one it may have meant, or send it to the list.
#[derive(Debug, Clone, thiserror::Error)]
#[error("{}", unknown_server(.given, .names))]
pub struct UnknownServer {
    given: String,
    names: ServerNames,
}

impl UnknownServer {
    pub(crate) fn new(given: &str, names: ServerNames) -> Self {
        Self {
            given: given.to_owned(),
            names,
        }
    }
}

impl From<rmcp::ServiceError> for McpError {
    fn from(error: rmcp::ServiceError) -> Self {
        Self::Service(Arc::new(error))
    }
}

/// Where a header's value was read from: its variable, named when it is a
/// variable name. A config saved before the editor refused them can hold a
/// pasted token there.
fn read_from(variable: &str) -> String {
    if is_variable_name(variable) {
        format!("`{variable}`")
    } else {
        "its variable".to_string()
    }
}

/// What a variable that is not set is said to be: its name when it is a
/// variable name, nothing of it when it is not. A config saved before the
/// editor refused them can hold a pasted token there, and a status reaches
/// the screen, the log and the model.
fn unset(what: &str, name: &str, hint: &str) -> String {
    if is_variable_name(name) {
        format!("{what} `{name}` is not set")
    } else {
        format!("{what} is not an environment variable name{hint}")
    }
}
