use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use capabilities_core::{
    McpUserServer, ServerNameProblem,
    DEFAULT_MCP_STARTUP_TIMEOUT_SECS as DEFAULT_STARTUP_TIMEOUT_SECS,
    DEFAULT_MCP_TOOL_TIMEOUT_SECS as DEFAULT_TOOL_TIMEOUT_SECS,
};
use serde_json::Value;

use crate::error::McpError;

pub(crate) const CONFIG_SERVERS: &str = "servers";

pub(super) fn file_uri(path: &Path) -> String {
    let mut out = String::from("file://");
    for byte in path.to_string_lossy().as_bytes() {
        match *byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'/' => {
                out.push(char::from(*byte));
            }
            other => {
                use std::fmt::Write as _;
                let _ = write!(out, "%{other:02X}");
            }
        }
    }
    out
}

pub(super) fn parse_server_configs(cfg: &config::Config) -> BTreeMap<String, ServerConfig> {
    if !cfg.capability_enabled(crate::ID) {
        return BTreeMap::new();
    }
    cfg.capabilities
        .get(crate::ID)
        .and_then(|entry| entry.configurations.get(CONFIG_SERVERS))
        .and_then(Value::as_object)
        .map(|servers| {
            servers
                .iter()
                .filter_map(|(id, value)| {
                    // A name that cannot be a part of a tool's name is kept as
                    // a server that is not used, so its row says why.
                    if let Some(problem) = capabilities_core::server_name_problem(id) {
                        let shown: String = id
                            .chars()
                            .take(capabilities_core::MAX_SERVER_NAME)
                            .collect();
                        tracing::warn!(
                            mcp.server = shown.as_str(),
                            why = %problem,
                            "refusing an MCP server name"
                        );
                        return Some((
                            id.clone(),
                            ServerConfig::refused(
                                NameRefusal {
                                    shown,
                                    why: problem,
                                    keeps: Vec::new(),
                                },
                                value,
                            ),
                        ));
                    }
                    // Whether the entry can be read is the one reader the agent
                    // shares, so a frontend names a plugin's server as the model
                    // does (`capabilities_core::read_mcp_user_server`).
                    capabilities_core::read_mcp_user_server(value)
                        .map(|server| {
                            // Mapped by nothing yet: the manager says what the
                            // user's `secret_env` adds.
                            let config = ServerConfig::from_user(server)
                                .with_secret_env(id, &capabilities_core::SecretEnv::default());
                            (id.clone(), config)
                        })
                        .map_err(|error| {
                            tracing::warn!(
                                mcp.server = id.as_str(),
                                error = %error,
                                "ignoring invalid MCP server config"
                            );
                        })
                        .ok()
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Why a server the user configured is not used: its name cannot be a part of
/// a tool's name. `keeps` are the plugin servers (name, plugin) with the same
/// key, which it keeps from starting too.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error(
    "MCP server {shown:?} is not used: {why}; rename it in Settings › MCP servers{}",
    kept_words(.keeps)
)]
pub struct NameRefusal {
    shown: String,
    why: ServerNameProblem,
    keeps: Vec<(String, String)>,
}

impl NameRefusal {
    /// It also keeps the server `name` of the plugin `plugin` from starting.
    pub(super) fn also_keeps(&mut self, name: String, plugin: String) {
        self.keeps.push((name, plugin));
    }
}

fn kept_words(keeps: &[(String, String)]) -> String {
    use std::fmt::Write as _;
    let mut words = String::new();
    for (name, plugin) in keeps {
        let _ = write!(
            words,
            "; it also keeps the server {name:?} of the plugin {plugin:?} from starting"
        );
    }
    words
}

/// `Debug` hides the values a person puts in an entry's own fields (a bearer
/// token, a header's value, an `env` value), as [`McpUserServer`] does; a
/// token placed in `args` or a URL's query is not hidden.
#[derive(Clone, PartialEq, Eq)]
#[expect(
    clippy::large_enum_variant,
    reason = "one per configured server, kept in a small map and cloned only into a connection"
)]
pub(super) enum ServerConfig {
    Stdio {
        command: String,
        args: Vec<String>,
        env: BTreeMap<String, String>,
        env_from: BTreeMap<String, String>,
        /// The variables the server wants a credential in, each read from the
        /// credential store (`mcp:<server>:<variable>`) as it spawns: the
        /// user's `secrets` list, or a plugin's `secrets` stanza for one of
        /// its servers. The value wins over an `env_from` of the same name.
        secrets: Vec<capabilities_core::SecretFromStore>,
        /// Where the OS keyring is off by choice (`key_store: env`), which
        /// variable of lulu's own environment each of `secrets` is read from:
        /// what the user's config maps (`secret_env`), else the variable of
        /// its own name for a server the user configured and none for a
        /// plugin's. Never read from a server's own entry; the manager fills
        /// it from the user's config as the servers are built
        /// ([`ServerConfig::with_secret_env`]).
        secret_env: capabilities_core::ServerEnv,
        /// The folder the server starts in; the workspace's first folder when
        /// none is given.
        cwd: Option<PathBuf>,
        trusted: bool,
        startup_timeout_secs: u64,
        tool_timeout_secs: u64,
        /// The plugin that declared the server, when one did. Never read from
        /// a config file.
        plugin: Option<String>,
        /// The folders a plugin's server must stay in, checked as it spawns.
        /// Never read from a config file.
        confine: Option<PluginFolders>,
        /// Lulu's egress proxy for this plugin server: its live address is
        /// added as the server spawns. Never read from a config file.
        egress: Option<capabilities_core::EgressProxy>,
        /// The canonical tools this plugin server serves (the plugin owns
        /// the names). Never read from a config file.
        aliases: Vec<capabilities_core::ToolAlias>,
        /// The server's tools lulu neither lists nor calls, each with why (an
        /// alias's tool whose canonical name the config switches off, or
        /// another plugin owns). Never read from a config file.
        withheld_tools: Vec<capabilities_core::WithheldTool>,
        /// How a plugin server starts in the OS sandbox; `None` starts it as
        /// it is (a server the user configured is the user's own command).
        /// Never read from a config file.
        sandbox: Option<capabilities_core::SpawnSandbox>,
    },
    Http {
        url: String,
        /// The bearer token itself; it wins over `bearer_token_env`.
        bearer_token: Option<String>,
        /// The name of the environment variable that holds the bearer token.
        bearer_token_env: Option<String>,
        headers: BTreeMap<String, String>,
        headers_from: BTreeMap<String, String>,
        trusted: bool,
        startup_timeout_secs: u64,
        tool_timeout_secs: u64,
        /// The plugin that declared the server, when one did. Never read from
        /// a config file.
        plugin: Option<String>,
        /// The canonical tools this plugin server serves (the plugin owns
        /// the names). Never read from a config file.
        aliases: Vec<capabilities_core::ToolAlias>,
        /// The server's tools lulu neither lists nor calls, each with why (an
        /// alias's tool whose canonical name the config switches off, or
        /// another plugin owns). Never read from a config file.
        withheld_tools: Vec<capabilities_core::WithheldTool>,
    },
    /// A server the user configured under a name that cannot be a part of a
    /// tool's name: never started, listed with its reason as its status. Never
    /// read from a config file.
    Refused {
        reason: NameRefusal,
        /// The transport (whether it was `http`) and trust the entry gave, for
        /// its row.
        http: bool,
        trusted: bool,
    },
}

impl std::fmt::Debug for ServerConfig {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        use capabilities_core::KeysOnly;
        match self {
            Self::Stdio {
                command,
                args,
                env,
                env_from,
                secrets,
                secret_env,
                cwd,
                trusted,
                startup_timeout_secs,
                tool_timeout_secs,
                plugin,
                confine,
                egress,
                aliases,
                withheld_tools,
                sandbox,
            } => formatter
                .debug_struct("Stdio")
                .field("command", command)
                .field("args", args)
                .field("env", &KeysOnly(env))
                .field("env_from", env_from)
                .field("secrets", secrets)
                .field("secret_env", secret_env)
                .field("cwd", cwd)
                .field("trusted", trusted)
                .field("startup_timeout_secs", startup_timeout_secs)
                .field("tool_timeout_secs", tool_timeout_secs)
                .field("plugin", plugin)
                .field("confine", confine)
                .field("egress", egress)
                .field("aliases", aliases)
                .field("withheld_tools", withheld_tools)
                .field("sandbox", sandbox)
                .finish(),
            Self::Http {
                url,
                bearer_token,
                bearer_token_env,
                headers,
                headers_from,
                trusted,
                startup_timeout_secs,
                tool_timeout_secs,
                plugin,
                aliases,
                withheld_tools,
            } => formatter
                .debug_struct("Http")
                .field("url", url)
                .field("bearer_token", &bearer_token.as_ref().map(|_| "[redacted]"))
                .field("bearer_token_env", bearer_token_env)
                .field("headers", &KeysOnly(headers))
                .field("headers_from", headers_from)
                .field("trusted", trusted)
                .field("startup_timeout_secs", startup_timeout_secs)
                .field("tool_timeout_secs", tool_timeout_secs)
                .field("plugin", plugin)
                .field("aliases", aliases)
                .field("withheld_tools", withheld_tools)
                .finish(),
            Self::Refused {
                reason,
                http,
                trusted,
            } => formatter
                .debug_struct("Refused")
                .field("reason", &reason.to_string())
                .field("http", http)
                .field("trusted", trusted)
                .finish(),
        }
    }
}

/// The key two spellings of a tool name share: its ASCII letters, ASCII
/// digits, `_`, `-`, `.` and `/`, lowercased. Every other character is dropped
/// (whitespace of any kind, control and format characters such as U+200B and
/// U+FEFF, anything non-ASCII). [`ServerConfig::withheld`] and [`ServerConfig::reserved`] compare keys.
pub(super) fn name_key(name: &str) -> String {
    name.chars()
        .filter(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | '.' | '/'))
        .map(|ch| ch.to_ascii_lowercase())
        .collect()
}

impl ServerConfig {
    pub(super) fn trusted(&self) -> bool {
        match self {
            Self::Stdio { trusted, .. }
            | Self::Http { trusted, .. }
            | Self::Refused { trusted, .. } => *trusted,
        }
    }

    pub(super) fn startup_timeout(&self) -> Duration {
        Duration::from_secs(match self {
            Self::Stdio {
                startup_timeout_secs,
                ..
            }
            | Self::Http {
                startup_timeout_secs,
                ..
            } => (*startup_timeout_secs).max(1),
            Self::Refused { .. } => DEFAULT_STARTUP_TIMEOUT_SECS,
        })
    }

    pub(super) fn tool_timeout(&self) -> Duration {
        Duration::from_secs(match self {
            Self::Stdio {
                tool_timeout_secs, ..
            }
            | Self::Http {
                tool_timeout_secs, ..
            } => (*tool_timeout_secs).max(1),
            Self::Refused { .. } => DEFAULT_TOOL_TIMEOUT_SECS,
        })
    }

    pub(super) fn transport_name(&self) -> &'static str {
        match self {
            Self::Stdio { .. } => "stdio",
            Self::Http { .. } => "http",
            Self::Refused { http: true, .. } => "http",
            Self::Refused { http: false, .. } => "stdio",
        }
    }
}

impl ServerConfig {
    /// A server that is not used, and why. `entry` is what the config gave:
    /// its transport and trust are kept for the row.
    pub(super) fn refused(reason: NameRefusal, entry: &Value) -> Self {
        Self::Refused {
            reason,
            http: entry.get("transport").and_then(Value::as_str) == Some("http"),
            trusted: entry.get("trusted").and_then(Value::as_bool) == Some(true),
        }
    }

    /// Why the server is not used; `None` for one that runs.
    pub(super) fn refusal(&self) -> Option<&NameRefusal> {
        match self {
            Self::Refused { reason, .. } => Some(reason),
            Self::Stdio { .. } | Self::Http { .. } => None,
        }
    }

    /// Where the server is reached, as a log line may show it: an HTTP
    /// server's `scheme://host:port/path` (never its user info or query,
    /// where a token lives), a stdio server's command. Empty for one that is
    /// not used.
    pub(super) fn address(&self) -> String {
        match self {
            Self::Http { url, .. } => config::plain_address(url),
            Self::Stdio { command, .. } => command.clone(),
            Self::Refused { .. } => String::new(),
        }
    }

    /// `text` with the server's URL, where it quotes it whole (a connect
    /// error does), shown as [`Self::address`] shows it.
    pub(super) fn with_address_shown(&self, text: &str) -> String {
        match self {
            Self::Http { url, .. } if !url.is_empty() => {
                text.replace(url.as_str(), &self.address())
            }
            _ => text.to_owned(),
        }
    }

    /// The plugin that declared the server; `None` for one the user
    /// configured.
    pub(super) fn plugin(&self) -> Option<&str> {
        match self {
            Self::Stdio { plugin, .. } | Self::Http { plugin, .. } => plugin.as_deref(),
            Self::Refused { .. } => None,
        }
    }

    /// Where the OS keyring is off, which variable of lulu's environment each
    /// of the server's secrets is read from; a server that has none maps none.
    pub(super) fn secret_env(&self, id: &str) -> capabilities_core::ServerEnv {
        match self {
            Self::Stdio { secret_env, .. } => secret_env.clone(),
            Self::Http { .. } | Self::Refused { .. } => capabilities_core::ServerEnv::unmapped(id),
        }
    }

    /// The canonical tools the server serves for its plugin; none for a
    /// server the user configured.
    pub(super) fn aliases(&self) -> &[capabilities_core::ToolAlias] {
        match self {
            Self::Stdio { aliases, .. } | Self::Http { aliases, .. } => aliases,
            Self::Refused { .. } => &[],
        }
    }

    /// Why lulu withholds the server's tool `tool`, when it does: it is
    /// neither listed to the model nor called, whoever asks (`mcp__…`,
    /// `mcp_call_tool`). Every place that compares a name with the withheld
    /// set asks here.
    ///
    /// Names are compared by their [`name_key`], not as written: this can only
    /// refuse more calls, never fewer. `mcp_call_tool` sends its `tool` as
    /// written, and a server may normalise a name (trim it, fold its case,
    /// drop invisible characters) before it looks the tool up; lulu cannot
    /// know how, so every spelling that could reach a withheld tool is refused.
    pub(super) fn withheld(&self, tool: &str) -> Option<&capabilities_core::WithheldReason> {
        let key = name_key(tool);
        if key.is_empty() {
            return None;
        }
        match self {
            Self::Stdio { withheld_tools, .. } | Self::Http { withheld_tools, .. } => {
                withheld_tools
                    .iter()
                    .find(|withheld| name_key(&withheld.tool) == key)
                    .map(|withheld| &withheld.reason)
            }
            Self::Refused { .. } => None,
        }
    }

    /// The alias whose server tool is `tool`: the tool a canonical name is
    /// served by, which lulu reserves for that name. It has no `mcp__`
    /// wrapper, is not in a server's tool names, and `mcp_call_tool` refuses
    /// it with the name to call instead. Compared by [`name_key`], as
    /// [`Self::withheld`] is, and for the same reason.
    pub(super) fn reserved(&self, tool: &str) -> Option<&capabilities_core::ToolAlias> {
        let key = name_key(tool);
        if key.is_empty() {
            return None;
        }
        self.aliases()
            .iter()
            .find(|alias| name_key(&alias.tool) == key)
    }

    /// A server the user configured: what the config gave, and none of what
    /// only a plugin's server has.
    pub(super) fn from_user(server: McpUserServer) -> Self {
        match server {
            McpUserServer::Stdio {
                command,
                args,
                env,
                env_from,
                secrets,
                cwd,
                trusted,
                startup_timeout_secs,
                tool_timeout_secs,
            } => Self::Stdio {
                command,
                args,
                env,
                env_from,
                secrets,
                secret_env: capabilities_core::ServerEnv::unmapped(""),
                cwd,
                trusted,
                startup_timeout_secs,
                tool_timeout_secs,
                plugin: None,
                confine: None,
                egress: None,
                aliases: Vec::new(),
                withheld_tools: Vec::new(),
                sandbox: None,
            },
            McpUserServer::Http {
                url,
                bearer_token,
                bearer_token_env,
                headers,
                headers_from,
                trusted,
                startup_timeout_secs,
                tool_timeout_secs,
            } => Self::Http {
                url,
                bearer_token,
                bearer_token_env,
                headers,
                headers_from,
                trusted,
                startup_timeout_secs,
                tool_timeout_secs,
                plugin: None,
                aliases: Vec::new(),
                withheld_tools: Vec::new(),
            },
        }
    }

    /// Whether this is a plugin's server whose program runs out of `folder`, a
    /// canonical path.
    pub(super) fn runs_from(&self, folder: &Path) -> bool {
        matches!(
            self,
            Self::Stdio { confine: Some(folders), .. } if folders.loaded_root.starts_with(folder)
        )
    }

    /// This server with the part of the user's `secret_env` that is its own
    /// (`id` is the server's id, which says whose it is): which variable of
    /// lulu's environment each secret is read from where the OS keyring is off.
    /// A server with no secrets has none to map.
    pub(super) fn with_secret_env(
        mut self,
        id: &str,
        mapped: &capabilities_core::SecretEnv,
    ) -> Self {
        if let Self::Stdio { secret_env, .. } = &mut self {
            *secret_env = mapped.for_server(id);
        }
        self
    }

    /// A server a plugin's `mcp.json` declared, as it starts. A plugin's
    /// server is never trusted the way a user can mark one: its read-only
    /// hints are not believed, so every call it serves goes through the
    /// permission gate as a writable one. lulu's default timeouts apply.
    pub(super) fn from_plugin(server: capabilities_core::PluginMcpServer) -> Self {
        use capabilities_core::PluginMcpTransport;
        let id = server.id();
        let plugin = Some(server.plugin);
        let aliases = server.aliases;
        let withheld_tools = server.withheld_tools;
        match server.transport {
            PluginMcpTransport::Stdio {
                command,
                args,
                env,
                cwd,
                root,
                data,
                guard,
                egress,
                secrets,
                sandbox,
            } => Self::Stdio {
                command,
                args,
                env,
                env_from: BTreeMap::new(),
                secrets,
                // Until the manager says what the user allowed: nothing.
                secret_env: capabilities_core::ServerEnv::unmapped(&id),
                cwd: Some(cwd),
                trusted: false,
                startup_timeout_secs: DEFAULT_STARTUP_TIMEOUT_SECS,
                tool_timeout_secs: DEFAULT_TOOL_TIMEOUT_SECS,
                plugin,
                confine: Some(PluginFolders::new(root, data, guard)),
                egress,
                aliases,
                withheld_tools,
                sandbox,
            },
            PluginMcpTransport::Http { url, headers } => Self::Http {
                url,
                bearer_token: None,
                bearer_token_env: None,
                headers,
                headers_from: BTreeMap::new(),
                trusted: false,
                startup_timeout_secs: DEFAULT_STARTUP_TIMEOUT_SECS,
                tool_timeout_secs: DEFAULT_TOOL_TIMEOUT_SECS,
                plugin,
                aliases,
                withheld_tools,
            },
        }
    }
}

/// The folders a plugin's stdio server stays in: its program, when it is a
/// path, in the plugin's folder; its working folder there or in the plugin's
/// data folder. The plugins' loader refused every link it saw; the check runs
/// again each time the server is spawned, links resolved, since a link can be
/// made after the loader looked and a closed server is started again on its
/// next call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct PluginFolders {
    pub(super) root: PathBuf,
    pub(super) data: PathBuf,
    /// Where `root` and `data` resolved when the server was configured: a
    /// plugin folder (or a folder above it) swapped for a link afterwards
    /// resolves elsewhere, and must not become the boundary it is checked by.
    loaded_root: PathBuf,
    loaded_data: PathBuf,
    /// Asked as the server spawns: the plugin may have changed since it was
    /// trusted.
    pub(super) guard: Option<capabilities_core::SpawnGuard>,
}

impl PluginFolders {
    /// The folders as they resolve now, at configure time (off the async
    /// thread: the server configs are built in `spawn_blocking`).
    pub(super) fn new(
        root: PathBuf,
        data: PathBuf,
        guard: Option<capabilities_core::SpawnGuard>,
    ) -> Self {
        let loaded_root = dunce::canonicalize(&root).unwrap_or_else(|_| root.clone());
        let loaded_data = dunce::canonicalize(&data).unwrap_or_else(|_| data.clone());
        Self {
            root,
            data,
            loaded_root,
            loaded_data,
            guard,
        }
    }

    /// `Ok` when `command` and `cwd` stay where they belong, and the data
    /// folder exists (it must exist before the server spawns); else what
    /// the server's status says.
    pub(super) async fn check(&self, command: &str, cwd: Option<&Path>) -> Result<(), McpError> {
        if let Some(guard) = self.guard.clone() {
            // A look at the folder, and a hash when it differs: off the
            // runtime's workers.
            tokio::task::spawn_blocking(move || guard.check())
                .await
                .map_err(|error| McpError::TrustCheck {
                    error: Arc::new(error),
                })?
                .map_err(|refusal| McpError::Distrusted(Arc::new(refusal)))?;
        }
        let resolve = |path: PathBuf, what: &'static str| async move {
            let spelled = path.clone();
            let resolved = tokio::task::spawn_blocking(move || dunce::canonicalize(spelled))
                .await
                .unwrap_or_else(|error| Err(std::io::Error::other(error)));
            match resolved {
                Ok(resolved) => Ok(resolved),
                Err(error) => Err(McpError::NotFound {
                    what,
                    command: command.to_string(),
                    path,
                    error: Arc::new(error),
                }),
            }
        };
        let command_of = || command.to_string();
        let root = resolve(self.root.clone(), "the plugin folder").await?;
        let data = resolve(self.data.clone(), "the plugin data folder").await?;
        if root != self.loaded_root || data != self.loaded_data {
            return Err(McpError::PluginFolderChanged {
                command: command_of(),
            });
        }
        if Path::new(command).is_absolute() {
            let program = resolve(PathBuf::from(command), "the program").await?;
            if !program.starts_with(&root) {
                return Err(McpError::ProgramOutside {
                    command: command_of(),
                });
            }
        }
        if let Some(cwd) = cwd {
            let folder = resolve(cwd.to_path_buf(), "the working folder").await?;
            if !folder.starts_with(&root) && !folder.starts_with(&data) {
                return Err(McpError::FolderOutside {
                    command: command_of(),
                });
            }
        }
        Ok(())
    }
}
