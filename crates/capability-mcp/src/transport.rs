use std::collections::{BTreeMap, HashMap};
use std::future::Future;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use rmcp::transport::{
    streamable_http_client::StreamableHttpClientTransportConfig, ConfigureCommandExt,
    StreamableHttpClientTransport, TokioChildProcess,
};
use rmcp::ServiceExt;

use super::dynamic_tools::{dedupe_exposed_tool_names, discovered_tool};
use super::manager::{LuluClientHandler, McpClient, McpManager};
use super::{DiscoveredTool, ServerConfig, SAFE_ENV_PASSTHROUGH};

pub(super) async fn connect_client(cfg: &ServerConfig) -> Result<McpClient, String> {
    match cfg {
        ServerConfig::Stdio {
            command,
            args,
            env,
            env_from,
            ..
        } => {
            let cmd = tokio::process::Command::new(command).configure(|cmd| {
                cmd.args(args);
                // Do not leak lulu's own environment (which holds provider API
                // keys) to a possibly-untrusted MCP server. Start from a minimal
                // safe base so the child can still locate executables, then layer
                // the explicitly-configured `env` / `env_from` on top.
                cmd.env_clear();
                for key in SAFE_ENV_PASSTHROUGH {
                    if let Ok(value) = std::env::var(key) {
                        cmd.env(key, value);
                    }
                }
                for (key, value) in env {
                    cmd.env(key, value);
                }
                for (key, source) in env_from {
                    if let Ok(value) = std::env::var(source) {
                        cmd.env(key, value);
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
            let (transport, stderr) = TokioChildProcess::builder(cmd)
                .stderr(Stdio::piped())
                .spawn()
                .map_err(|e| format!("failed to start MCP stdio server `{command}`: {e}"))?;
            if let Some(stderr) = stderr {
                tokio::spawn(drain_child_stderr(command.clone(), stderr));
            }
            LuluClientHandler
                .serve(transport)
                .await
                .map_err(|e| e.to_string())
        }
        ServerConfig::Http {
            url,
            bearer_token_env,
            headers,
            headers_from,
            ..
        } => {
            let mut custom_headers = HashMap::new();
            for (key, value) in headers {
                let name = key
                    .parse()
                    .map_err(|e| format!("invalid MCP HTTP header name `{key}`: {e}"))?;
                let value = value
                    .parse()
                    .map_err(|e| format!("invalid MCP HTTP header value for `{key}`: {e}"))?;
                custom_headers.insert(name, value);
            }
            for (key, source) in headers_from {
                if let Ok(value) = std::env::var(source) {
                    let name = key
                        .parse()
                        .map_err(|e| format!("invalid MCP HTTP header name `{key}`: {e}"))?;
                    let value = value.parse().map_err(|e| {
                        format!("invalid MCP HTTP header value from `{source}` for `{key}`: {e}")
                    })?;
                    custom_headers.insert(name, value);
                }
            }
            let mut transport_config = StreamableHttpClientTransportConfig::with_uri(url.clone())
                .custom_headers(custom_headers);
            if let Some(source) = bearer_token_env {
                if let Ok(token) = std::env::var(source) {
                    transport_config = transport_config.auth_header(format!("Bearer {token}"));
                }
            }
            let transport = StreamableHttpClientTransport::from_config(transport_config);
            LuluClientHandler
                .serve(transport)
                .await
                .map_err(|e| e.to_string())
        }
    }
}

/// Continuously read a stdio MCP server's stderr and forward each line to
/// tracing at debug level. This keeps server diagnostics available (in the log,
/// never on the TUI) and prevents the child from blocking on a full, unread
/// stderr pipe. Ends when the child closes stderr (i.e. exits).
async fn drain_child_stderr(command: String, stderr: tokio::process::ChildStderr) {
    use tokio::io::{AsyncBufReadExt, BufReader};
    let mut lines = BufReader::new(stderr).lines();
    while let Ok(Some(line)) = lines.next_line().await {
        tracing::debug!(mcp.command = %command, "mcp server stderr: {line}");
    }
}

pub(super) async fn timeout_call<T>(
    timeout: Duration,
    fut: impl Future<Output = Result<T, impl std::fmt::Display>>,
) -> Result<T, String> {
    tokio::time::timeout(timeout, fut)
        .await
        .map_err(|_| format!("MCP request timed out after {}s", timeout.as_secs()))?
        .map_err(|e| e.to_string())
}

pub(super) async fn run_mcp_on_manager<F, Fut, T>(
    manager: Arc<McpManager>,
    f: F,
) -> Result<T, String>
where
    F: FnOnce(Arc<McpManager>) -> Fut + Send + 'static,
    Fut: Future<Output = Result<T, String>> + Send + 'static,
    T: Send + 'static,
{
    tokio::task::spawn_blocking(move || block_on_mcp_thread(manager, f))
        .await
        .map_err(|e| format!("MCP worker failed: {e}"))?
}

pub(super) fn refresh_inventory_blocking(
    manager: Arc<McpManager>,
    servers: BTreeMap<String, ServerConfig>,
) -> Result<(Vec<DiscoveredTool>, BTreeMap<String, String>), String> {
    block_on_mcp_thread(manager, move |inner| async move {
        inner.reconcile(&servers).await;
        let mut tools = Vec::new();
        let mut errors = BTreeMap::new();
        for (server, cfg) in servers {
            match discover_server_tools(inner.clone(), &server, &cfg).await {
                Ok(mut found) => tools.append(&mut found),
                Err(error) => {
                    errors.insert(server, error);
                }
            }
        }
        Ok((dedupe_exposed_tool_names(tools), errors))
    })
}

pub(super) fn close_all_blocking(manager: Arc<McpManager>) -> Result<(), String> {
    block_on_mcp_thread(manager, |inner| async move {
        inner.close_all().await;
        Ok(())
    })
}

fn block_on_mcp_thread<F, Fut, T>(manager: Arc<McpManager>, f: F) -> Result<T, String>
where
    F: FnOnce(Arc<McpManager>) -> Fut + Send + 'static,
    Fut: Future<Output = Result<T, String>> + Send + 'static,
    T: Send + 'static,
{
    std::thread::spawn(move || {
        let inner = manager.clone();
        manager.block_on(f(inner))
    })
    .join()
    .map_err(|_| "MCP runtime worker panicked".to_string())?
}

async fn discover_server_tools(
    manager: Arc<McpManager>,
    server: &str,
    cfg: &ServerConfig,
) -> Result<Vec<DiscoveredTool>, String> {
    let trusted = cfg.trusted();
    let timeout = cfg.startup_timeout();
    let peer = manager.peer(server, cfg).await?;
    let remote_tools = timeout_call(timeout, peer.list_all_tools()).await?;
    Ok(remote_tools
        .into_iter()
        .map(|tool| discovered_tool(server, trusted, tool))
        .collect())
}
