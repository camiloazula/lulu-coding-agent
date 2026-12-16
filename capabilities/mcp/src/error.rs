//! Why mcp could not connect to a server or finish a request. One enum, and
//! `Clone`: a failure is kept and handed to every waiter, so a cause that is
//! not `Clone` sits in an `Arc`.

use std::path::PathBuf;
use std::sync::Arc;

use capabilities_core::SpawnError;
use config::schema::is_variable_name;

use crate::secrets::SecretRefusal;
use crate::server_config::NameRefusal;

#[derive(Debug, Clone, thiserror::Error)]
pub(crate) enum McpError {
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
