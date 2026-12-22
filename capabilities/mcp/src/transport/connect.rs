//! Connecting to one server: spawning a stdio server, in its sandbox and with
//! only the environment it is owed, or opening an HTTP server's address.

use std::collections::{BTreeMap, HashMap};
use std::ffi::OsString;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use capabilities_core::program_path::{no_current_folder_search, program_to_start};
use capabilities_core::RecoverPoisonedLock;
use rmcp::transport::{
    streamable_http_client::StreamableHttpClientTransportConfig, ConfigureCommandExt,
    StreamableHttpClientTransport, TokioChildProcess,
};
use rmcp::ServiceExt;

use crate::error::McpError;
use crate::secrets::{Held, Keyed, ServerKeys, Spawn};
use crate::server_config::{PluginFolders, ServerConfig};
use crate::servers::{McpClient, WorkspaceRoots};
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
pub(crate) async fn connect_client(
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

/// The `PATH` the server's program is looked for on: the one its config sets,
/// under any casing as Windows reads it, else lulu's own, which it inherits.
fn child_path(
    env: &BTreeMap<String, String>,
    env_from: &BTreeMap<String, String>,
) -> Option<OsString> {
    let named = |key: &str| key.eq_ignore_ascii_case("PATH");
    env_from
        .iter()
        .find(|(key, _)| named(key))
        .and_then(|(_, source)| std::env::var_os(source))
        .or_else(|| {
            env.iter()
                .find(|(key, _)| named(key))
                .map(|(_, value)| value.into())
        })
        .or_else(|| std::env::var_os("PATH"))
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
        || program_to_start(command, child_path(env, env_from).as_deref()),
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
        no_current_folder_search(process.as_std_mut());
    });
    #[cfg(windows)]
    let process = one_job(process);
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

/// The server's process put, with all it starts, in one job object: `npx` is a
/// `cmd.exe` that starts Node, and killing the server must end both. It also
/// has no console window of its own.
#[cfg(windows)]
fn one_job(process: tokio::process::Command) -> process_wrap::tokio::CommandWrap {
    use windows::Win32::System::Threading::CREATE_NO_WINDOW;

    let mut wrapped = process_wrap::tokio::CommandWrap::from(process);
    wrapped
        .wrap(process_wrap::tokio::CreationFlags(CREATE_NO_WINDOW))
        .wrap(process_wrap::tokio::JobObject);
    wrapped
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
pub(crate) fn http_transport_config(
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

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use capabilities_core::{shell_program, witness::Witness};

    #[tokio::test]
    async fn killing_a_server_ends_what_it_started() {
        let mut witness = Witness::bind().await.expect("a port");
        let mut command = tokio::process::Command::new(shell_program().expect("a shell"));
        let script = format!("{}\nsleep 60 & echo >&3; wait", witness.line());
        command.arg("-c").arg(script);
        let (transport, _) = TokioChildProcess::builder(one_job(command))
            .spawn()
            .expect("a server");
        witness.said().await.expect("the sleep has started");

        drop(transport);

        witness.gone().await.expect("nothing is left");
    }
}
