use std::borrow::Cow;
use std::collections::BTreeMap;
use std::sync::{Arc, PoisonError};

use async_trait::async_trait;
use capabilities_core::{Capability, CapabilityContext, ToolResponse};
use model::{Tool, ToolDef};
use rmcp::model::{
    CallToolRequestParams, GetPromptRequestParams, JsonObject, ReadResourceRequestParams,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::manager::{clear_mcp_state, configure_mcp_state};
use super::summaries::{summarize_call_result, summarize_resource};
use super::transport::{run_mcp_on_manager, timeout_call};
use super::{
    DiscoveredTool, McpCapability, ServerConfig, CONFIG_SERVERS, MAX_DYNAMIC_TOOLS, MCP_CAPABILITY,
};
use tool_macro::tool;

#[derive(Debug, Clone, Deserialize, JsonSchema)]
struct EmptyArgs {}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
struct ListServerItemsArgs {
    /// Optional configured MCP server id. Omit to list across every server.
    server: Option<String>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
struct CallToolArgs {
    /// Configured MCP server id.
    server: String,
    /// MCP tool name as reported by the server.
    tool: String,
    /// JSON object passed as MCP tool arguments.
    #[serde(default)]
    arguments: JsonObject,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
struct ReadResourceArgs {
    /// Configured MCP server id.
    server: String,
    /// MCP resource URI.
    uri: String,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
struct GetPromptArgs {
    /// Configured MCP server id.
    server: String,
    /// MCP prompt name.
    prompt: String,
    /// JSON object passed as MCP prompt arguments.
    #[serde(default)]
    arguments: JsonObject,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
struct ServerSummary {
    id: String,
    transport: &'static str,
    trusted: bool,
    connected: bool,
    protocol_version: Option<String>,
    implementation: Option<String>,
    status: String,
}

#[must_use]
pub fn register() -> Arc<dyn Capability> {
    Arc::new(McpCapability::default())
}

#[async_trait]
impl Capability for McpCapability {
    fn name(&self) -> &'static str {
        MCP_CAPABILITY
    }

    fn description(&self) -> &'static str {
        "MCP server tools."
    }

    fn configure(&self, cfg: &config::Config) {
        if !cfg.capability_enabled(MCP_CAPABILITY) {
            clear_mcp_state(self.manager.clone(), self.state.clone());
            return;
        }
        let global = config::load_global_config();
        // A rebuild-driven configure only re-discovers when the server set
        // actually changed; the `/mcp` reload path forces discovery instead.
        configure_mcp_state(&global, self.manager.clone(), self.state.clone(), false);
    }

    fn instructions(&self) -> Option<String> {
        let state = self.state.read().unwrap_or_else(PoisonError::into_inner);
        if state.servers.is_empty() {
            return None;
        }
        Some(
            "## MCP\n\
             User-configured Model Context Protocol servers are available through `mcp_*` tools. \
             Prefer the deferred `mcp__server__tool` wrapper when it is already loaded; otherwise \
             use `mcp_list_tools` to discover tool names and `mcp_call_tool` to invoke one. \
             Treat MCP tool annotations as advisory: untrusted servers are writable by default and \
             require normal lulu approval."
                .to_string(),
        )
    }

    fn default_config(&self) -> serde_json::Map<String, Value> {
        let mut m = serde_json::Map::new();
        m.insert(
            CONFIG_SERVERS.to_string(),
            Value::Object(serde_json::Map::new()),
        );
        m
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
        tools
    }
}

impl McpCapability {
    #[tool(
        name = "mcp_list_servers",
        description = "List configured MCP servers and their current discovery status.",
        read_only
    )]
    #[tracing::instrument(name = "tool.mcp_list_servers", skip_all)]
    async fn list_servers(
        &self,
        args: EmptyArgs,
    ) -> Result<ToolResponse<Vec<ServerSummary>>, String> {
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
                    .map_or_else(|| "ok".to_string(), |error| format!("error: {error}")),
            })
            .collect();
        Ok(ToolResponse::ok("configured MCP servers", servers))
    }

    #[tool(
        name = "mcp_list_tools",
        description = "List tools exposed by configured MCP servers.",
        read_only
    )]
    #[tracing::instrument(name = "tool.mcp_list_tools", skip_all)]
    async fn list_tools(&self, args: ListServerItemsArgs) -> Result<Value, String> {
        let servers = self.selected_servers(args.server)?;
        run_mcp_on_manager(self.manager.clone(), move |manager| async move {
            let mut out = BTreeMap::new();
            for (id, cfg) in servers {
                let timeout = cfg.startup_timeout();
                let peer = manager.peer(&id, &cfg).await?;
                let tools = timeout_call(timeout, peer.list_all_tools()).await?;
                out.insert(id, tools);
            }
            serde_json::to_value(out).map_err(|e| e.to_string())
        })
        .await
    }

    #[tool(
        name = "mcp_call_tool",
        description = "Call a tool on a configured MCP server. This may mutate external state and normally requires approval."
    )]
    #[tracing::instrument(name = "tool.mcp_call_tool", skip_all, fields(mcp.server = %args.server, mcp.tool = %args.tool))]
    async fn call_tool(&self, args: CallToolArgs) -> Result<Value, String> {
        self.invoke_tool(&args.server, &args.tool, args.arguments)
            .await
    }

    #[tool(
        name = "mcp_list_resources",
        description = "List readable resources exposed by configured MCP servers.",
        read_only
    )]
    #[tracing::instrument(name = "tool.mcp_list_resources", skip_all)]
    async fn list_resources(&self, args: ListServerItemsArgs) -> Result<Value, String> {
        let servers = self.selected_servers(args.server)?;
        run_mcp_on_manager(self.manager.clone(), move |manager| async move {
            let mut out = BTreeMap::new();
            for (id, cfg) in servers {
                let timeout = cfg.startup_timeout();
                let peer = manager.peer(&id, &cfg).await?;
                let resources = timeout_call(timeout, peer.list_all_resources()).await?;
                let templates = timeout_call(timeout, peer.list_all_resource_templates()).await?;
                let resources = json!({
                    "resources": resources,
                    "templates": templates,
                });
                out.insert(id, resources);
            }
            serde_json::to_value(out).map_err(|e| e.to_string())
        })
        .await
    }

    #[tool(
        name = "mcp_read_resource",
        description = "Read a resource URI from a configured MCP server.",
        read_only
    )]
    #[tracing::instrument(name = "tool.mcp_read_resource", skip_all, fields(mcp.server = %args.server))]
    async fn read_resource(&self, args: ReadResourceArgs) -> Result<Value, String> {
        let cfg = self.server_config(&args.server)?;
        let server = args.server;
        let uri = args.uri;
        let timeout = cfg.tool_timeout();
        run_mcp_on_manager(self.manager.clone(), move |manager| async move {
            let peer = manager.peer(&server, &cfg).await?;
            let result = timeout_call(
                timeout,
                peer.read_resource(ReadResourceRequestParams::new(uri)),
            )
            .await?;
            let contents: Vec<Value> = result.contents.iter().map(summarize_resource).collect();
            Ok(json!({ "server": server, "contents": contents }))
        })
        .await
    }

    #[tool(
        name = "mcp_list_prompts",
        description = "List prompt templates exposed by configured MCP servers.",
        read_only
    )]
    #[tracing::instrument(name = "tool.mcp_list_prompts", skip_all)]
    async fn list_prompts(&self, args: ListServerItemsArgs) -> Result<Value, String> {
        let servers = self.selected_servers(args.server)?;
        run_mcp_on_manager(self.manager.clone(), move |manager| async move {
            let mut out = BTreeMap::new();
            for (id, cfg) in servers {
                let timeout = cfg.startup_timeout();
                let peer = manager.peer(&id, &cfg).await?;
                let prompts = timeout_call(timeout, peer.list_all_prompts()).await?;
                out.insert(id, prompts);
            }
            serde_json::to_value(out).map_err(|e| e.to_string())
        })
        .await
    }

    #[tool(
        name = "mcp_get_prompt",
        description = "Render a prompt template from a configured MCP server.",
        read_only
    )]
    #[tracing::instrument(name = "tool.mcp_get_prompt", skip_all, fields(mcp.server = %args.server, mcp.prompt = %args.prompt))]
    async fn get_prompt(&self, args: GetPromptArgs) -> Result<Value, String> {
        let cfg = self.server_config(&args.server)?;
        let server = args.server;
        let prompt = args.prompt;
        let arguments = args.arguments;
        let timeout = cfg.tool_timeout();
        run_mcp_on_manager(self.manager.clone(), move |manager| async move {
            let peer = manager.peer(&server, &cfg).await?;
            let request = GetPromptRequestParams::new(prompt).with_arguments(arguments);
            let result = timeout_call(timeout, peer.get_prompt(request)).await?;
            Ok(json!({ "server": server, "prompt": result }))
        })
        .await
    }

    pub(super) fn dynamic_tool(&self, discovered: DiscoveredTool) -> Tool<CapabilityContext> {
        let this = self.clone();
        let server = discovered.server.clone();
        let tool_name = discovered.original_name.clone();
        let def = ToolDef::new(
            discovered.exposed_name,
            discovered.description,
            discovered.parameters,
        )
        .deferred();
        let tool = Tool::from_def(def, move |_ctx: CapabilityContext, args: Value| {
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
                this.invoke_tool(&server, &tool_name, args)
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

    /// Invoke a remote MCP tool. Shared by the `mcp_call_tool` static tool and
    /// every deferred `mcp__server__tool` wrapper.
    async fn invoke_tool(
        &self,
        server: &str,
        tool: &str,
        arguments: JsonObject,
    ) -> Result<Value, String> {
        let cfg = self.server_config(server)?;
        let server = server.to_string();
        let tool = tool.to_string();
        let timeout = cfg.tool_timeout();
        run_mcp_on_manager(self.manager.clone(), move |manager| async move {
            let peer = manager.peer(&server, &cfg).await?;
            let request = CallToolRequestParams::new(Cow::Owned(tool)).with_arguments(arguments);
            let result = timeout_call(timeout, peer.call_tool(request)).await?;
            Ok(json!({ "server": server, "result": summarize_call_result(&result) }))
        })
        .await
    }

    fn selected_servers(
        &self,
        server: Option<String>,
    ) -> Result<BTreeMap<String, ServerConfig>, String> {
        let state = self.state.read().unwrap_or_else(PoisonError::into_inner);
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

    fn server_config(&self, server: &str) -> Result<ServerConfig, String> {
        self.state
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .servers
            .get(server)
            .cloned()
            .ok_or_else(|| format!("unknown MCP server `{server}`"))
    }
}
