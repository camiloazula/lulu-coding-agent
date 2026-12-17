use std::collections::{BTreeMap, HashMap};
use std::future::Future;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use capabilities_core::RecoverPoisonedLock;
use rmcp::transport::{
    streamable_http_client::StreamableHttpClientTransportConfig, ConfigureCommandExt,
    StreamableHttpClientTransport, TokioChildProcess,
};
use rmcp::ServiceExt;

use super::dynamic_tools::{dedupe_exposed_tool_names, discovered_tool};
use super::error::McpError;
use super::inventory::{DiscoveredTool, Inventory, PublishedAlias};
use super::names::ServerNames;
use super::secrets::{Held, Keyed, ServerKeys, Spawn};
use super::server_config::{PluginFolders, ServerConfig};
use super::servers::{McpClient, McpServers, WorkspaceRoots};
use config::credentials::ExposeSecret as _;
use config::schema::is_variable_name;
use tracing::Instrument as _;

/// Environment variables preserved when launching a stdio MCP server. lulu's
/// own environment (which holds provider API keys) is cleared first so a
/// possibly-untrusted server can't read it; this base keeps the child able to
/// find executables and behave normally. Server-specific secrets come from the
/// explicit `env` / `env_from` config, never from inheritance.
pub(crate) const SAFE_ENV_PASSTHROUGH: &[&str] = &[
    "PATH",
    "HOME",
    "TMPDIR",
    "TMP",
    "TEMP",
    "LANG",
    "LC_ALL",
    "LC_CTYPE",
    "TERM",
    "USER",
    "LOGNAME",
    "SHELL",
    // Windows equivalents so `npx` / `node` / etc. still resolve there.
    "SYSTEMROOT",
    "SYSTEMDRIVE",
    "PATHEXT",
    "USERPROFILE",
    "APPDATA",
    "LOCALAPPDATA",
    "PROGRAMDATA",
    "PROGRAMFILES",
    "PROGRAMFILES(X86)",
    "COMSPEC",
    "WINDIR",
];

/// Connect to the server `id` as `cfg` says: spawn it, or open its address.
/// The secrets it declares are read from `keys`' credential store here, for
/// this one connection, and what was found comes back with it: that is what
/// gates the connection's calls, and what each entry held is what tells a
/// key changed since. `record` makes it the server's status too
/// ([`ServerKeys::for_spawn`]).
pub(super) async fn connect_client(
    id: &str,
    cfg: &ServerConfig,
    handler: WorkspaceRoots,
    keys: &ServerKeys,
    record: bool,
) -> Result<(McpClient, Keyed), McpError> {
    match cfg {
        ServerConfig::Stdio {
            command,
            args,
            env,
            env_from,
            secrets,
            secret_env,
            cwd,
            confine,
            egress,
            sandbox,
            ..
        } => {
            let server = StdioServer {
                id,
                command,
                args,
                env,
                env_from,
                secrets,
                secret_env,
                cwd,
                confine,
                egress,
                sandbox,
            };
            connect_stdio(server, handler, keys, record).await
        }
        ServerConfig::Http {
            url,
            bearer_token,
            bearer_token_env,
            headers,
            headers_from,
            ..
        } => {
            let server = HttpServer {
                id,
                url,
                bearer_token,
                bearer_token_env,
                headers,
                headers_from,
            };
            connect_http(server, handler, keys).await
        }
        ServerConfig::Refused { reason, .. } => Err(McpError::Refused(reason.clone())),
    }
}

/// What a stdio server's config says of its spawn, borrowed from it.
struct StdioServer<'a> {
    id: &'a str,
    command: &'a String,
    args: &'a Vec<String>,
    env: &'a BTreeMap<String, String>,
    env_from: &'a BTreeMap<String, String>,
    secrets: &'a Vec<capabilities_core::SecretFromStore>,
    secret_env: &'a capabilities_core::ServerEnv,
    cwd: &'a Option<PathBuf>,
    confine: &'a Option<PluginFolders>,
    egress: &'a Option<capabilities_core::EgressProxy>,
    sandbox: &'a Option<capabilities_core::SpawnSandbox>,
}

/// Start a stdio server's process and connect to it: the stdio arm of
/// [`connect_client`].
async fn connect_stdio(
    server: StdioServer<'_>,
    handler: WorkspaceRoots,
    keys: &ServerKeys,
    record: bool,
) -> Result<(McpClient, Keyed), McpError> {
    let folder = start_folder(&server, &handler).await?;
    let (args, env, launched) = launch_line(&server).await?;
    let StdioServer {
        id,
        command,
        env_from,
        secrets,
        secret_env,
        ..
    } = server;
    // The secrets the server is owed, from the credential store: set
    // in this child's environment and nowhere else. The span names
    // the variables, never a value.
    let names: Vec<&str> = secrets.iter().map(|secret| secret.env.as_str()).collect();
    let span = tracing::info_span!(
        "mcp.spawn",
        mcp.server = id,
        mcp.secrets = %names.join(",")
    );
    let Spawn { env: stored, keyed } = keys
        .for_spawn(
            id,
            secrets,
            secret_env,
            |name| {
                env_from
                    .get(name)
                    .is_some_and(|source| std::env::var_os(source).is_some())
            },
            record,
        )
        .instrument(span.clone())
        .await;
    let entered = span.enter();
    let (args, env) = (&args, &env);
    let program = launched.as_ref().map_or_else(
        || std::ffi::OsString::from(command),
        |launched| launched.program.clone().into_os_string(),
    );
    let process = tokio::process::Command::new(program).configure(|process| {
        // The launcher takes no arguments: its plan names the server's.
        if launched.is_none() {
            process.args(args);
        }
        if let Some(folder) = &folder {
            process.current_dir(folder);
        }
        // Do not leak lulu's own environment (which holds provider API
        // keys) to a possibly-untrusted MCP server. Start from a minimal
        // safe base so the child can still locate executables, then layer
        // the explicitly-configured `env` / `env_from` on top.
        process.env_clear();
        for key in SAFE_ENV_PASSTHROUGH {
            if let Ok(value) = std::env::var(key) {
                process.env(key, value);
            }
        }
        for (key, value) in env {
            process.env(key, value);
        }
        for (key, source) in env_from {
            if let Ok(value) = std::env::var(source) {
                process.env(key, value);
            }
        }
        // Last, so the store wins over an `env_from` of the same name.
        for (key, value) in &stored {
            process.env(key, value.expose_secret());
        }
        // The plan, after every other change to the environment.
        if let Some(launched) = &launched {
            for (key, value) in &launched.env {
                process.env(key, value);
            }
        }
    });
    // Spawn through the builder, NOT `TokioChildProcess::new`: rmcp's
    // builder defaults child stderr to `Stdio::inherit()` and overrides
    // whatever the command was configured with, so a misbehaving server
    // (e.g. `uv` with no subcommand printing its help) would dump
    // straight onto lulu's TUI and tear the render. Pipe stderr and
    // drain it to tracing — never the terminal, and never blocking the
    // child by filling an unread pipe.
    let (transport, stderr) = TokioChildProcess::builder(process)
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| McpError::Spawn {
            command: command.clone(),
            error: Arc::new(error),
        })?;
    drop(stored);
    drop(entered);
    let refusal = Arc::new(std::sync::Mutex::new(None));
    let draining = stderr.map(|stderr| {
        tokio::spawn(drain_child_stderr(
            command.clone(),
            stderr,
            launched.clone(),
            Arc::clone(&refusal),
        ))
    });
    match handler.serve(transport).await {
        Ok(client) => Ok((client, keyed)),
        Err(error) => {
            // A launcher that refused the plan wrote why and exited,
            // which ends the handshake: say the launcher's reason, not
            // the closed connection. Its line is read within a moment.
            if launched.is_some() {
                if let Some(draining) = draining {
                    let _ = tokio::time::timeout(Duration::from_secs(1), draining).await;
                }
            }
            let refused = refusal.lock().recover_poisoned().take();
            Err(refused.map_or_else(
                || McpError::Initialize(Arc::new(error)),
                |why| McpError::LauncherRefused {
                    command: command.clone(),
                    why,
                },
            ))
        }
    }
}

/// The arguments, environment and sandbox launch a stdio server starts
/// with: the egress proxy's address added, then the OS sandbox applied.
async fn launch_line(
    server: &StdioServer<'_>,
) -> Result<
    (
        Vec<String>,
        BTreeMap<String, String>,
        Option<capabilities_core::SandboxedSpawn>,
    ),
    McpError,
> {
    let StdioServer {
        command,
        args,
        env,
        egress,
        sandbox,
        ..
    } = *server;
    // Lulu's egress proxy, for a plugin that asked for it: started now
    // if it is not running, and its live address added to this spawn
    // only, so no config ever holds the port.
    let (mut args, mut env) = (args.clone(), env.clone());
    if let Some(egress) = egress {
        let address = egress.address().await.map_err(|why| McpError::Egress {
            command: command.clone(),
            why: Arc::new(why),
        })?;
        egress.apply(&address, &mut args, &mut env);
    }
    // A plugin's server starts in the OS sandbox, with the command
    // line it starts with (the proxy's argument included). A sandbox
    // that cannot be applied starts nothing.
    let launched = match sandbox {
        Some(sandbox) => sandbox
            .start(command, &args)
            .map_err(|why| McpError::Sandbox {
                command: command.clone(),
                why: Arc::new(why),
            })?,
        None => None,
    };
    Ok((args, env, launched))
}

/// The folder a stdio server starts in: the one it declared, else the
/// workspace's; one that is gone, or outside a plugin's folders, is an error.
async fn start_folder(
    server: &StdioServer<'_>,
    handler: &WorkspaceRoots,
) -> Result<Option<PathBuf>, McpError> {
    let StdioServer {
        command,
        cwd,
        confine,
        ..
    } = *server;
    // The folder the server declared, else the workspace's.
    let folder = cwd.clone().or_else(|| handler.workspace_folder());
    // A folder that is gone fails here, saying so; the spawn would
    // only say `No such file or directory`, which reads as the command.
    if let Some(folder) = &folder {
        if !tokio::fs::metadata(folder)
            .await
            .is_ok_and(|found| found.is_dir())
        {
            let (command, folder) = (command.clone(), folder.clone());
            return Err(if cwd.is_some() {
                McpError::ServerFolderGone { command, folder }
            } else {
                McpError::WorkspaceFolderGone { command, folder }
            });
        }
    }
    if let Some(folders) = confine {
        folders.check(command, folder.as_deref()).await?;
    }
    Ok(folder)
}

/// What an HTTP server's config says of its connection, borrowed from it.
struct HttpServer<'a> {
    id: &'a str,
    url: &'a String,
    bearer_token: &'a Option<String>,
    bearer_token_env: &'a Option<String>,
    headers: &'a BTreeMap<String, String>,
    headers_from: &'a BTreeMap<String, String>,
}

/// Connect to an HTTP server: the HTTP arm of [`connect_client`].
async fn connect_http(
    server: HttpServer<'_>,
    handler: WorkspaceRoots,
    keys: &ServerKeys,
) -> Result<(McpClient, Keyed), McpError> {
    let HttpServer {
        id,
        url,
        bearer_token,
        bearer_token_env,
        headers,
        headers_from,
    } = server;
    // A bearer token named by its variable comes from the credential
    // store first (`mcp:<server>:<variable>`), then the environment.
    // What the entry held stays with the connection, so a token
    // changed in the store since is used from the next request.
    let (stored, held) = match (
        bearer_token.as_deref().filter(|token| !token.is_empty()),
        bearer_token_env.as_deref(),
    ) {
        (None, Some(name)) if is_variable_name(name) => keys.value(id, name).await,
        _ => (None, Held::default()),
    };
    let transport_config = http_transport_config(
        url,
        bearer_token.as_deref(),
        bearer_token_env.as_deref(),
        headers,
        headers_from,
        |name| {
            if bearer_token_env.as_deref() == Some(name) {
                if let Some(value) = &stored {
                    return Some(value.expose_secret().to_owned());
                }
            }
            keys.credential_var(name)
        },
    )?;
    let transport = StreamableHttpClientTransport::from_config(transport_config);
    let client = handler
        .serve(transport)
        .await
        .map_err(|error| McpError::Initialize(Arc::new(error)))?;
    Ok((
        client,
        Keyed {
            found: Vec::new(),
            held,
            sources: Vec::new(),
        },
    ))
}

/// The transport of an HTTP server: its headers, and its bearer token. The
/// token written in the config wins over the one in the variable
/// `bearer_token_env` names. A variable that is named and not set (in
/// `lookup`) fails the connect and says which, so the server's status says so
/// rather than a bare 401 from a server that was sent no credentials.
pub(super) fn http_transport_config(
    url: &str,
    bearer_token: Option<&str>,
    bearer_token_env: Option<&str>,
    headers: &BTreeMap<String, String>,
    headers_from: &BTreeMap<String, String>,
    lookup: impl Fn(&str) -> Option<String>,
) -> Result<StreamableHttpClientTransportConfig, McpError> {
    let header_name = |key: &String, error: &dyn std::fmt::Display| McpError::HeaderName {
        key: key.clone(),
        error: error.to_string(),
    };
    let header_value = |key: &String, error: &dyn std::fmt::Display| McpError::HeaderValue {
        key: key.clone(),
        error: error.to_string(),
    };
    let header_value_from = |key: &String, variable: &String, error: &dyn std::fmt::Display| {
        McpError::HeaderValueFrom {
            key: key.clone(),
            variable: variable.clone(),
            error: error.to_string(),
        }
    };
    let mut custom_headers = HashMap::new();
    for (key, value) in headers {
        let name = key.parse().map_err(|error| header_name(key, &error))?;
        let value = value.parse().map_err(|error| header_value(key, &error))?;
        custom_headers.insert(name, value);
    }
    for (key, source) in headers_from {
        let value = lookup(source).ok_or_else(|| McpError::Unset {
            what: format!("header `{key}` env"),
            name: source.clone(),
            hint: "",
        })?;
        let name = key.parse().map_err(|error| header_name(key, &error))?;
        let value = value
            .parse()
            .map_err(|error| header_value_from(key, source, &error))?;
        custom_headers.insert(name, value);
    }
    let mut config = StreamableHttpClientTransportConfig::with_uri(url.to_string())
        .custom_headers(custom_headers);
    let token = match (
        bearer_token.filter(|token| !token.is_empty()),
        bearer_token_env,
    ) {
        (Some(token), _) => Some(token.to_string()),
        (None, Some(source)) => Some(lookup(source).ok_or_else(|| McpError::Unset {
            what: "bearer token env".to_string(),
            name: source.to_string(),
            hint: "; put the token in Bearer token",
        })?),
        (None, None) => None,
    };
    if let Some(token) = token {
        // rmcp sends it as `Authorization: Bearer <token>` itself.
        config = config.auth_header(token);
    }
    Ok(config)
}

/// Continuously read a stdio MCP server's stderr and forward each line to
/// tracing at debug level. This keeps server diagnostics available (in the log,
/// never on the TUI) and prevents the child from blocking on a full, unread
/// stderr pipe. Ends when the child closes stderr (i.e. exits).
async fn drain_child_stderr(
    command: String,
    stderr: tokio::process::ChildStderr,
    launched: Option<capabilities_core::SandboxedSpawn>,
    refusal: Arc<std::sync::Mutex<Option<String>>>,
) {
    use tokio::io::{AsyncBufReadExt, BufReader};
    let mut lines = BufReader::new(stderr).lines();
    while let Ok(Some(mut line)) = lines.next_line().await {
        // The launcher's own refusal, marked with a nonce the server never
        // sees: kept for the server's status and logged as a failure.
        if let Some(why) = launched
            .as_ref()
            .and_then(|launched| launched.failure(&line))
        {
            tracing::warn!(mcp.command = %command, "mcp server not sandboxed, not started: {why}");
            *refusal.lock().recover_poisoned() = Some(why.to_owned());
            continue;
        }
        // A server may print the key lulu set in its environment (a vendor's
        // "invalid key ..."): the log gets the line scrubbed.
        redaction::scrub_text(&mut line);
        tracing::debug!(mcp.command = %command, "mcp server stderr: {line}");
    }
}

/// `future`, failed as a [`McpError::TimedOut`] past `timeout`.
pub(super) async fn timeout_call<T>(
    timeout: Duration,
    future: impl Future<Output = Result<T, impl Into<McpError>>>,
) -> Result<T, McpError> {
    tokio::time::timeout(timeout, future)
        .await
        .map_err(|_| McpError::TimedOut {
            seconds: timeout.as_secs(),
        })?
        .map_err(Into::into)
}

pub(super) async fn run_mcp_on_manager<F, Fut, T>(
    manager: Arc<McpServers>,
    operation: F,
) -> Result<T, McpError>
where
    F: FnOnce(Arc<McpServers>, u64) -> Fut + Send + 'static,
    Fut: Future<Output = Result<T, McpError>> + Send + 'static,
    T: Send + 'static,
{
    manager.run_tracked(operation).await
}

pub(super) async fn refresh_inventory(
    manager: Arc<McpServers>,
    servers: BTreeMap<String, ServerConfig>,
    generation: u64,
    mut cancel: tokio::sync::oneshot::Receiver<()>,
) -> Option<Inventory> {
    if !manager.reconcile(&servers, generation).await {
        return None;
    }

    // A slow or unavailable server must cost at most its own startup timeout,
    // not delay every server after it. JoinSet starts every independent
    // discovery concurrently and aborts its children if the parent background
    // refresh is cancelled by a newer configuration generation.
    let names = Arc::new(ServerNames::of(&servers));
    let plugin_ids: std::collections::HashSet<String> = servers
        .iter()
        .filter(|(_, cfg)| cfg.plugin().is_some())
        .map(|(id, _)| id.clone())
        .collect();
    let mut pending = tokio::task::JoinSet::new();
    for (server, cfg) in servers {
        let manager = manager.clone();
        let names = names.clone();
        pending.spawn(async move {
            let discovered = Box::pin(discover_server_tools(
                manager, &names, &server, &cfg, generation,
            ))
            .await;
            (server, discovered)
        });
    }

    let mut tools = Vec::new();
    let mut inventory = Inventory::default();
    loop {
        tokio::select! {
            biased;
            _ = &mut cancel => {
                // JoinSet::drop aborts children but does not join their
                // cancellation. Cooperative shutdown keeps the parent alive
                // until every connect/list future (and stdio transport it
                // owns) has actually been dropped.
                pending.shutdown().await;
                return None;
            }
            result = pending.join_next() => {
                match result {
                    Some(Ok((server, Ok(mut found)))) => {
                        tools.append(&mut found.tools);
                        inventory.aliases.append(&mut found.aliases);
                        if !found.notes.is_empty() {
                            inventory.alias_notes.insert(server, found.notes);
                        }
                    }
                    Some(Ok((server, Err(error)))) => {
                        // What a server answered can quote its key; the
                        // status row and `mcp_list_servers` show this text.
                        let mut error = error.to_string();
                        redaction::scrub_text(&mut error);
                        inventory.errors.insert(server, error);
                    }
                    Some(Err(error)) => {
                        inventory.errors.insert(
                            "*".to_string(),
                            format!("MCP discovery worker failed: {error}"),
                        );
                    }
                    None => break,
                }
            }
        }
    }
    order_for_dedupe(&mut tools, &plugin_ids);
    inventory.tools = dedupe_exposed_tool_names(tools);
    // One owner per name: the plugins capability attached each alias to its
    // owner's server only; in server order, should two ever arrive.
    inventory
        .aliases
        .sort_by(|first, second| first.server.cmp(&second.server));
    Some(inventory)
}

/// What discovery found on one server: its tools, and the aliases it serves.
struct ServerInventory {
    tools: Vec<DiscoveredTool>,
    aliases: Vec<PublishedAlias>,
    notes: Vec<String>,
}

/// Discovery finishes in any order. A name two servers would share goes to the
/// one listed first: the user's servers before a plugin's, then by id, so a
/// plugin can never take a name a server of the user's has.
pub(super) fn order_for_dedupe(
    tools: &mut [DiscoveredTool],
    plugin_ids: &std::collections::HashSet<String>,
) {
    tools.sort_by(|first, second| {
        (plugin_ids.contains(&first.server), &first.server)
            .cmp(&(plugin_ids.contains(&second.server), &second.server))
    });
}

async fn discover_server_tools(
    manager: Arc<McpServers>,
    names: &ServerNames,
    server: &str,
    cfg: &ServerConfig,
    generation: u64,
) -> Result<ServerInventory, McpError> {
    // A server that is not used has no tools: its status says why.
    if let Some(reason) = cfg.refusal() {
        return Err(McpError::Refused(reason.clone()));
    }
    let trusted = cfg.trusted();
    let timeout = cfg.startup_timeout();
    // Bound the complete connect + initialize + inventory operation, rather
    // than granting a fresh full timeout to both phases.
    let remote_tools = timeout_call(
        timeout,
        Box::pin(async {
            let peer = manager.discovery_peer(server, cfg, generation).await?;
            peer.list_all_tools().await.map_err(McpError::from)
        }),
    )
    .await?;
    let Split {
        wrappers,
        aliases,
        notes,
    } = split_tools(server, cfg, remote_tools);
    Ok(ServerInventory {
        tools: wrappers
            .into_iter()
            .map(|tool| discovered_tool(server, names, trusted, tool))
            .collect(),
        aliases,
        notes,
    })
}

/// What rmcp's own error says when the transport closed before the server
/// answered: the reason is in the transport worker's log line, which lulu's
/// logger leaves out unless asked.
const CONNECTION_CLOSED: &str = "connection closed:";

/// The one line the log holds for a server discovery could not reach or start,
/// said when the result is published (a discovery a newer configuration
/// replaced says nothing). It is lulu's own: rmcp's transport worker logs the
/// same failure as an `ERROR` with the whole `reqwest` error, which `telemetry`
/// keeps out of the log. `address` is already the one a log may show
/// ([`ServerConfig::address`]); what the server answered can quote its key, so
/// the text is scrubbed as the status row's is.
pub(super) fn warn_unavailable(name: &str, address: &str, error: &str) {
    let mut error = error.to_owned();
    let mut address = address.to_owned();
    redaction::scrub_text(&mut error);
    redaction::scrub_text(&mut address);
    let hint = if error.starts_with(CONNECTION_CLOSED) {
        "; the transport's own reason shows with `logger.level: info,rmcp=error`"
    } else {
        ""
    };
    tracing::warn!(
        mcp.server = name,
        address = address.as_str(),
        error = error.as_str(),
        "MCP server {name} ({address}) is not available; its tools are not offered{hint}"
    );
}

/// What a server's listing becomes: the tools that get an `mcp__` wrapper, the
/// aliases published, and what the server's row says of both.
pub(super) struct Split {
    pub(super) wrappers: Vec<rmcp::model::Tool>,
    pub(super) aliases: Vec<PublishedAlias>,
    pub(super) notes: Vec<String>,
}

/// Classify the tools a server listed. A tool the config withholds (an alias's,
/// its canonical name switched off or served by another plugin) is published
/// under no name, and its row says why. An alias is published only when the
/// server lists the tool it names, and that tool is reserved for the canonical
/// name: it gets no `mcp__` wrapper, so it takes no name and no slot from the
/// others, and is reached only as the canonical tool.
pub(super) fn split_tools(
    server: &str,
    cfg: &ServerConfig,
    remote_tools: Vec<rmcp::model::Tool>,
) -> Split {
    let mut notes = Vec::new();
    let (withheld, remote_tools): (Vec<_>, Vec<_>) = remote_tools
        .into_iter()
        .partition(|tool| cfg.withheld(&tool.name).is_some());
    for tool in withheld {
        if let Some(reason) = cfg.withheld(&tool.name) {
            notes.push(format!("{} withheld: {}", tool.name, reason.words()));
        }
    }
    let mut aliases = Vec::new();
    for alias in cfg.aliases() {
        let name = alias.canonical.as_str();
        // The tool is found as it is reserved: by its name's key, so a server
        // that lists `Web_Search_Exa` for the alias's `web_search_exa` is
        // called by the spelling it lists, and the exact one wins a tie.
        let listed = remote_tools
            .iter()
            .find(|tool| tool.name == alias.tool.as_str())
            .or_else(|| {
                remote_tools
                    .iter()
                    .find(|tool| cfg.reserved(&tool.name).is_some_and(|found| found == alias))
            });
        if let Some(listed) = listed {
            notes.push(format!("serves {name}"));
            aliases.push(PublishedAlias {
                server: server.to_owned(),
                alias: capabilities_core::ToolAlias {
                    tool: listed.name.to_string(),
                    ..alias.clone()
                },
            });
        } else {
            tracing::warn!(
                mcp.server = server,
                tool = alias.tool.as_str(),
                "a plugin's alias names a tool its server does not list; nothing is published"
            );
            notes.push(format!("{name}: tool not found: {}", alias.tool));
        }
    }
    let wrappers = remote_tools
        .into_iter()
        .filter(|tool| cfg.reserved(&tool.name).is_none())
        .collect();
    Split {
        wrappers,
        aliases,
        notes,
    }
}
