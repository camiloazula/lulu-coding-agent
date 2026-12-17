//! `mcp_list_servers`: the configured servers, and whether each is connected.

use super::EmptyArgs;
use super::ServerList;
use super::ServerSummary;
use crate::names::ServerNames;
use crate::McpCapability;
use capabilities_core::RecoverPoisonedLock;
use capabilities_core::ToolResponse;

/// What `mcp_list_servers` answers.
pub(crate) fn list_servers(mcp: &McpCapability, args: EmptyArgs) -> ToolResponse<ServerList> {
    // The tool takes no arguments; destructure the empty payload so the
    // macro-bound parameter is consumed (no underscore-prefixed binding).
    let EmptyArgs {} = args;
    let state = mcp.published.state.read().recover_poisoned();
    let connected = mcp.manager.connection_snapshot();
    let names = ServerNames::of(&state.servers);
    let servers = state
        .servers
        .iter()
        .map(|(id, server)| ServerSummary {
            name: names.name_of(id).to_owned(),
            source: server.plugin().map(str::to_owned),
            transport: server.transport_name(),
            trusted: server.trusted(),
            connected: connected.contains_key(id),
            protocol_version: connected
                .get(id)
                .and_then(|server| server.protocol_version.clone()),
            implementation: connected
                .get(id)
                .and_then(|server| server.implementation.clone()),
            status: state
                .errors
                .get(id)
                .or_else(|| state.errors.get("*"))
                .map_or_else(
                    || {
                        if state.refreshing {
                            "discovering".to_string()
                        } else {
                            "ok".to_string()
                        }
                    },
                    |error| format!("error: {error}"),
                ),
            keys: mcp.manager.keys.notes(id),
        })
        .collect();
    ToolResponse::ok("configured MCP servers", ServerList { servers })
}
