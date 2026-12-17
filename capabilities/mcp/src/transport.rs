use std::collections::BTreeMap;
use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use super::dynamic_tools::{dedupe_exposed_tool_names, discovered_tool};
use super::error::McpError;
use super::inventory::{DiscoveredTool, Inventory, PublishedAlias};
use super::names::ServerNames;
use super::server_config::ServerConfig;
use super::servers::McpServers;

mod connect;

pub(super) use connect::connect_client;
#[cfg(test)]
pub(super) use connect::http_transport_config;
#[cfg(test)]
pub(crate) use connect::SAFE_ENV_PASSTHROUGH;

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
