//! What the capability publishes: the servers' tools, their names and the
//! state discovery leaves, shared with the servers that refresh it.

use std::collections::BTreeMap;
use std::sync::{Arc, RwLock};

use capabilities_core::RecoverPoisonedLock;

use crate::capability::MAX_DYNAMIC_TOOLS;
use crate::error::{McpError, UnknownServer};
use crate::names::ServerNames;
use crate::server_config::ServerConfig;
use crate::servers::McpState;
use crate::tool_listing::pasted_names;
use crate::tools::Resolved;
use crate::transport::{run_mcp_on_manager, timeout_call};
use crate::McpCapability;

/// The capability's published state, behind the lock its servers share.
#[derive(Clone, Default)]
pub(crate) struct Published {
    pub(crate) state: Arc<RwLock<McpState>>,
}

impl McpCapability {
    /// Whether `alias` is served by server `id` as far as is known: discovery
    /// published it, or has not finished.
    pub(super) fn serves(&self, id: &str, alias: &capabilities_core::ToolAlias) -> bool {
        let state = self.published.state.read().recover_poisoned();
        state.refreshing
            || state.aliases.iter().any(|published| {
                published.server == id && published.alias.canonical == alias.canonical
            })
    }

    /// The aliases of server `id` that [`Self::serves`]: the ones a listing
    /// names as the canonical tool.
    pub(super) fn served_aliases(
        &self,
        id: &str,
        cfg: &ServerConfig,
    ) -> Vec<capabilities_core::ToolAlias> {
        cfg.aliases()
            .iter()
            .filter(|alias| self.serves(id, alias))
            .cloned()
            .collect()
    }

    /// Whether discovery published `server`'s tool called `name`.
    pub(super) fn publishes(&self, server: &str, name: &str) -> bool {
        self.published
            .state
            .read()
            .recover_poisoned()
            .tools
            .iter()
            .take(MAX_DYNAMIC_TOOLS)
            .any(|discovered| discovered.server == server && discovered.original_name == name)
    }

    /// The tool `mcp_call_tool` sends for the `tool` it was given: the text as
    /// it stands, except that an `mcp__` name of this server's published tool
    /// is that tool's own name. A published tool of the very name wins over an
    /// `mcp__` name; another server's `mcp__` name is a literal.
    pub(super) fn called_tool(&self, server: &str, tool: &str) -> String {
        if self.publishes(server, tool) {
            return tool.to_owned();
        }
        self.published
            .state
            .read()
            .recover_poisoned()
            .tools
            .iter()
            .take(MAX_DYNAMIC_TOOLS)
            .find(|discovered| discovered.server == server && discovered.exposed_name == tool)
            .map_or_else(
                || tool.to_owned(),
                |discovered| discovered.original_name.clone(),
            )
    }

    /// The tools the server lists, asking it; `None` when it could not be
    /// asked. Only a failed call, or a `tool` that reads as a copied line,
    /// asks: a server answers a tool it does not have like a call whose
    /// arguments it refuses.
    pub(super) async fn server_tool_names(&self, server: &str) -> Option<Vec<String>> {
        let capability = self.clone();
        let server = server.to_owned();
        run_mcp_on_manager(
            self.manager.clone(),
            move |manager, generation| async move {
                let cfg = capability.server_config(&server, generation)?;
                let peer = manager
                    .peer_for_generation(&server, &cfg, generation)
                    .await?;
                let listed = timeout_call(cfg.startup_timeout(), peer.list_all_tools()).await?;
                Ok(listed
                    .iter()
                    .filter(|tool| {
                        cfg.withheld(&tool.name).is_none() && cfg.reserved(&tool.name).is_none()
                    })
                    .map(|tool| tool.name.to_string())
                    .collect())
            },
        )
        .await
        .ok()
    }

    /// The name to pass when `given` is not a tool of the server but cleaning
    /// it the way a copied line is read ([`pasted_names`]) names one. `None`
    /// when `given` is a tool as it stands, when cleaning changes nothing, when
    /// no cleaned name is a tool, or when the server could not be asked: the
    /// call is then sent as given.
    pub(super) async fn clean_name_for(&self, server: &str, given: &str) -> Option<String> {
        let cleaned: Vec<String> = pasted_names(given)
            .into_iter()
            .filter(|name| name != given)
            .collect();
        if cleaned.is_empty() {
            return None;
        }
        let listed = self.server_tool_names(server).await?;
        if listed.iter().any(|name| name == given) {
            return None;
        }
        cleaned
            .into_iter()
            .find(|name| listed.contains(&self.called_tool(server, name)))
    }

    /// The names of the servers now configured.
    pub(super) fn names(&self) -> ServerNames {
        ServerNames::of(&self.published.state.read().recover_poisoned().servers)
    }

    /// The server `given` names: the name the model was shown, or the id. A
    /// server that is configured but not used says why; one that is not
    /// configured says which it may have meant.
    pub(super) fn resolve(&self, given: &str) -> Result<Resolved, McpError> {
        let state = self.published.state.read().recover_poisoned();
        let names = ServerNames::of(&state.servers);
        if let Some(id) = names.resolve(given) {
            return Ok(Resolved {
                id: id.to_owned(),
                name: names.name_of(id).to_owned(),
            });
        }
        Err(
            match state.servers.get(given).and_then(ServerConfig::refusal) {
                Some(reason) => McpError::Refused(reason.clone()),
                None => McpError::UnknownServer(UnknownServer::new(given, names)),
            },
        )
    }

    /// The servers `server` (an id) selects, or every one that is used.
    pub(super) fn selected_servers(
        &self,
        server: Option<String>,
        generation: u64,
    ) -> Result<BTreeMap<String, ServerConfig>, McpError> {
        let state = self.published.state.read().recover_poisoned();
        if state.generation != generation {
            return Err(McpError::Superseded);
        }
        if let Some(server) = server {
            let cfg = state
                .servers
                .get(&server)
                .filter(|cfg| cfg.refusal().is_none())
                .cloned()
                .ok_or_else(|| {
                    McpError::UnknownServer(UnknownServer::new(
                        &server,
                        ServerNames::of(&state.servers),
                    ))
                })?;
            Ok(BTreeMap::from([(server, cfg)]))
        } else {
            Ok(state
                .servers
                .iter()
                .filter(|(_, cfg)| cfg.refusal().is_none())
                .map(|(id, cfg)| (id.clone(), cfg.clone()))
                .collect())
        }
    }

    pub(super) fn server_config(
        &self,
        server: &str,
        generation: u64,
    ) -> Result<ServerConfig, McpError> {
        let state = self.published.state.read().recover_poisoned();
        if state.generation != generation {
            return Err(McpError::Superseded);
        }
        state
            .servers
            .get(server)
            .filter(|cfg| cfg.refusal().is_none())
            .cloned()
            .ok_or_else(|| {
                McpError::UnknownServer(UnknownServer::new(server, ServerNames::of(&state.servers)))
            })
    }
}
