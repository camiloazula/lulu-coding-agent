//! The MCP capability: [`McpCapability`], its `Capability` and `Lifecycle`
//! impls, the management tools (`mcp_list_servers` to `mcp_get_prompt`) and
//! what the tools share to name, reserve and call a server's tool.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use async_trait::async_trait;
use capabilities_core::RecoverPoisonedLock;
use capabilities_core::{
    Capability, CapabilityContext, CapabilityResources, Hooks, Instruction, Lifecycle,
    McpServerStatus, StatusRow, ToolResponse, WorkflowStep,
};
use model::{Tool, ToolFault};
use serde_json::Value;
use tool_macro::tool;

use crate::dynamic_tools::{alias_tool, dynamic_tool};
use crate::error::McpError;
use crate::images::{self, DEFAULT_MAX_IMAGE_BYTES};
use crate::lifecycle;
use crate::names::ServerNames;
use crate::published::Published;
use crate::refresh::configure_mcp_state_applying;
use crate::server_config::CONFIG_SERVERS;
use crate::servers::{McpServers, McpTestReport};
use crate::tools::{
    call_tool, get_prompt, list_prompts, list_resources, list_servers, list_tools, read_resource,
    CallToolArgs, EmptyArgs, GetPromptArgs, ListServerItemsArgs, ListToolsArgs, McpCallResult,
    PromptRender, PromptsByServer, ReadResourceArgs, ResourceRead, ResourcesByServer, ServerList,
    ToolsByServer,
};

pub(super) const MAX_DYNAMIC_TOOLS: usize = 128;

/// The management tool that lists a server's tools; with `mcp_call_tool`, one of
/// the two that stay advertised once a server is configured.
const LIST_TOOLS: &str = "mcp_list_tools";

/// What the discovery note says of the five management tools that are deferred
/// but named: one line for all of them.
const MANAGEMENT_GROUP: &str = "MCP server status, resources and prompt templates";

#[derive(Clone)]
pub struct McpCapability {
    pub(crate) published: Published,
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
            published: Published::default(),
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
            .set_plugin_servers(resources.get::<dyn capabilities_core::PluginMcpServers>());
    }

    fn configure(&self, cfg: &config::Config) {
        if !cfg.capability_enabled(crate::ID) {
            // Clearing state and cancelling discovery are immediate; any MCP
            // client shutdown runs on the capability's background runtime.
            configure_mcp_state_applying(
                cfg,
                cfg,
                self.manager.clone(),
                self.published.state.clone(),
                false,
            );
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
            self.published.state.clone(),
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
        let state = self.published.state.read().recover_poisoned();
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
        let state = self.published.state.read().recover_poisoned();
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
        let configured = self
            .published
            .state
            .read()
            .recover_poisoned()
            .has_usable_server();
        let mut tools = self.management_tools(configured);
        let discovered = self.published.state.read().recover_poisoned().tools.clone();
        if discovered.len() > MAX_DYNAMIC_TOOLS {
            tracing::warn!(
                total = discovered.len(),
                limit = MAX_DYNAMIC_TOOLS,
                "MCP dynamic tool inventory exceeds the advertise limit; the extra tools are reachable only via `mcp_call_tool`"
            );
        }
        for tool in discovered.into_iter().take(MAX_DYNAMIC_TOOLS) {
            tools.push(dynamic_tool(self, tool));
        }
        // A plugin's alias, under the canonical name, outside the cap: the
        // plugins capability gave one server each name it owns.
        let aliases = self
            .published
            .state
            .read()
            .recover_poisoned()
            .aliases
            .clone();
        let mut named = std::collections::HashSet::new();
        for published in aliases {
            if named.insert(published.alias.canonical) {
                tools.push(alias_tool(self, published));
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
    async fn list_servers(&self, args: EmptyArgs) -> Result<ToolResponse<ServerList>, ToolFault> {
        Ok(list_servers::list_servers(self, args))
    }

    #[tool(
        name = "mcp_list_tools",
        verb = "List",
        target = "MCP tools[ on {server}]",
        description = "List the tools of MCP servers, one line each: the name to call, then what it does. Use it to find a tool or, with `tool`, to get one tool's argument schema.",
        read_only
    )]
    #[tracing::instrument(name = "tool.mcp_list_tools", skip_all)]
    async fn list_tools(
        &self,
        ctx: CapabilityContext,
        args: ListToolsArgs,
    ) -> Result<ToolResponse<ToolsByServer>, ToolFault> {
        list_tools::list_tools(self, ctx, args).await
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
    ) -> Result<ToolResponse<McpCallResult>, ToolFault> {
        call_tool::call_tool(self, ctx, args).await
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
    ) -> Result<ToolResponse<ResourcesByServer>, ToolFault> {
        list_resources::list_resources(self, args).await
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
    ) -> Result<ToolResponse<ResourceRead>, ToolFault> {
        read_resource::read_resource(self, args).await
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
    ) -> Result<ToolResponse<PromptsByServer>, ToolFault> {
        list_prompts::list_prompts(self, args).await
    }

    #[tool(
        name = "mcp_get_prompt",
        verb = "Get",
        target = "prompt {prompt} on {server}",
        description = "Render one MCP prompt template by name, taken from `mcp_list_prompts`, with its arguments.",
        read_only
    )]
    #[tracing::instrument(name = "tool.mcp_get_prompt", skip_all, fields(mcp.server = %args.server, mcp.prompt = %args.prompt))]
    async fn get_prompt(
        &self,
        args: GetPromptArgs,
    ) -> Result<ToolResponse<PromptRender>, ToolFault> {
        get_prompt::get_prompt(self, args).await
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
    ) -> Result<McpTestReport, McpError> {
        lifecycle::test_server(self, cfg, id).await
    }

    #[must_use]
    pub fn server_statuses(&self) -> Vec<McpServerStatus> {
        let state = self.published.state.read().recover_poisoned();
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

    pub async fn reload_global(
        &self,
        cfg: config::Config,
    ) -> Result<Vec<McpServerStatus>, McpError> {
        self.reload_global_with(cfg, config::try_load_global_config)
            .await
    }

    pub(super) async fn reload_global_with(
        &self,
        cfg: config::Config,
        load_global: impl FnOnce() -> Result<config::Config, config::ConfigError> + Send + 'static,
    ) -> Result<Vec<McpServerStatus>, McpError> {
        lifecycle::reload_global_with(self, cfg, load_global).await
    }

    pub async fn disconnect_all(&self) -> Result<(), McpError> {
        self.disconnect_clients(false).await
    }

    pub(super) async fn shutdown_all(&self) -> Result<(), McpError> {
        self.disconnect_clients(true).await
    }

    async fn disconnect_clients(&self, clear_state: bool) -> Result<(), McpError> {
        lifecycle::disconnect_clients(self, clear_state).await
    }
}
