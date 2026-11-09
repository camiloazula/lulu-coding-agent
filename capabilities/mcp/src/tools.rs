use std::borrow::Cow;
use std::collections::BTreeMap;
use std::sync::atomic::Ordering;
use std::sync::{Arc, PoisonError};

use async_trait::async_trait;
use capabilities_core::{
    Capability, CapabilityContext, CapabilityResources, Instruction, StatusRow, ToolResponse,
    WorkflowStep,
};
use model::{Tool, ToolDef, ToolDisplay};
use rmcp::model::{
    CallToolRequestParams, GetPromptRequestParams, JsonObject, ReadResourceRequestParams,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::images::{self, save_images};
use super::manager::configure_mcp_state_applying;
use super::summaries::{summarize_call_result, summarize_resource};
use super::tool_listing::{server_tools, ServerTools};
use super::transport::{run_mcp_on_manager, timeout_call};
use super::{
    DiscoveredTool, McpCapability, PublishedAlias, ServerConfig, CONFIG_SERVERS, MAX_DYNAMIC_TOOLS,
    MCP_CAPABILITY,
};
use tool_macro::{tool, ToolArgs, ToolResult};

#[derive(Debug, Clone, Deserialize, ToolArgs)]
pub(crate) struct EmptyArgs {}

#[derive(Debug, Clone, Deserialize, ToolArgs)]
pub(crate) struct ListServerItemsArgs {
    #[field(description = "Optional configured MCP server id. Omit to list across every server.")]
    server: Option<String>,
}

#[derive(Debug, Clone, Deserialize, ToolArgs)]
pub(crate) struct ListToolsArgs {
    #[field(description = "Optional configured MCP server id. Omit to list across every server.")]
    server: Option<String>,
    #[field(
        description = "Optional tool name as the server reports it. Give it to get that one tool with its input schema; without it the listing has no schemas."
    )]
    tool: Option<String>,
}

#[derive(Debug, Clone, Deserialize, ToolArgs)]
pub(crate) struct CallToolArgs {
    #[field(description = "Configured MCP server id.")]
    server: String,
    #[field(description = "MCP tool name as reported by the server.")]
    tool: String,
    #[field(description = "JSON object passed as MCP tool arguments.")]
    #[serde(default)]
    arguments: JsonObject,
}

#[derive(Debug, Clone, Deserialize, ToolArgs)]
pub(crate) struct ReadResourceArgs {
    #[field(description = "Configured MCP server id.")]
    server: String,
    #[field(description = "MCP resource URI.")]
    uri: String,
}

#[derive(Debug, Clone, Deserialize, ToolArgs)]
pub(crate) struct GetPromptArgs {
    #[field(description = "Configured MCP server id.")]
    server: String,
    #[field(description = "MCP prompt name.")]
    prompt: String,
    #[field(description = "JSON object passed as MCP prompt arguments.")]
    #[serde(default)]
    arguments: JsonObject,
}

#[derive(Debug, Clone, Serialize, ToolResult)]
pub(crate) struct ServerSummary {
    #[field(description = "The server's configured id.")]
    id: String,
    #[field(description = "How the server is reached (its transport).")]
    transport: &'static str,
    #[field(description = "Whether the server is marked trusted in the configuration.")]
    trusted: bool,
    #[field(description = "Whether a client is connected to the server now.")]
    connected: bool,
    #[field(description = "The MCP protocol version the server agreed to, when connected.")]
    protocol_version: Option<String>,
    #[field(description = "The server's self-reported implementation name, when connected.")]
    implementation: Option<String>,
    #[field(description = "The server's status: `ok`, `discovering`, or `error: <detail>`.")]
    status: String,
    #[field(
        description = "The plugin that declared the server; absent for a server the user configured."
    )]
    source: Option<String>,
    #[field(
        description = "What the server's keys from the credential store are: one note each (`key set: Tavily API key`, `key missing: ...`, `no key (optional): ...`), never the key; absent when it declares none or has not started."
    )]
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    keys: Vec<String>,
}

/// The configured MCP servers, with their discovery status.
#[derive(Debug, Clone, Serialize, ToolResult)]
#[schemars(description = "The configured MCP servers, with their discovery status.")]
pub(crate) struct ServerList {
    #[field(description = "One entry per configured server.")]
    servers: Vec<ServerSummary>,
}

/// The tools each selected MCP server listed.
#[derive(Debug, Clone, Serialize, ToolResult)]
#[schemars(description = "The tools each selected MCP server listed, and the servers that failed.")]
pub(crate) struct ToolsByServer {
    #[field(description = "The tools each server that answered listed, keyed by server id.")]
    servers: BTreeMap<String, ServerTools>,
    #[field(
        description = "Why each server that did not answer failed, keyed by server id; absent when none failed."
    )]
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    failed: BTreeMap<String, String>,
}

/// The resources and resource templates each selected MCP server listed.
#[derive(Debug, Clone, Serialize, ToolResult)]
#[schemars(description = "The resources and resource templates each selected MCP server listed.")]
pub(crate) struct ResourcesByServer {
    #[field(
        description = "Each selected server's `resources` and `templates`, keyed by server id."
    )]
    servers: BTreeMap<String, Value>,
}

/// The prompt templates each selected MCP server listed.
#[derive(Debug, Clone, Serialize, ToolResult)]
#[schemars(description = "The prompt templates each selected MCP server listed.")]
pub(crate) struct PromptsByServer {
    #[field(description = "The prompt templates each selected server listed, keyed by server id.")]
    servers: BTreeMap<String, Value>,
}

/// The result of a tool call on a configured MCP server.
#[derive(Debug, Clone, Serialize, ToolResult)]
#[schemars(description = "The result of a tool call on a configured MCP server.")]
pub(crate) struct McpCallResult {
    #[field(description = "The server the call was made to.")]
    server: String,
    #[field(description = "The tool's result, summarized from the server's reply.")]
    result: Value,
}

/// The contents of a resource read from a configured MCP server.
#[derive(Debug, Clone, Serialize, ToolResult)]
#[schemars(description = "The contents of a resource read from a configured MCP server.")]
pub(crate) struct ResourceRead {
    #[field(description = "The server the resource was read from.")]
    server: String,
    #[field(description = "The resource's contents, summarized from the server's reply.")]
    contents: Vec<Value>,
}

/// A prompt template rendered by a configured MCP server.
#[derive(Debug, Clone, Serialize, ToolResult)]
#[schemars(description = "A prompt template rendered by a configured MCP server.")]
pub(crate) struct PromptRender {
    #[field(description = "The server that rendered the prompt.")]
    server: String,
    #[field(description = "The rendered prompt, as the server returned it.")]
    prompt: Value,
}

#[must_use]
pub fn register() -> Arc<McpCapability> {
    Arc::new(McpCapability::default())
}

#[async_trait]
impl Capability for McpCapability {
    fn name(&self) -> &'static str {
        MCP_CAPABILITY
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
        if !cfg.capability_enabled(MCP_CAPABILITY) {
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
                Some(StatusRow::new(format!("mcp {}", server.id), value))
            })
            .collect()
    }

    async fn shutdown(&self, _reason: capabilities_core::SessionEndReason) {
        if let Err(error) = self.shutdown_all().await {
            tracing::warn!(%error, "failed to shut down MCP clients");
        }
    }

    fn instructions(&self) -> Vec<Instruction> {
        let state = self.state.read().unwrap_or_else(PoisonError::into_inner);
        if state.servers.is_empty() {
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
        let mut m = serde_json::Map::new();
        m.insert(
            CONFIG_SERVERS.to_string(),
            Value::Object(serde_json::Map::new()),
        );
        m
    }

    /// A hash of what [`Self::tools`] would return: whether a server is
    /// configured and each advertised tool, with the server tool it calls.
    /// Discovery runs in the background after `configure`, so this changes
    /// when it publishes, and the agent rebuilds the tool list before its next
    /// turn.
    fn tools_generation(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let state = self.state.read().unwrap_or_else(PoisonError::into_inner);
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        state.servers.is_empty().hash(&mut hasher);
        for tool in state.tools.iter().take(MAX_DYNAMIC_TOOLS) {
            // The server and the name on it are what the wrapper calls.
            tool.server.hash(&mut hasher);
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
        let mut tools = vec![
            self.list_servers_tool(),
            self.list_tools_tool(),
            self.call_tool_tool(),
            self.list_resources_tool(),
            self.read_resource_tool(),
            self.list_prompts_tool(),
            self.get_prompt_tool(),
        ];
        // With no server configured the seven `mcp_*` tools can only report
        // that nothing is configured; they stay reachable through
        // `search_tools` but leave the tool list a weak model reads.
        if self
            .state
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .servers
            .is_empty()
        {
            for tool in &mut tools {
                tool.def.deferred = true;
                tool.def.unlisted = true;
            }
        }
        let discovered = self
            .state
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .tools
            .clone();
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
        let aliases = self
            .state
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .aliases
            .clone();
        let mut named = std::collections::HashSet::new();
        for published in aliases {
            if named.insert(published.alias.canonical) {
                tools.push(self.alias_tool(published));
            }
        }
        tools
    }
}

impl McpCapability {
    #[tool(
        name = "mcp_list_servers",
        verb = "List",
        target = "MCP servers",
        description = "List configured MCP servers and their current discovery status.",
        read_only
    )]
    #[tracing::instrument(name = "tool.mcp_list_servers", skip_all)]
    async fn list_servers(&self, args: EmptyArgs) -> Result<ToolResponse<ServerList>, String> {
        // The tool takes no arguments; destructure the empty payload so the
        // macro-bound parameter is consumed (no underscore-prefixed binding).
        let EmptyArgs {} = args;
        let state = self.state.read().unwrap_or_else(PoisonError::into_inner);
        let connected = self.manager.connection_snapshot();
        let servers = state
            .servers
            .iter()
            .map(|(id, server)| ServerSummary {
                id: id.clone(),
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
        description = "List the tools of configured MCP servers: each tool's name and a line about it, no schemas. Give `tool` to get one tool's input schema. A server that fails is named under `failed`; the others are still listed.",
        read_only
    )]
    #[tracing::instrument(name = "tool.mcp_list_tools", skip_all)]
    async fn list_tools(&self, args: ListToolsArgs) -> Result<ToolResponse<ToolsByServer>, String> {
        let capability = self.clone();
        let named = args.server.is_some();
        let only = args.tool;
        let (servers, failed) = run_mcp_on_manager(
            self.manager.clone(),
            move |manager, generation| async move {
                let servers = capability.selected_servers(args.server, generation)?;
                // The wrappers `tools` advertises: past the cap there is none.
                let advertised: Vec<DiscoveredTool> = capability
                    .state
                    .read()
                    .unwrap_or_else(PoisonError::into_inner)
                    .tools
                    .iter()
                    .take(MAX_DYNAMIC_TOOLS)
                    .cloned()
                    .collect();
                let mut out = BTreeMap::new();
                let mut failed = BTreeMap::new();
                for (id, cfg) in servers {
                    let timeout = cfg.startup_timeout();
                    let listed = async {
                        let peer = manager.peer_for_generation(&id, &cfg, generation).await?;
                        timeout_call(timeout, peer.list_all_tools()).await
                    }
                    .await;
                    match listed {
                        Ok(mut tools) => {
                            tools.retain(|tool| !cfg.withholds(&tool.name));
                            let listing = server_tools(
                                &id,
                                cfg.trusted(),
                                &tools,
                                &advertised,
                                only.as_deref(),
                            );
                            out.insert(id, listing);
                        }
                        // A server the call named is the whole question, so its
                        // failure is the call's. Among all of them, one down
                        // must not hide the rest.
                        Err(error) if named => return Err(error),
                        Err(error) => {
                            failed.insert(id, error);
                        }
                    }
                }
                Ok((out, failed))
            },
        )
        .await?;
        let summary = if failed.is_empty() {
            format!("tools listed from {} server(s)", servers.len())
        } else {
            format!(
                "tools listed from {} server(s); {} failed",
                servers.len(),
                failed.len()
            )
        };
        Ok(ToolResponse::ok(summary, ToolsByServer { servers, failed }))
    }

    #[tool(
        name = "mcp_call_tool",
        verb = "Call",
        target = model::ToolTarget::RemoteCall,
        description = "Call a tool on a configured MCP server. This may mutate external state and normally requires approval."
    )]
    #[tracing::instrument(name = "tool.mcp_call_tool", skip_all, fields(mcp.server = %args.server, mcp.tool = %args.tool))]
    async fn call_tool(
        &self,
        ctx: CapabilityContext,
        args: CallToolArgs,
    ) -> Result<ToolResponse<McpCallResult>, String> {
        let summary = format!("called {} on {}", args.tool, args.server);
        let data = self
            .invoke_tool(&ctx, &args.server, &args.tool, args.arguments)
            .await?;
        // A reply the server marked `isError` is a failed call: the reply still
        // rides in `data`, so the model can read what the tool said.
        if data.result.get("isError").and_then(Value::as_bool) == Some(true) {
            return Ok(ToolResponse::error_with_data(
                summary,
                "the server reported isError: true for this call; its reply is in data",
                data,
            ));
        }
        Ok(ToolResponse::ok(summary, data))
    }

    #[tool(
        name = "mcp_list_resources",
        verb = "List",
        target = "MCP resources[ on {server}]",
        description = "List readable resources exposed by configured MCP servers.",
        read_only
    )]
    #[tracing::instrument(name = "tool.mcp_list_resources", skip_all)]
    async fn list_resources(
        &self,
        args: ListServerItemsArgs,
    ) -> Result<ToolResponse<ResourcesByServer>, String> {
        let capability = self.clone();
        let servers = run_mcp_on_manager(
            self.manager.clone(),
            move |manager, generation| async move {
                let servers = capability.selected_servers(args.server, generation)?;
                let mut out = BTreeMap::new();
                for (id, cfg) in servers {
                    let timeout = cfg.startup_timeout();
                    let peer = manager.peer_for_generation(&id, &cfg, generation).await?;
                    let resources = timeout_call(timeout, peer.list_all_resources()).await?;
                    let templates =
                        timeout_call(timeout, peer.list_all_resource_templates()).await?;
                    let resources = json!({
                        "resources": resources,
                        "templates": templates,
                    });
                    out.insert(id, resources);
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
        description = "Read a resource URI from a configured MCP server.",
        read_only
    )]
    #[tracing::instrument(name = "tool.mcp_read_resource", skip_all, fields(mcp.server = %args.server))]
    async fn read_resource(
        &self,
        args: ReadResourceArgs,
    ) -> Result<ToolResponse<ResourceRead>, String> {
        let capability = self.clone();
        let summary = format!("read {} from {}", args.uri, args.server);
        let server = args.server;
        let target = server.clone();
        let uri = args.uri;
        let contents = run_mcp_on_manager(
            self.manager.clone(),
            move |manager, generation| async move {
                let cfg = capability.server_config(&target, generation)?;
                let timeout = cfg.tool_timeout();
                // A read may reach the vendor as a call does: gated alike.
                let peer = manager
                    .keyed_peer(&target, &cfg, generation, "read_resource")
                    .await?;
                let result = timeout_call(
                    timeout,
                    peer.read_resource(ReadResourceRequestParams::new(uri)),
                )
                .await?;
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
        description = "List prompt templates exposed by configured MCP servers.",
        read_only
    )]
    #[tracing::instrument(name = "tool.mcp_list_prompts", skip_all)]
    async fn list_prompts(
        &self,
        args: ListServerItemsArgs,
    ) -> Result<ToolResponse<PromptsByServer>, String> {
        let capability = self.clone();
        let servers = run_mcp_on_manager(
            self.manager.clone(),
            move |manager, generation| async move {
                let servers = capability.selected_servers(args.server, generation)?;
                let mut out = BTreeMap::new();
                for (id, cfg) in servers {
                    let timeout = cfg.startup_timeout();
                    let peer = manager.peer_for_generation(&id, &cfg, generation).await?;
                    let prompts = timeout_call(timeout, peer.list_all_prompts()).await?;
                    out.insert(
                        id,
                        serde_json::to_value(prompts).map_err(|e| e.to_string())?,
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
        description = "Render a prompt template from a configured MCP server.",
        read_only
    )]
    #[tracing::instrument(name = "tool.mcp_get_prompt", skip_all, fields(mcp.server = %args.server, mcp.prompt = %args.prompt))]
    async fn get_prompt(&self, args: GetPromptArgs) -> Result<ToolResponse<PromptRender>, String> {
        let capability = self.clone();
        let summary = format!("rendered prompt {} from {}", args.prompt, args.server);
        let server = args.server;
        let target = server.clone();
        let prompt = args.prompt;
        let arguments = args.arguments;
        let prompt = run_mcp_on_manager(
            self.manager.clone(),
            move |manager, generation| async move {
                let cfg = capability.server_config(&target, generation)?;
                let timeout = cfg.tool_timeout();
                // A prompt may reach the vendor as a call does: gated alike.
                let peer = manager
                    .keyed_peer(&target, &cfg, generation, "get_prompt")
                    .await?;
                let request = GetPromptRequestParams::new(prompt).with_arguments(arguments);
                let result = timeout_call(timeout, peer.get_prompt(request)).await?;
                serde_json::to_value(result).map_err(|e| e.to_string())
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
            discovered.server.clone(),
            &discovered.original_name,
        ));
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
                this.invoke_tool(&ctx, &server, &tool_name, args)
                    .await
                    .and_then(|value| {
                        serde_json::to_string_pretty(&value).map_err(|e| e.to_string())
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
    /// what the in-tree backend shows. A call is read as the contract reads
    /// it (a count out of range is refused as the in-tree tool refuses it),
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
                            error,
                        )
                        .to_json());
                    }
                };
                let arguments = published.alias.rename(sent);
                let summary = format!("{name} through {}", published.server);
                let data = this
                    .invoke_tool(&ctx, &published.server, &published.alias.tool, arguments)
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
                Ok(response.to_json())
            }
        });
        canonical.conform(tool)
    }

    /// Invoke a remote MCP tool. Shared by the `mcp_call_tool` static tool and
    /// every deferred `mcp__server__tool` wrapper.
    async fn invoke_tool(
        &self,
        ctx: &CapabilityContext,
        server: &str,
        tool: &str,
        arguments: JsonObject,
    ) -> Result<McpCallResult, String> {
        let capability = self.clone();
        let server = server.to_string();
        let tool = tool.to_string();
        let ctx = ctx.clone();
        let max_image_bytes = self.max_image_bytes.load(Ordering::Relaxed);
        run_mcp_on_manager(
            self.manager.clone(),
            move |manager, generation| async move {
                let cfg = capability.server_config(&server, generation)?;
                // A tool the config withholds is called by no path, the
                // model's `mcp_call_tool` included.
                if cfg.withholds(&tool) {
                    return Err(format!(
                        "lulu did not call `{tool}` on the MCP server `{server}`: it serves a \
                         tool the config switches off here"
                    ));
                }
                let timeout = cfg.tool_timeout();
                // A server whose key is missing never sees the call: the model
                // reads where to set the key, not a vendor's 401.
                let peer = manager.keyed_peer(&server, &cfg, generation, &tool).await?;
                let request =
                    CallToolRequestParams::new(Cow::Owned(tool.clone())).with_arguments(arguments);
                let result = timeout_call(timeout, peer.call_tool(request)).await?;
                let images = save_images(&ctx, &tool, &result, max_image_bytes).await;
                Ok(McpCallResult {
                    server,
                    result: summarize_call_result(&result, &images),
                })
            },
        )
        .await
    }

    fn selected_servers(
        &self,
        server: Option<String>,
        generation: u64,
    ) -> Result<BTreeMap<String, ServerConfig>, String> {
        let state = self.state.read().unwrap_or_else(PoisonError::into_inner);
        if state.generation != generation {
            return Err("MCP operation superseded by lifecycle change".to_string());
        }
        if let Some(server) = server {
            let cfg = state
                .servers
                .get(&server)
                .cloned()
                .ok_or_else(|| format!("unknown MCP server `{server}`"))?;
            Ok(BTreeMap::from([(server, cfg)]))
        } else {
            Ok(state.servers.clone())
        }
    }

    fn server_config(&self, server: &str, generation: u64) -> Result<ServerConfig, String> {
        let state = self.state.read().unwrap_or_else(PoisonError::into_inner);
        if state.generation != generation {
            return Err("MCP operation superseded by lifecycle change".to_string());
        }
        state
            .servers
            .get(server)
            .cloned()
            .ok_or_else(|| format!("unknown MCP server `{server}`"))
    }
}
