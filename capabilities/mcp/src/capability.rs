//! The MCP capability: [`McpCapability`], its `Capability` and `Lifecycle`
//! impls, the management tools (`mcp_list_servers` to `mcp_get_prompt`) and
//! what the tools share to name, reserve and call a server's tool.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};
use std::time::Duration;

use async_trait::async_trait;
use capabilities_core::budget::WindowPlan;
use capabilities_core::RecoverPoisonedLock;
use capabilities_core::{
    Capability, CapabilityContext, CapabilityResources, Hooks, Instruction, Lifecycle,
    McpServerStatus, StatusRow, ToolResponse, WorkflowStep,
};
use model::{Tool, ToolDef, ToolDisplay, ToolFault};
use rmcp::model::{
    CallToolRequestParams, ErrorCode, GetPromptRequestParams, JsonObject, ReadResourceRequestParams,
};
use serde_json::{json, Value};
use tool_macro::tool;

use crate::images::{self, save_images, DEFAULT_MAX_IMAGE_BYTES};
use crate::inventory::{DiscoveredTool, PublishedAlias};
use crate::names::ServerNames;
use crate::server_config::{ServerConfig, CONFIG_SERVERS};
use crate::servers::{
    close_entries, configure_mcp_state_applying, refresh_mcp_state, ConnectedServer, McpServers,
    McpState, McpTestReport,
};
use crate::summaries::{summarize_call_result, summarize_resource};
use crate::tool_listing::{
    has_tool, listing_budget, narrow_next, pasted_names, server_tools, ServerTools,
};
use crate::tools::{
    clean_name_wanted, clip, is_error_reply, refusal, rejection, reserved_in, reserved_tool,
    unknown_server, unknown_tool, CallToolArgs, EmptyArgs, GetPromptArgs, ListServerItemsArgs,
    ListToolsArgs, McpCallResult, NamedTool, PromptRender, PromptsByServer, ReadResourceArgs,
    Resolved, ResourceRead, ResourcesByServer, ServerList, ServerSummary, ToolsByServer,
    SUMMARY_NAME_BYTES,
};
use crate::transport::{connect_client, run_mcp_on_manager, timeout_call};

const MAX_DYNAMIC_TOOLS: usize = 128;

/// The management tool that lists a server's tools; with `mcp_call_tool`, one of
/// the two that stay advertised once a server is configured.
const LIST_TOOLS: &str = "mcp_list_tools";

/// What the discovery note says of the five management tools that are deferred
/// but named: one line for all of them.
const MANAGEMENT_GROUP: &str = "MCP server status, resources and prompt templates";

#[derive(Clone)]
pub struct McpCapability {
    pub(crate) state: Arc<RwLock<McpState>>,
    pub(crate) manager: Arc<McpServers>,
    /// The most one returned image may weigh, from `configure`.
    pub(crate) max_image_bytes: Arc<AtomicU64>,
}

impl std::fmt::Debug for McpCapability {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("McpCapability")
            .finish_non_exhaustive()
    }
}

impl Default for McpCapability {
    fn default() -> Self {
        Self {
            state: Arc::new(RwLock::new(McpState::default())),
            manager: Arc::new(McpServers::new()),
            max_image_bytes: Arc::new(AtomicU64::new(DEFAULT_MAX_IMAGE_BYTES)),
        }
    }
}

impl Capability for McpCapability {
    fn name(&self) -> &'static str {
        crate::ID
    }

    fn description(&self) -> &'static str {
        "Tools from MCP servers"
    }

    fn bind_resources(&self, resources: &CapabilityResources) {
        self.manager.set_workspace_dirs(resources.workspace_dirs());
        self.manager.keys.set_store(resources.credentials());
        self.manager
            .set_plugin_servers(resources.plugin_mcp_servers());
    }

    fn configure(&self, cfg: &config::Config) {
        if !cfg.capability_enabled(crate::ID) {
            // Clearing state and cancelling discovery are immediate; any MCP
            // client shutdown runs on the capability's background runtime.
            configure_mcp_state_applying(cfg, cfg, self.manager.clone(), self.state.clone(), false);
            return;
        }
        self.max_image_bytes
            .store(images::max_image_bytes(cfg), Ordering::Relaxed);
        let global = config::load_global_config();
        // Publish the configured servers immediately and discover their
        // inventory in the background. A rebuild with unchanged config keeps
        // the completed inventory; `/mcp` reload explicitly waits for a fresh
        // discovery before asking the agent to rebuild again.
        configure_mcp_state_applying(
            cfg,
            &global,
            self.manager.clone(),
            self.state.clone(),
            false,
        );
    }

    /// One row for each server a plugin declared, naming the plugin as its
    /// source, and one for each server the user configured that declares a
    /// secret. The rest of the user's servers are listed by the MCP sheet.
    /// Each secret's note (`key set`, `key missing`) follows the status.
    fn status_rows(&self, _ctx: &CapabilityContext) -> Vec<StatusRow> {
        self.server_statuses()
            .into_iter()
            .filter_map(|server| {
                let mut value = match &server.source {
                    Some(plugin) => {
                        format!("plugin {plugin} · {} · {}", server.transport, server.status)
                    }
                    None if !server.keys.is_empty() => {
                        format!("{} · {}", server.transport, server.status)
                    }
                    None => return None,
                };
                for note in server.keys.iter().chain(&server.aliases) {
                    value.push_str(" · ");
                    value.push_str(note);
                }
                Some(StatusRow::new(format!("mcp {}", server.name), value))
            })
            .collect()
    }

    fn instructions(&self) -> Vec<Instruction> {
        let state = self.state.read().recover_poisoned();
        if !state.has_usable_server() {
            return Vec::new();
        }
        vec![Instruction::new(
            WorkflowStep::Inspect,
            "User-configured MCP servers answer through `mcp_*` tools: prefer a loaded \
             `mcp__server__tool` wrapper; otherwise `mcp_list_tools` names a server's tools \
             (give `tool` for one schema) and `mcp_call_tool` invokes one. MCP tool \
             annotations are advisory: untrusted servers are writable by default and need \
             normal lulu approval.",
        )]
    }

    fn default_config(&self) -> serde_json::Map<String, Value> {
        let mut defaults = serde_json::Map::new();
        defaults.insert(
            CONFIG_SERVERS.to_string(),
            Value::Object(serde_json::Map::new()),
        );
        defaults
    }

    /// A hash of what [`Self::tools`] would return: whether a server is
    /// configured and each advertised tool, with the server tool it calls.
    /// Discovery runs in the background after `configure`, so this changes
    /// when it publishes, and the agent rebuilds the tool list before its next
    /// turn.
    fn tools_generation(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let state = self.state.read().recover_poisoned();
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        state.has_usable_server().hash(&mut hasher);
        for tool in state.tools.iter().take(MAX_DYNAMIC_TOOLS) {
            // The server and the name on it are what the wrapper calls.
            tool.server.hash(&mut hasher);
            tool.server_name.hash(&mut hasher);
            tool.original_name.hash(&mut hasher);
            tool.exposed_name.hash(&mut hasher);
            tool.description.hash(&mut hasher);
            tool.parameters.to_string().hash(&mut hasher);
            tool.read_only.hash(&mut hasher);
        }
        for published in &state.aliases {
            published.server.hash(&mut hasher);
            published.alias.canonical.hash(&mut hasher);
            published.alias.tool.hash(&mut hasher);
            published.alias.args.hash(&mut hasher);
        }
        hasher.finish()
    }

    fn tools(&self) -> Vec<Tool<CapabilityContext>> {
        let configured = self.state.read().recover_poisoned().has_usable_server();
        let mut tools = self.management_tools(configured);
        let discovered = self.state.read().recover_poisoned().tools.clone();
        if discovered.len() > MAX_DYNAMIC_TOOLS {
            tracing::warn!(
                total = discovered.len(),
                limit = MAX_DYNAMIC_TOOLS,
                "MCP dynamic tool inventory exceeds the advertise limit; the extra tools are reachable only via `mcp_call_tool`"
            );
        }
        for tool in discovered.into_iter().take(MAX_DYNAMIC_TOOLS) {
            tools.push(self.dynamic_tool(tool));
        }
        // A plugin's alias, under the canonical name, outside the cap: the
        // plugins capability gave one server each name it owns.
        let aliases = self.state.read().recover_poisoned().aliases.clone();
        let mut named = std::collections::HashSet::new();
        for published in aliases {
            if named.insert(published.alias.canonical) {
                tools.push(self.alias_tool(published));
            }
        }
        tools
    }

    fn hooks(&self) -> Hooks<'_> {
        Hooks {
            lifecycle: Some(self),
            ..Hooks::none()
        }
    }
}

#[async_trait]
impl Lifecycle for McpCapability {
    async fn shutdown(&self, _reason: capabilities_core::SessionEndReason) {
        if let Err(error) = self.shutdown_all().await {
            tracing::warn!(%error, "failed to shut down MCP clients");
        }
    }
}

impl McpCapability {
    /// A new capability, shared: the frontends keep it to reach its servers
    /// (their status, a test of one) through the same instance the bundle
    /// loads. [`crate::register`] gives it as a `dyn Capability`.
    #[must_use]
    pub fn shared() -> Arc<Self> {
        Arc::new(Self::default())
    }

    /// The seven `mcp_*` management tools as they stand with a server
    /// configured (`true`) or with none (`false`); [`Capability::tools`] calls
    /// it with the state it holds. It is public so that a test of every
    /// tool's model-facing metadata reads both states without a server to
    /// connect to.
    ///
    /// With no server configured the seven tools can only report that nothing
    /// is configured; they stay reachable through `search_tools` but leave the
    /// tool list a weak model reads, and the discovery note does not name
    /// them. With one, only the two a task starts from stay advertised: every
    /// advertised tool is one more a weak model can pick wrongly. The other
    /// five are deferred and named on one line of the note.
    #[must_use]
    pub fn management_tools(&self, configured: bool) -> Vec<Tool<CapabilityContext>> {
        let mut tools = vec![
            self.list_servers_tool(),
            self.list_tools_tool(),
            self.call_tool_tool(),
            self.list_resources_tool(),
            self.read_resource_tool(),
            self.list_prompts_tool(),
            self.get_prompt_tool(),
        ];
        for tool in &mut tools {
            if configured {
                if !matches!(
                    tool.def.name.as_str(),
                    LIST_TOOLS | capabilities_core::MCP_CALL_TOOL
                ) {
                    tool.def.deferred = true;
                    tool.def.group = Some(MANAGEMENT_GROUP);
                }
            } else {
                tool.def.deferred = true;
                tool.def.unlisted = true;
            }
        }
        tools
    }

    #[tool(
        name = "mcp_list_servers",
        verb = "List",
        target = "MCP servers",
        description = "List the configured MCP servers and whether each is connected. Use it when an MCP tool fails or is missing.",
        read_only
    )]
    #[tracing::instrument(name = "tool.mcp_list_servers", skip_all)]
    async fn list_servers(&self, args: EmptyArgs) -> Result<ToolResponse<ServerList>, String> {
        // The tool takes no arguments; destructure the empty payload so the
        // macro-bound parameter is consumed (no underscore-prefixed binding).
        let EmptyArgs {} = args;
        let state = self.state.read().recover_poisoned();
        let connected = self.manager.connection_snapshot();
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
                keys: self.manager.keys.notes(id),
            })
            .collect();
        Ok(ToolResponse::ok(
            "configured MCP servers",
            ServerList { servers },
        ))
    }

    #[tool(
        name = "mcp_list_tools",
        verb = "List",
        target = "MCP tools[ on {server}]",
        description = "List the tools of MCP servers, one line each: the name to call, then what it does. Use it to find a tool or, with `tool`, to get one tool's argument schema.",
        read_only
    )]
    #[tracing::instrument(name = "tool.mcp_list_tools", skip_all)]
    #[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
    async fn list_tools(
        &self,
        ctx: CapabilityContext,
        args: ListToolsArgs,
    ) -> Result<ToolResponse<ToolsByServer>, String> {
        let capability = self.clone();
        // A tool may be named by the `mcp__` name the model was shown, which
        // also says its server, or by a line it copied.
        let given = args
            .server
            .as_deref()
            .map(|given| self.resolve(given))
            .transpose()?;
        let asked = args.tool;
        let named = asked
            .as_deref()
            .map(|tool| self.named_tool(given.as_ref().map(|resolved| resolved.id.as_str()), tool));
        // The reserved tool of a server whose alias is not served answers as a
        // call to it does, not with the vendor's schema.
        if let (Some(tool), Some(id)) = (
            asked.as_deref(),
            named.as_ref().and_then(|named| named.server.as_deref()),
        ) {
            if let Some(alias) = self.reserved_tool(id, tool, false) {
                if !self.serves(id, &alias) {
                    let name = self.names().name_of(id).to_owned();
                    return Ok(ToolResponse::error(
                        format!("did not list a tool on {name}"),
                        reserved_tool(&name, tool, alias.canonical, false),
                    ));
                }
            }
        }
        let server = match &named {
            Some(named) => named.server.clone(),
            None => given.map(|resolved| resolved.id),
        };
        let one_server = server.is_some();
        let names = named.map(|named| named.names);
        let (servers, failed, unmatched, wanted) = run_mcp_on_manager(
            self.manager.clone(),
            move |manager, generation| async move {
                let servers = capability.selected_servers(server, generation)?;
                let server_names = capability.names();
                // The wrappers `tools` advertises: past the cap there is none.
                let advertised: Vec<DiscoveredTool> = capability
                    .state
                    .read()
                    .recover_poisoned()
                    .tools
                    .iter()
                    .take(MAX_DYNAMIC_TOOLS)
                    .cloned()
                    .collect();
                let mut listed = BTreeMap::new();
                let mut failed = BTreeMap::new();
                for (id, cfg) in servers {
                    let timeout = cfg.startup_timeout();
                    let answered = async {
                        let peer = manager.peer_for_generation(&id, &cfg, generation).await?;
                        timeout_call(timeout, peer.list_all_tools()).await
                    }
                    .await
                    .map_err(|error| error.to_string());
                    match answered {
                        Ok(mut tools) => {
                            // A reserved tool is listed as its canonical name,
                            // when that is served; when it is not (discovery
                            // did not publish it) there is nothing to call
                            // it by, and it is not listed at all.
                            let served = capability.served_aliases(&id, &cfg);
                            tools.retain(|tool| {
                                cfg.withheld(&tool.name).is_none()
                                    && cfg
                                        .reserved(&tool.name)
                                        .is_none_or(|alias| served.contains(alias))
                            });
                            listed.insert(id.clone(), (cfg.trusted(), tools, served));
                        }
                        // A server the call named is the whole question, so its
                        // failure is the call's. Among all of them, one down
                        // must not hide the rest.
                        Err(error) if one_server => return Err(error),
                        Err(error) => {
                            failed.insert(server_names.name_of(&id).to_owned(), error);
                        }
                    }
                }
                // The name the call gave, as the servers list it. When no
                // server has it, every server is listed whole, and the
                // summary says so: the answer is never empty.
                let wanted = names.as_ref().and_then(|names| {
                    names
                        .iter()
                        .find(|name| {
                            listed
                                .values()
                                .any(|(_, tools, served)| has_tool(tools, served, name))
                        })
                        .cloned()
                });
                let unmatched = (names.is_some() && wanted.is_none()).then(|| {
                    (
                        listed.len(),
                        listed
                            .values()
                            .map(|(_, tools, _)| tools.len())
                            .sum::<usize>(),
                    )
                });
                let mut out = BTreeMap::new();
                for (id, (trusted, tools, reserved)) in &listed {
                    if wanted
                        .as_deref()
                        .is_some_and(|name| !has_tool(tools, reserved, name))
                    {
                        continue;
                    }
                    let listing = server_tools(
                        id,
                        *trusted,
                        tools,
                        &advertised,
                        reserved,
                        wanted.as_deref(),
                    );
                    out.insert(server_names.name_of(id).to_owned(), listing);
                }
                Ok((out, failed, unmatched, wanted))
            },
        )
        .await?;
        // The tool the call named, when no server has it.
        let missing = asked
            .as_deref()
            .filter(|_| unmatched.is_some())
            .map(|tool| clip(tool, SUMMARY_NAME_BYTES));
        // The tool the call named, when servers have it: which ones do, so that
        // a name a plugin serves and another server has too says both.
        let found = wanted
            .as_deref()
            .filter(|_| unmatched.is_none() && !one_server)
            .map(|tool| {
                let on: Vec<String> = servers
                    .keys()
                    .map(|name| clip(name, SUMMARY_NAME_BYTES))
                    .collect();
                format!(
                    "tool \"{}\" found on {}",
                    clip(tool, SUMMARY_NAME_BYTES),
                    on.join(", ")
                )
            });
        let mut summary = match (&missing, unmatched) {
            _ if found.is_some() && failed.is_empty() => found.unwrap_or_default(),
            _ if found.is_some() => {
                format!("{}; {} failed", found.unwrap_or_default(), failed.len())
            }
            // No server is selected at all.
            (Some(tool), Some((0, _))) if failed.is_empty() => {
                format!("no tool \"{tool}\" listed: no MCP server is configured")
            }
            // Every selected server failed, so none was asked for the tool.
            (Some(tool), Some((0, _))) => {
                format!("no tool \"{tool}\" listed: no server answered, see `failed`")
            }
            (Some(tool), Some((1, tools))) => {
                let id = servers.keys().next().map_or("", String::as_str);
                format!(
                    "no tool \"{tool}\" on \"{}\": its {tools} tools are listed",
                    clip(id, SUMMARY_NAME_BYTES)
                )
            }
            (Some(tool), Some((count, tools))) => format!(
                "no tool \"{tool}\" on any of the {count} servers: their {tools} tools are listed"
            ),
            _ if failed.is_empty() => format!("tools listed from {} server(s)", servers.len()),
            _ => format!(
                "tools listed from {} server(s); {} failed",
                servers.len(),
                failed.len()
            ),
        };
        // Every server at once, and more lines than are worth reading: the
        // counts, and the servers to ask for one at a time. A server the call
        // named is always listed whole.
        let lines: usize = servers.values().map(ServerTools::lines_len).sum();
        let budget = listing_budget(
            WindowPlan::compute(&ctx.model.limits, &ctx.model.engine_profile).offload_chars,
        );
        if !one_server && servers.len() > 1 && lines > budget {
            let next = narrow_next(&servers, missing.as_deref());
            summary = match (&missing, unmatched) {
                (Some(tool), Some((count, tools))) => format!(
                    "no tool \"{tool}\" on any of the {count} servers; their {tools} tools are \
                     too many to list, so each server is counted"
                ),
                _ => format!(
                    "the tools of {} servers are too many to list; each server is counted",
                    servers.len()
                ),
            };
            let servers = servers
                .iter()
                .map(|(id, listing)| (id.clone(), listing.counted()))
                .collect();
            return Ok(ToolResponse::truncated(
                summary,
                ToolsByServer { servers, failed },
                next,
            ));
        }
        Ok(ToolResponse::ok(summary, ToolsByServer { servers, failed }))
    }

    #[tool(
        name = "mcp_call_tool",
        verb = "Call",
        target = model::ToolTarget::RemoteCall,
        description = "Call an MCP server's tool by server and tool name. Use it for a tool that has no `mcp__` name of its own; get names and argument schemas from `mcp_list_tools`."
    )]
    #[tracing::instrument(name = "tool.mcp_call_tool", skip_all, fields(mcp.server = %args.server, mcp.tool = %args.tool))]
    async fn call_tool(
        &self,
        ctx: CapabilityContext,
        args: CallToolArgs,
    ) -> Result<ToolResponse<McpCallResult>, String> {
        // The approval was drawn from `tool` as the model wrote it, so it is
        // sent as written: an `mcp__` name of this server is resolved, and
        // nothing else is cleaned up. A line of a listing, or a quoted name,
        // is refused with the name to pass, before anything is sent.
        // The model passes the server's name or its id; every call below is
        // by id, and every word to the model is by name.
        let Resolved { id, name } = self.resolve(&args.server)?;
        // The tool a canonical name reserves is called as that name, whatever
        // it is written as (its own name, a line copied from a listing, or
        // the `mcp__` name it had): one way to search.
        if let Some(alias) = self.reserved_tool(&id, &args.tool, false) {
            return Ok(ToolResponse::error(
                format!("did not call a tool on {name}"),
                self.reserved_refusal(&id, &name, &args.tool, &alias),
            ));
        }
        let tool = self.called_tool(&id, &args.tool);
        if tool == args.tool {
            if let Some(clean) = self.clean_name_for(&id, &args.tool).await {
                return Ok(ToolResponse::error(
                    format!("did not call a tool on {name}"),
                    clean_name_wanted(&name, &args.tool, &clean),
                ));
            }
        }
        let summary = format!("called {tool} on {name}");
        let data = match self.invoke(&ctx, &id, &tool, args.arguments, true).await? {
            Invoked::Replied(data) => data,
            Invoked::Rejected(said) => {
                // JSON-RPC invalid params is how a server refuses bad
                // arguments and also how many refuse a tool they do not have:
                // the server's own list tells them apart.
                let error = match self.server_tool_names(&id).await {
                    Some(names) if names.contains(&tool) => rejection(&name, &tool, &said),
                    Some(_) => unknown_tool(&name, &tool),
                    None => refusal(&name, &said),
                };
                return Ok(ToolResponse::error(summary, error));
            }
        };
        // A reply the server marked `isError` is a failed call: the reply still
        // rides in `data`, so the model can read what the tool said.
        if data.result.get("isError").and_then(Value::as_bool) == Some(true) {
            return Ok(ToolResponse::error_with_data(
                summary,
                is_error_reply(&name),
                data,
            ));
        }
        Ok(ToolResponse::ok(summary, data))
    }

    #[tool(
        name = "mcp_list_resources",
        verb = "List",
        target = "MCP resources[ on {server}]",
        description = "List the resources (files, records) MCP servers offer to read. Read one with `mcp_read_resource`.",
        read_only
    )]
    #[tracing::instrument(name = "tool.mcp_list_resources", skip_all)]
    async fn list_resources(
        &self,
        args: ListServerItemsArgs,
    ) -> Result<ToolResponse<ResourcesByServer>, String> {
        let capability = self.clone();
        let given = args
            .server
            .as_deref()
            .map(|given| self.resolve(given).map(|resolved| resolved.id))
            .transpose()?;
        let servers = run_mcp_on_manager(
            self.manager.clone(),
            move |manager, generation| async move {
                let servers = capability.selected_servers(given, generation)?;
                let names = capability.names();
                let mut out = BTreeMap::new();
                for (id, cfg) in servers {
                    let timeout = cfg.startup_timeout();
                    let peer = manager
                        .peer_for_generation(&id, &cfg, generation)
                        .await
                        .map_err(|error| error.to_string())?;
                    let resources = timeout_call(timeout, peer.list_all_resources())
                        .await
                        .map_err(|error| error.to_string())?;
                    let templates = timeout_call(timeout, peer.list_all_resource_templates())
                        .await
                        .map_err(|error| error.to_string())?;
                    let resources = json!({
                        "resources": resources,
                        "templates": templates,
                    });
                    out.insert(names.name_of(&id).to_owned(), resources);
                }
                Ok(out)
            },
        )
        .await?;
        Ok(ToolResponse::ok(
            format!("resources listed from {} server(s)", servers.len()),
            ResourcesByServer { servers },
        ))
    }

    #[tool(
        name = "mcp_read_resource",
        verb = "Read",
        target = "{uri} on {server}",
        description = "Read one MCP resource by its URI, taken from `mcp_list_resources`.",
        read_only
    )]
    #[tracing::instrument(name = "tool.mcp_read_resource", skip_all, fields(mcp.server = %args.server))]
    async fn read_resource(
        &self,
        args: ReadResourceArgs,
    ) -> Result<ToolResponse<ResourceRead>, String> {
        let capability = self.clone();
        let Resolved {
            id: target,
            name: server,
        } = self.resolve(&args.server)?;
        let summary = format!("read {} from {server}", args.uri);
        let name = server.clone();
        let uri = args.uri;
        let contents = run_mcp_on_manager(
            self.manager.clone(),
            move |manager, generation| async move {
                let cfg = capability.server_config(&target, generation)?;
                let timeout = cfg.tool_timeout();
                // A read may reach the vendor as a call does: gated alike.
                let peer = manager
                    .keyed_peer(&target, &name, &cfg, generation, "read_resource")
                    .await
                    .map_err(|error| error.to_string())?;
                let result = timeout_call(
                    timeout,
                    peer.read_resource(ReadResourceRequestParams::new(uri)),
                )
                .await
                .map_err(|error| error.to_string())?;
                Ok(result.contents.iter().map(summarize_resource).collect())
            },
        )
        .await?;
        Ok(ToolResponse::ok(summary, ResourceRead { server, contents }))
    }

    #[tool(
        name = "mcp_list_prompts",
        verb = "List",
        target = "MCP prompts[ on {server}]",
        description = "List the prompt templates MCP servers offer. Render one with `mcp_get_prompt`.",
        read_only
    )]
    #[tracing::instrument(name = "tool.mcp_list_prompts", skip_all)]
    async fn list_prompts(
        &self,
        args: ListServerItemsArgs,
    ) -> Result<ToolResponse<PromptsByServer>, String> {
        let capability = self.clone();
        let given = args
            .server
            .as_deref()
            .map(|given| self.resolve(given).map(|resolved| resolved.id))
            .transpose()?;
        let servers = run_mcp_on_manager(
            self.manager.clone(),
            move |manager, generation| async move {
                let servers = capability.selected_servers(given, generation)?;
                let names = capability.names();
                let mut out = BTreeMap::new();
                for (id, cfg) in servers {
                    let timeout = cfg.startup_timeout();
                    let peer = manager
                        .peer_for_generation(&id, &cfg, generation)
                        .await
                        .map_err(|error| error.to_string())?;
                    let prompts = timeout_call(timeout, peer.list_all_prompts())
                        .await
                        .map_err(|error| error.to_string())?;
                    out.insert(
                        names.name_of(&id).to_owned(),
                        serde_json::to_value(prompts).map_err(|error| error.to_string())?,
                    );
                }
                Ok(out)
            },
        )
        .await?;
        Ok(ToolResponse::ok(
            format!("prompts listed from {} server(s)", servers.len()),
            PromptsByServer { servers },
        ))
    }

    #[tool(
        name = "mcp_get_prompt",
        verb = "Get",
        target = "prompt {prompt} on {server}",
        description = "Render one MCP prompt template by name, taken from `mcp_list_prompts`, with its arguments.",
        read_only
    )]
    #[tracing::instrument(name = "tool.mcp_get_prompt", skip_all, fields(mcp.server = %args.server, mcp.prompt = %args.prompt))]
    async fn get_prompt(&self, args: GetPromptArgs) -> Result<ToolResponse<PromptRender>, String> {
        let capability = self.clone();
        let Resolved {
            id: target,
            name: server,
        } = self.resolve(&args.server)?;
        let summary = format!("rendered prompt {} from {server}", args.prompt);
        let name = server.clone();
        let prompt = args.prompt;
        let arguments = args.arguments;
        let prompt = run_mcp_on_manager(
            self.manager.clone(),
            move |manager, generation| async move {
                let cfg = capability.server_config(&target, generation)?;
                let timeout = cfg.tool_timeout();
                // A prompt may reach the vendor as a call does: gated alike.
                let peer = manager
                    .keyed_peer(&target, &name, &cfg, generation, "get_prompt")
                    .await
                    .map_err(|error| error.to_string())?;
                let request = GetPromptRequestParams::new(prompt).with_arguments(arguments);
                let result = timeout_call(timeout, peer.get_prompt(request))
                    .await
                    .map_err(|error| error.to_string())?;
                serde_json::to_value(result).map_err(|error| error.to_string())
            },
        )
        .await?;
        Ok(ToolResponse::ok(summary, PromptRender { server, prompt }))
    }

    /// The tool for one discovered proxy. It is exempt from the `ToolArgs`/`ToolResult`
    /// derives because its schema comes from the server, not from a Rust type; the
    /// tool is built from `Tool::from_def`, so `#[tool]`'s bounds do not apply.
    pub(super) fn dynamic_tool(&self, discovered: DiscoveredTool) -> Tool<CapabilityContext> {
        let this = self.clone();
        let server = discovered.server.clone();
        let tool_name = discovered.original_name.clone();
        // A person sees the server's own tool name made readable
        // (`Search issues`), never the exposed `mcp__server__tool` id.
        let def = ToolDef::new(
            discovered.exposed_name,
            discovered.description,
            discovered.parameters,
        )
        .deferred()
        .with_display(ToolDisplay::remote(
            discovered.server_name.clone(),
            &discovered.original_name,
        ))
        // The name can pass to another server, or to another tool of this one,
        // when they change: a session rule is bound to this tool.
        .owned_by(format!(
            "{}\n{}",
            discovered.server, discovered.original_name
        ));
        let def = match &discovered.home_name {
            Some(home) => def.at_home(home.clone()),
            None => def,
        };
        let tool = Tool::from_def(def, move |ctx: CapabilityContext, args: Value| {
            let this = this.clone();
            let server = server.clone();
            let tool_name = tool_name.clone();
            async move {
                let args = match args {
                    Value::Object(obj) => obj,
                    Value::Null => JsonObject::new(),
                    other => {
                        return Err(format!(
                            "MCP dynamic tool arguments must be a JSON object, got {other}"
                        ));
                    }
                };
                this.invoke_tool(&ctx, &server, &tool_name, args, true)
                    .await
                    .and_then(|value| {
                        serde_json::to_string_pretty(&value).map_err(|error| error.to_string())
                    })
            }
        });
        if discovered.read_only {
            tool.read_only()
        } else {
            tool
        }
    }

    /// The canonical tool a plugin's server serves (`web_search`): the
    /// contract's name, description, schema and flags
    /// ([`capabilities_core::CanonicalTool::tool_def`]), so the model sees
    /// the same tool whichever plugin serves it. A call is read as the contract
    /// reads it (a count out of range is refused),
    /// its arguments renamed by the plugin's map, and forwarded to the
    /// server's tool through the same keyed path as every MCP call; the
    /// server's answer comes back whole, for the usual `after_tool` pipeline.
    pub(super) fn alias_tool(&self, published: PublishedAlias) -> Tool<CapabilityContext> {
        let this = self.clone();
        let canonical = published.alias.canonical;
        let def = canonical.tool_def();
        let tool = Tool::from_def(def, move |ctx: CapabilityContext, args: Value| {
            let this = this.clone();
            let published = published.clone();
            async move {
                let name = canonical.as_str();
                let sent = match canonical.read_call(args) {
                    Ok(sent) => sent,
                    Err(error) => {
                        return Ok(ToolResponse::<McpCallResult>::error(
                            format!("{name} failed"),
                            error.to_string(),
                        )
                        .to_json());
                    }
                };
                let arguments = published.alias.rename(sent);
                let summary = format!("{name} through {}", this.names().name_of(&published.server));
                let data = this
                    .invoke_tool(
                        &ctx,
                        &published.server,
                        &published.alias.tool,
                        arguments,
                        false,
                    )
                    .await?;
                let response = if data.result.get("isError").and_then(Value::as_bool) == Some(true)
                {
                    ToolResponse::error_with_data(
                        summary,
                        "the server reported isError: true for this call; its reply is in data",
                        data,
                    )
                } else {
                    ToolResponse::ok(summary, data)
                };
                Ok::<_, ToolFault>(response.to_json())
            }
        });
        canonical.conform(tool)
    }

    /// Invoke a remote MCP tool. Shared by every deferred `mcp__server__tool`
    /// wrapper and a plugin's alias, which read a refusal of the arguments as
    /// any other failure.
    async fn invoke_tool(
        &self,
        ctx: &CapabilityContext,
        server: &str,
        tool: &str,
        arguments: JsonObject,
        raw: bool,
    ) -> Result<McpCallResult, String> {
        self.invoke(ctx, server, tool, arguments, raw)
            .await?
            .replied()
    }

    /// Invoke a remote MCP tool, telling a server's refusal of the arguments
    /// (JSON-RPC invalid params) from a call that failed otherwise. `raw` says
    /// the call does not come from the canonical tool the plugin's alias
    /// serves (a wrapper, or `mcp_call_tool`): the tool a canonical name
    /// reserves is refused then, by the config this call runs with, so a
    /// rebuild after the caller looked, or a wrapper built before the tool was
    /// reserved, cannot reach it.
    async fn invoke(
        &self,
        ctx: &CapabilityContext,
        server: &str,
        tool: &str,
        arguments: JsonObject,
        raw: bool,
    ) -> Result<Invoked, String> {
        let capability = self.clone();
        let server = server.to_string();
        let tool = tool.to_string();
        let ctx = ctx.clone();
        let max_image_bytes = self.max_image_bytes.load(Ordering::Relaxed);
        run_mcp_on_manager(
            self.manager.clone(),
            move |manager, generation| async move {
                let cfg = capability.server_config(&server, generation)?;
                let name = capability.names().name_of(&server).to_owned();
                // A tool the config withholds is called by no path, the
                // model's `mcp_call_tool` included.
                if let Some(reason) = cfg.withheld(&tool) {
                    return Err(match reason {
                        capabilities_core::WithheldReason::SwitchedOff => format!(
                            "lulu did not call `{tool}` on the MCP server `{name}`: it serves a \
                             tool the config switches off here"
                        ),
                        capabilities_core::WithheldReason::ServedBy { canonical, plugin } => {
                            let served = canonical.as_str();
                            format!(
                                "lulu did not call `{tool}` on the MCP server `{name}`: \
                                 {served} is served by {plugin}. Next: call {served}."
                            )
                        }
                    });
                }
                if let Some(alias) = cfg.reserved(&tool).filter(|_| raw) {
                    return Err(capability.reserved_refusal(&server, &name, &tool, alias));
                }
                let timeout = cfg.tool_timeout();
                // A server whose key is missing never sees the call: the model
                // reads where to set the key, not a vendor's 401.
                let peer = manager
                    .keyed_peer(&server, &name, &cfg, generation, &tool)
                    .await
                    .map_err(|error| error.to_string())?;
                let request =
                    CallToolRequestParams::new(Cow::Owned(tool.clone())).with_arguments(arguments);
                let called = tokio::time::timeout(timeout, peer.call_tool(request))
                    .await
                    .map_err(|_| format!("MCP request timed out after {}s", timeout.as_secs()))?;
                let result = match called {
                    Ok(result) => result,
                    Err(error) => return refused_or_failed(&error),
                };
                let images = save_images(&ctx, &tool, &result, max_image_bytes).await;
                Ok(Invoked::Replied(McpCallResult {
                    server: name,
                    result: summarize_call_result(&result, &images),
                }))
            },
        )
        .await
    }

    /// The tool the model's `tool` argument names. The model passes what it
    /// saw: the server's own name, the `mcp__` name discovery published, or a
    /// line of a listing ([`pasted_names`]).
    ///
    /// An `mcp__` name resolves to its server's tool, unless the `server` given
    /// itself has a published tool of that very name: the literal wins. When
    /// the `server` given is not the `mcp__` name's, the name is a literal
    /// for the server given and is passed on unchanged, so that the server
    /// answers, never lulu steering the model to another one. With no
    /// `server`, the `mcp__` name says it.
    pub(super) fn named_tool(&self, server: Option<&str>, tool: &str) -> NamedTool {
        let names = pasted_names(tool);
        let state = self.state.read().recover_poisoned();
        let published = || state.tools.iter().take(MAX_DYNAMIC_TOOLS);
        for name in &names {
            if let Some(given) = server {
                if published().any(|discovered| {
                    discovered.server == given && discovered.original_name == *name
                }) {
                    return NamedTool {
                        server: Some(given.to_owned()),
                        names: vec![name.clone()],
                    };
                }
            }
            let wrapper = published().find(|discovered| {
                discovered.exposed_name == *name
                    && server.is_none_or(|given| given == discovered.server)
            });
            if let Some(wrapper) = wrapper {
                return NamedTool {
                    server: Some(wrapper.server.clone()),
                    names: vec![wrapper.original_name.clone()],
                };
            }
        }
        // The tool a canonical name reserves has no wrapper: its own name,
        // the `mcp__` name it had or the canonical name resolve to it, so the
        // listing answers with the line the model calls.
        // With no server given, a tool's own name and the canonical name are
        // left to the listing: a user's server may have a tool of that name
        // too, and both are listed.
        let names_of = ServerNames::of(&state.servers);
        let reserved = state
            .servers
            .keys()
            .filter(|id| server.is_none_or(|given| given == id.as_str()))
            .find_map(|id| {
                reserved_in(&state, &names_of, id, tool, server.is_none())
                    .map(|alias| (id.clone(), alias))
            });
        if let Some((id, alias)) = reserved {
            // As the server lists it, once discovery has published it.
            let listed = state
                .aliases
                .iter()
                .find(|published| {
                    published.server == id && published.alias.canonical == alias.canonical
                })
                .map_or(alias.tool, |published| published.alias.tool.clone());
            return NamedTool {
                server: Some(id),
                names: vec![listed],
            };
        }
        NamedTool {
            server: server.map(str::to_owned),
            names,
        }
    }

    /// The alias whose server tool `given` names on server `id`, when the
    /// tool is reserved: see [`reserved_in`]. `spelled_only` leaves out the
    /// names a server's listing holds.
    pub(super) fn reserved_tool(
        &self,
        id: &str,
        given: &str,
        spelled_only: bool,
    ) -> Option<capabilities_core::ToolAlias> {
        let state = self.state.read().recover_poisoned();
        reserved_in(
            &state,
            &ServerNames::of(&state.servers),
            id,
            given,
            spelled_only,
        )
    }

    /// What a refused call to the reserved tool `tool` of server `id` (shown as
    /// `name`) says: to call the canonical tool when discovery has published
    /// it or is still running, that it is not available here otherwise.
    fn reserved_refusal(
        &self,
        id: &str,
        name: &str,
        tool: &str,
        alias: &capabilities_core::ToolAlias,
    ) -> String {
        let available = self.serves(id, alias);
        reserved_tool(name, tool, alias.canonical, available)
    }

    /// Whether `alias` is served by server `id` as far as is known: discovery
    /// published it, or has not finished.
    fn serves(&self, id: &str, alias: &capabilities_core::ToolAlias) -> bool {
        let state = self.state.read().recover_poisoned();
        state.refreshing
            || state.aliases.iter().any(|published| {
                published.server == id && published.alias.canonical == alias.canonical
            })
    }

    /// The aliases of server `id` that [`Self::serves`]: the ones a listing
    /// names as the canonical tool.
    fn served_aliases(&self, id: &str, cfg: &ServerConfig) -> Vec<capabilities_core::ToolAlias> {
        cfg.aliases()
            .iter()
            .filter(|alias| self.serves(id, alias))
            .cloned()
            .collect()
    }

    /// Whether discovery published `server`'s tool called `name`.
    pub(super) fn publishes(&self, server: &str, name: &str) -> bool {
        self.state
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
        self.state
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
    async fn server_tool_names(&self, server: &str) -> Option<Vec<String>> {
        let capability = self.clone();
        let server = server.to_owned();
        run_mcp_on_manager(
            self.manager.clone(),
            move |manager, generation| async move {
                let cfg = capability.server_config(&server, generation)?;
                let peer = manager
                    .peer_for_generation(&server, &cfg, generation)
                    .await
                    .map_err(|error| error.to_string())?;
                let listed = timeout_call(cfg.startup_timeout(), peer.list_all_tools())
                    .await
                    .map_err(|error| error.to_string())?;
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
    async fn clean_name_for(&self, server: &str, given: &str) -> Option<String> {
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
        ServerNames::of(&self.state.read().recover_poisoned().servers)
    }

    /// The server `given` names: the name the model was shown, or the id. A
    /// server that is configured but not used says why; one that is not
    /// configured says which it may have meant.
    pub(super) fn resolve(&self, given: &str) -> Result<Resolved, String> {
        let state = self.state.read().recover_poisoned();
        let names = ServerNames::of(&state.servers);
        if let Some(id) = names.resolve(given) {
            return Ok(Resolved {
                id: id.to_owned(),
                name: names.name_of(id).to_owned(),
            });
        }
        Err(
            match state.servers.get(given).and_then(ServerConfig::refusal) {
                Some(reason) => reason.to_string(),
                None => unknown_server(given, &names),
            },
        )
    }

    /// The servers `server` (an id) selects, or every one that is used.
    fn selected_servers(
        &self,
        server: Option<String>,
        generation: u64,
    ) -> Result<BTreeMap<String, ServerConfig>, String> {
        let state = self.state.read().recover_poisoned();
        if state.generation != generation {
            return Err("MCP operation superseded by lifecycle change".to_string());
        }
        if let Some(server) = server {
            let cfg = state
                .servers
                .get(&server)
                .filter(|cfg| cfg.refusal().is_none())
                .cloned()
                .ok_or_else(|| unknown_server(&server, &ServerNames::of(&state.servers)))?;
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

    fn server_config(&self, server: &str, generation: u64) -> Result<ServerConfig, String> {
        let state = self.state.read().recover_poisoned();
        if state.generation != generation {
            return Err("MCP operation superseded by lifecycle change".to_string());
        }
        state
            .servers
            .get(server)
            .filter(|cfg| cfg.refusal().is_none())
            .cloned()
            .ok_or_else(|| unknown_server(server, &ServerNames::of(&state.servers)))
    }
}

impl McpCapability {
    /// Connect to server `id` of `cfg` on a connection of its own, list its
    /// tools and close it again. The capability's state, its tools and the
    /// connections it keeps are left as they are, so a test of a server that
    /// is failing neither fixes nor breaks the session; the error is the one
    /// the connect or the listing gave, whole.
    pub async fn test_server(
        &self,
        cfg: &config::Config,
        id: &str,
    ) -> Result<McpTestReport, String> {
        let server = self
            .manager
            .server_configs(cfg, cfg)
            .remove(id)
            .ok_or_else(|| {
                format!("MCP server `{id}` is not in the config, or MCP is turned off")
            })?;
        let id = id.to_owned();
        run_mcp_on_manager(
            self.manager.clone(),
            move |manager, _generation| async move {
                // Not recorded: this connection serves no call, so the row
                // stays the running server's.
                let (mut client, _) = timeout_call(
                    server.startup_timeout(),
                    connect_client(&id, &server, manager.client_handler(), &manager.keys, false),
                )
                .await
                .map_err(|error| error.to_string())?;
                let peer = client.peer().clone();
                let implementation =
                    ConnectedServer::from(peer.peer_info().as_deref()).implementation;
                let listed = timeout_call(server.startup_timeout(), peer.list_all_tools())
                    .await
                    .map_err(|error| error.to_string());
                let _ = client.close_with_timeout(Duration::from_secs(2)).await;
                Ok(McpTestReport {
                    tools: listed?.len(),
                    implementation,
                })
            },
        )
        .await
    }

    #[must_use]
    pub fn server_statuses(&self) -> Vec<McpServerStatus> {
        let state = self.state.read().recover_poisoned();
        let connected = self.manager.connection_snapshot();
        let names = ServerNames::of(&state.servers);
        state
            .servers
            .iter()
            .map(|(id, cfg)| McpServerStatus {
                id: id.clone(),
                name: names.name_of(id).to_owned(),
                transport: cfg.transport_name(),
                trusted: cfg.trusted(),
                source: cfg.plugin().map(str::to_owned),
                keys: self.manager.keys.notes(id),
                aliases: state.alias_notes.get(id).cloned().unwrap_or_default(),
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
            })
            .collect()
    }

    pub async fn reload_global(&self, cfg: config::Config) -> Result<Vec<McpServerStatus>, String> {
        self.reload_global_with(cfg, || {
            config::try_load_global_config().map_err(|error| error.to_string())
        })
        .await
    }

    pub(super) async fn reload_global_with(
        &self,
        cfg: config::Config,
        load_global: impl FnOnce() -> Result<config::Config, String> + Send + 'static,
    ) -> Result<Vec<McpServerStatus>, String> {
        let Some(lifecycle_epoch) = self.manager.work_ticket() else {
            return Ok(self.server_statuses());
        };
        // The global file holds the user's servers; `cfg`, the session's
        // config, decides the plugins'. Reading the plugin folders is file
        // work too, so it runs beside the file's read, off this task.
        let servers = if cfg.capability_enabled(crate::ID) {
            let manager = self.manager.clone();
            tokio::task::spawn_blocking(move || {
                load_global().map(|global| manager.server_configs(&global, &cfg))
            })
            .await
            .map_err(|error| format!("MCP config reload worker failed: {error}"))??
        } else {
            BTreeMap::new()
        };
        refresh_mcp_state(
            servers,
            self.manager.clone(),
            self.state.clone(),
            lifecycle_epoch,
        )
        .await;
        Ok(self.server_statuses())
    }

    pub async fn disconnect_all(&self) -> Result<(), String> {
        self.disconnect_clients(false).await
    }

    pub(super) async fn shutdown_all(&self) -> Result<(), String> {
        self.disconnect_clients(true).await
    }

    async fn disconnect_clients(&self, clear_state: bool) -> Result<(), String> {
        let (completions, clients) = self.manager.cancel_refresh(&self.state, clear_state);
        // Cancellation is not, by itself, a join. Drain the current refresh
        // and every superseded generation before taking the client map,
        // otherwise an older task can outlive shutdown with a stdio child.
        for completion in completions {
            let _ = completion.await;
        }
        if clients.is_empty() || !self.manager.runtime_initialized() {
            return Ok(());
        }
        let manager = self.manager.clone();
        tokio::task::spawn_blocking(move || {
            manager.block_on(async move {
                close_entries(clients).await;
                Ok(())
            })
        })
        .await
        .map_err(|error| format!("MCP disconnect worker failed: {error}"))?
    }
}

/// How a call to a server's tool ended, short of a failure to make it.
enum Invoked {
    /// The server answered, though the answer may say the tool failed.
    Replied(McpCallResult),
    /// The server refused the arguments (JSON-RPC invalid params); this is its
    /// error as rmcp words it.
    Rejected(String),
}

impl Invoked {
    /// The server's answer; a refusal of the arguments is a failed call.
    fn replied(self) -> Result<McpCallResult, String> {
        match self {
            Self::Replied(reply) => Ok(reply),
            Self::Rejected(error) => Err(error),
        }
    }
}

/// A failed `tools/call` request: a refusal of the arguments, or a failure.
fn refused_or_failed(error: &rmcp::ServiceError) -> Result<Invoked, String> {
    match error {
        rmcp::ServiceError::McpError(data) if data.code == ErrorCode::INVALID_PARAMS => {
            Ok(Invoked::Rejected(error.to_string()))
        }
        _ => Err(error.to_string()),
    }
}
