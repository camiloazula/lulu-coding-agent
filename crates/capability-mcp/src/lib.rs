//! Model Context Protocol client capability.

#![expect(
    deprecated,
    reason = "MCP roots are deprecated upstream by SEP-2577 but remain part of the protocol surface lulu supports for compatibility."
)]

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::future::Future;
use std::path::Path;
use std::process::Stdio;
use std::sync::{Arc, Mutex, OnceLock, PoisonError, RwLock};
use std::time::Duration;

use async_trait::async_trait;
use capabilities_core::{Capability, CapabilityContext, ToolResponse};
use model::{Tool, ToolDef};
use rmcp::model::{
    CallToolRequestParams, CallToolResult, ClientCapabilities, ClientInfo, ContentBlock,
    GetPromptRequestParams, Implementation, JsonObject, ListRootsResult, ReadResourceRequestParams,
    ResourceContents, Root, RootsCapabilities, ServerInfo, Tool as McpTool,
};
use rmcp::service::{Peer, RoleClient, RunningService};
use rmcp::transport::{
    streamable_http_client::StreamableHttpClientTransportConfig, ConfigureCommandExt,
    StreamableHttpClientTransport, TokioChildProcess,
};
use rmcp::{ClientHandler, ServiceExt};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tool_macro::tool;

const MCP_CAPABILITY: &str = "mcp";
const CONFIG_SERVERS: &str = "servers";
const DEFAULT_STARTUP_TIMEOUT_SECS: u64 = 10;
const DEFAULT_TOOL_TIMEOUT_SECS: u64 = 30;
const MAX_DYNAMIC_TOOLS: usize = 128;
/// Max length of a model-facing tool name. The Anthropic/OpenAI tool-name
/// constraint is `^[a-zA-Z0-9_-]{1,64}$`; a longer or otherwise-invalid name is
/// rejected with a 400 the moment the deferred wrapper is loaded, so every
/// exposed `mcp__server__tool` name is clamped to this.
const MAX_TOOL_NAME_LEN: usize = 64;

/// Environment variables preserved when launching a stdio MCP server. lulu's
/// own environment (which holds provider API keys) is cleared first so a
/// possibly-untrusted server can't read it; this base keeps the child able to
/// find executables and behave normally. Server-specific secrets come from the
/// explicit `env` / `env_from` config, never from inheritance.
const SAFE_ENV_PASSTHROUGH: &[&str] = &[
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

#[derive(Clone)]
pub struct McpCapability {
    state: Arc<RwLock<McpState>>,
    manager: Arc<McpManager>,
}

#[derive(Default, Clone)]
struct McpState {
    servers: BTreeMap<String, ServerConfig>,
    tools: Vec<DiscoveredTool>,
    errors: BTreeMap<String, String>,
}

impl Default for McpCapability {
    fn default() -> Self {
        Self {
            state: shared_state(),
            manager: shared_manager(),
        }
    }
}

type McpClient = RunningService<RoleClient, LuluClientHandler>;

struct ClientEntry {
    config: ServerConfig,
    client: McpClient,
}

struct McpManager {
    runtime: tokio::runtime::Runtime,
    clients: Mutex<BTreeMap<String, ClientEntry>>,
}

impl McpManager {
    fn new() -> Self {
        // A failed runtime build is unrecoverable and process-global. Panic
        // (never `abort`) so the CLI's panic hook restores the terminal from
        // raw mode before the process exits.
        #[allow(
            clippy::expect_used,
            reason = "process-global MCP runtime init is unrecoverable; the panic hook restores the terminal"
        )]
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .thread_name("lulu-mcp")
            .build()
            .expect("failed to build MCP runtime");
        Self {
            runtime,
            clients: Mutex::new(BTreeMap::new()),
        }
    }

    fn block_on<Fut, T>(&self, fut: Fut) -> T
    where
        Fut: Future<Output = T>,
    {
        self.runtime.block_on(fut)
    }

    async fn peer(&self, server: &str, cfg: &ServerConfig) -> Result<Peer<RoleClient>, String> {
        if let Some(peer) = self.cached_peer(server, cfg) {
            return Ok(peer);
        }
        // Bound the connect + MCP initialize handshake by the server's startup
        // timeout. Without this a server that spawns but never completes
        // initialize (a hung stdio child, a stalled HTTP endpoint) blocks
        // forever — and because discovery runs synchronously inside
        // `build_agent`, that hang would freeze lulu's startup.
        let client = timeout_call(cfg.startup_timeout(), connect_client(cfg)).await?;
        let peer = client.peer().clone();
        self.clients
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(
                server.to_string(),
                ClientEntry {
                    config: cfg.clone(),
                    client,
                },
            );
        Ok(peer)
    }

    fn cached_peer(&self, server: &str, cfg: &ServerConfig) -> Option<Peer<RoleClient>> {
        let clients = self.clients.lock().unwrap_or_else(PoisonError::into_inner);
        let entry = clients.get(server)?;
        if entry.config != *cfg || entry.client.is_closed() {
            return None;
        }
        Some(entry.client.peer().clone())
    }

    async fn reconcile(&self, servers: &BTreeMap<String, ServerConfig>) {
        let stale: Vec<ClientEntry> = {
            let mut clients = self.clients.lock().unwrap_or_else(PoisonError::into_inner);
            let stale_ids: Vec<String> = clients
                .iter()
                .filter(|(id, entry)| {
                    servers.get(*id) != Some(&entry.config) || entry.client.is_closed()
                })
                .map(|(id, _)| id.clone())
                .collect();
            stale_ids
                .into_iter()
                .filter_map(|id| clients.remove(&id))
                .collect()
        };
        close_entries(stale).await;
    }

    async fn close_all(&self) {
        let entries: Vec<ClientEntry> = {
            let mut clients = self.clients.lock().unwrap_or_else(PoisonError::into_inner);
            let entries = std::mem::take(&mut *clients);
            entries.into_values().collect()
        };
        close_entries(entries).await;
    }

    fn connection_snapshot(&self) -> BTreeMap<String, ConnectedServer> {
        self.clients
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .filter(|(_, entry)| !entry.client.is_closed())
            .map(|(id, entry)| {
                let info = entry.client.peer().peer_info();
                (id.clone(), ConnectedServer::from(info.as_deref()))
            })
            .collect()
    }
}

async fn close_entries(entries: Vec<ClientEntry>) {
    for mut entry in entries {
        let _ = entry
            .client
            .close_with_timeout(Duration::from_secs(2))
            .await;
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpServerStatus {
    pub id: String,
    pub transport: &'static str,
    pub trusted: bool,
    pub connected: bool,
    pub protocol_version: Option<String>,
    pub implementation: Option<String>,
    pub status: String,
}

pub fn server_statuses() -> Vec<McpServerStatus> {
    let state = shared_state();
    let state = state.read().unwrap_or_else(PoisonError::into_inner);
    let connected = shared_manager().connection_snapshot();
    state
        .servers
        .iter()
        .map(|(id, cfg)| McpServerStatus {
            id: id.clone(),
            transport: cfg.transport_name(),
            trusted: cfg.trusted(),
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
        .collect()
}

pub async fn reload_global(cfg: config::Config) -> Result<Vec<McpServerStatus>, String> {
    tokio::task::spawn_blocking(move || {
        reload_global_blocking(cfg, || {
            config::try_load_global_config().map_err(|e| e.to_string())
        })
    })
    .await
    .map_err(|e| format!("MCP reload worker failed: {e}"))?
}

fn reload_global_blocking(
    cfg: config::Config,
    load_global: impl FnOnce() -> Result<config::Config, String>,
) -> Result<Vec<McpServerStatus>, String> {
    if !cfg.capability_enabled(MCP_CAPABILITY) {
        clear_mcp_state(shared_manager(), shared_state());
        return Ok(server_statuses());
    }
    let global = load_global()?;
    // An explicit reload always re-discovers, even when the server set is
    // unchanged — that is the whole point of the button.
    configure_mcp_state(&global, shared_manager(), shared_state(), true);
    Ok(server_statuses())
}

pub async fn disconnect_all() -> Result<(), String> {
    let manager = shared_manager();
    tokio::task::spawn_blocking(move || close_all_blocking(manager))
        .await
        .map_err(|e| format!("MCP disconnect worker failed: {e}"))?
}

fn configure_mcp_state(
    cfg: &config::Config,
    manager: Arc<McpManager>,
    state_store: Arc<RwLock<McpState>>,
    force: bool,
) {
    if !cfg.capability_enabled(MCP_CAPABILITY) {
        clear_mcp_state(manager, state_store);
        return;
    }
    let servers = parse_server_configs(cfg);
    // Skip re-discovery on config-unchanged rebuilds. `Capability::configure`
    // runs on every bundle rebuild (model switch, thinking change, ...); without
    // this guard each one would re-run the full sequential connect + list-tools
    // round-trip for every server. The `/mcp` reload path passes `force`, so an
    // explicit reload still re-discovers.
    if !force {
        let unchanged = state_store
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .servers
            == servers;
        if unchanged {
            return;
        }
    }
    let mut state = McpState {
        servers,
        tools: Vec::new(),
        errors: BTreeMap::new(),
    };
    if state.servers.is_empty() {
        if let Err(error) = close_all_blocking(manager) {
            state.errors.insert("*".to_string(), error);
        }
    } else {
        match refresh_inventory_blocking(manager, state.servers.clone()) {
            Ok((tools, errors)) => {
                state.tools = tools;
                state.errors = errors;
            }
            Err(error) => {
                state.errors.insert("*".to_string(), error);
            }
        }
    }
    *state_store.write().unwrap_or_else(PoisonError::into_inner) = state;
}

fn clear_mcp_state(manager: Arc<McpManager>, state_store: Arc<RwLock<McpState>>) {
    if let Err(error) = close_all_blocking(manager) {
        tracing::warn!(%error, "failed to close MCP clients while clearing state");
    }
    *state_store.write().unwrap_or_else(PoisonError::into_inner) = McpState::default();
}

#[derive(Default, Clone)]
struct ConnectedServer {
    protocol_version: Option<String>,
    implementation: Option<String>,
}

impl ConnectedServer {
    fn from(info: Option<&ServerInfo>) -> Self {
        match info {
            Some(info) => Self {
                protocol_version: Some(info.protocol_version.to_string()),
                implementation: Some(format!(
                    "{} {}",
                    info.server_info.name, info.server_info.version
                )),
            },
            None => Self::default(),
        }
    }
}

#[derive(Clone, Copy)]
struct LuluClientHandler;

impl ClientHandler for LuluClientHandler {
    fn list_roots(
        &self,
        _context: rmcp::service::RequestContext<RoleClient>,
    ) -> impl Future<Output = Result<ListRootsResult, rmcp::ErrorData>>
           + rmcp::service::MaybeSendFuture
           + '_ {
        std::future::ready(Ok(ListRootsResult::new(
            capabilities_core::workspace_dirs()
                .into_iter()
                .map(|path| {
                    let name = path
                        .file_name()
                        .and_then(|name| name.to_str())
                        .map_or_else(|| path.display().to_string(), str::to_string);
                    Root::new(file_uri(&path)).with_name(name)
                })
                .collect(),
        )))
    }

    fn get_info(&self) -> ClientInfo {
        let mut capabilities = ClientCapabilities::default();
        let mut roots = RootsCapabilities::default();
        roots.list_changed = Some(true);
        capabilities.roots = Some(roots);
        ClientInfo::new(
            capabilities,
            Implementation::new("lulu", env!("CARGO_PKG_VERSION")),
        )
    }
}

static MCP_STATE: OnceLock<Arc<RwLock<McpState>>> = OnceLock::new();
static MCP_MANAGER: OnceLock<Arc<McpManager>> = OnceLock::new();

fn shared_state() -> Arc<RwLock<McpState>> {
    MCP_STATE
        .get_or_init(|| Arc::new(RwLock::new(McpState::default())))
        .clone()
}

fn shared_manager() -> Arc<McpManager> {
    MCP_MANAGER
        .get_or_init(|| Arc::new(McpManager::new()))
        .clone()
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
#[serde(tag = "transport")]
enum ServerConfig {
    Stdio {
        command: String,
        #[serde(default)]
        args: Vec<String>,
        #[serde(default)]
        env: BTreeMap<String, String>,
        #[serde(default)]
        env_from: BTreeMap<String, String>,
        #[serde(default)]
        trusted: bool,
        #[serde(default = "default_startup_timeout_secs")]
        startup_timeout_secs: u64,
        #[serde(default = "default_tool_timeout_secs")]
        tool_timeout_secs: u64,
    },
    Http {
        url: String,
        #[serde(default)]
        bearer_token_env: Option<String>,
        #[serde(default)]
        headers: BTreeMap<String, String>,
        #[serde(default)]
        headers_from: BTreeMap<String, String>,
        #[serde(default)]
        trusted: bool,
        #[serde(default = "default_startup_timeout_secs")]
        startup_timeout_secs: u64,
        #[serde(default = "default_tool_timeout_secs")]
        tool_timeout_secs: u64,
    },
}

fn default_startup_timeout_secs() -> u64 {
    DEFAULT_STARTUP_TIMEOUT_SECS
}

fn default_tool_timeout_secs() -> u64 {
    DEFAULT_TOOL_TIMEOUT_SECS
}

impl ServerConfig {
    fn trusted(&self) -> bool {
        match self {
            Self::Stdio { trusted, .. } | Self::Http { trusted, .. } => *trusted,
        }
    }

    fn startup_timeout(&self) -> Duration {
        Duration::from_secs(match self {
            Self::Stdio {
                startup_timeout_secs,
                ..
            }
            | Self::Http {
                startup_timeout_secs,
                ..
            } => (*startup_timeout_secs).max(1),
        })
    }

    fn tool_timeout(&self) -> Duration {
        Duration::from_secs(match self {
            Self::Stdio {
                tool_timeout_secs, ..
            }
            | Self::Http {
                tool_timeout_secs, ..
            } => (*tool_timeout_secs).max(1),
        })
    }

    fn transport_name(&self) -> &'static str {
        match self {
            Self::Stdio { .. } => "stdio",
            Self::Http { .. } => "http",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct DiscoveredTool {
    server: String,
    original_name: String,
    exposed_name: String,
    description: String,
    parameters: Value,
    read_only: bool,
}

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

    fn dynamic_tool(&self, discovered: DiscoveredTool) -> Tool<CapabilityContext> {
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

async fn connect_client(cfg: &ServerConfig) -> Result<McpClient, String> {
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

async fn timeout_call<T>(
    timeout: Duration,
    fut: impl Future<Output = Result<T, impl std::fmt::Display>>,
) -> Result<T, String> {
    tokio::time::timeout(timeout, fut)
        .await
        .map_err(|_| format!("MCP request timed out after {}s", timeout.as_secs()))?
        .map_err(|e| e.to_string())
}

async fn run_mcp_on_manager<F, Fut, T>(manager: Arc<McpManager>, f: F) -> Result<T, String>
where
    F: FnOnce(Arc<McpManager>) -> Fut + Send + 'static,
    Fut: Future<Output = Result<T, String>> + Send + 'static,
    T: Send + 'static,
{
    tokio::task::spawn_blocking(move || block_on_mcp_thread(manager, f))
        .await
        .map_err(|e| format!("MCP worker failed: {e}"))?
}

fn refresh_inventory_blocking(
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

fn close_all_blocking(manager: Arc<McpManager>) -> Result<(), String> {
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

fn discovered_tool(server: &str, trusted: bool, tool: McpTool) -> DiscoveredTool {
    let read_only = trusted
        && tool
            .annotations
            .as_ref()
            .and_then(|annotations| annotations.read_only_hint)
            == Some(true);
    let description = tool.description.as_deref().map_or_else(
        || format!("Call MCP tool `{}` on server `{server}`.", tool.name),
        |desc| format!("MCP `{server}` tool `{}`: {desc}", tool.name),
    );
    let mut parameters = Value::Object((*tool.input_schema).clone());
    backfill_param_descriptions(&mut parameters);
    DiscoveredTool {
        server: server.to_string(),
        original_name: tool.name.to_string(),
        exposed_name: exposed_tool_name(server, &tool.name),
        description,
        parameters,
        read_only,
    }
}

/// Give every top-level schema property a non-empty `description`. External MCP
/// servers commonly omit per-parameter descriptions, but lulu requires one on
/// every tool parameter (`capabilities_core::check_tool_metadata`, debug-asserted
/// at agent assembly). We can't make the server describe its params, so backfill
/// a minimal description (the property's `title`, else its name) — better for the
/// model than an empty one, and it keeps a param-less server from crashing the
/// agent build.
fn backfill_param_descriptions(schema: &mut Value) {
    let Some(props) = schema.get_mut("properties").and_then(Value::as_object_mut) else {
        return;
    };
    for (name, prop) in props.iter_mut() {
        let Some(obj) = prop.as_object_mut() else {
            continue;
        };
        let has_desc = obj
            .get("description")
            .and_then(Value::as_str)
            .is_some_and(|s| !s.trim().is_empty());
        if has_desc {
            continue;
        }
        let fallback = obj
            .get("title")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .map_or_else(|| name.clone(), str::to_string);
        obj.insert("description".to_string(), Value::String(fallback));
    }
}

/// The exposed tool name for a discovered MCP tool: `mcp__<server>__<tool>`,
/// each segment sanitized to the provider-accepted charset and the whole name
/// clamped to [`MAX_TOOL_NAME_LEN`] so it satisfies `^[a-zA-Z0-9_-]{1,64}$`.
fn exposed_tool_name(server: &str, tool: &str) -> String {
    let composed = format!("mcp__{}__{}", sanitize_name(server), sanitize_name(tool));
    clamp_tool_name(composed, MAX_TOOL_NAME_LEN)
}

/// Truncate an already-sanitized (ASCII) name to `max` bytes without leaving a
/// dangling separator. Byte-truncation is safe because [`sanitize_name`] only
/// emits ASCII.
fn clamp_tool_name(mut name: String, max: usize) -> String {
    if name.len() > max {
        name.truncate(max);
    }
    while name.ends_with('_') || name.ends_with('-') {
        name.pop();
    }
    name
}

fn dedupe_exposed_tool_names(mut tools: Vec<DiscoveredTool>) -> Vec<DiscoveredTool> {
    let mut seen = HashSet::new();
    for tool in &mut tools {
        if seen.insert(tool.exposed_name.clone()) {
            continue;
        }
        let base = tool.exposed_name.clone();
        for i in 2.. {
            // Re-clamp after appending the disambiguating suffix so the result
            // still satisfies the length bound.
            let suffix = format!("_{i}");
            let keep = MAX_TOOL_NAME_LEN.saturating_sub(suffix.len());
            let candidate = format!("{}{suffix}", clamp_tool_name(base.clone(), keep));
            if seen.insert(candidate.clone()) {
                tool.exposed_name = candidate;
                break;
            }
        }
    }
    tools
}

fn sanitize_name(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut last_was_underscore = false;
    for ch in raw.chars() {
        let next = if ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-') {
            last_was_underscore = false;
            ch
        } else if last_was_underscore {
            continue;
        } else {
            last_was_underscore = true;
            '_'
        };
        out.push(next);
    }
    let trimmed = out.trim_matches('_');
    if trimmed.is_empty() {
        "unnamed".to_string()
    } else {
        trimmed.chars().take(MAX_TOOL_NAME_LEN).collect()
    }
}

fn file_uri(path: &Path) -> String {
    let mut out = String::from("file://");
    for byte in path.to_string_lossy().as_bytes() {
        match *byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'/' => {
                out.push(char::from(*byte));
            }
            other => {
                use std::fmt::Write as _;
                let _ = write!(out, "%{other:02X}");
            }
        }
    }
    out
}

fn parse_server_configs(cfg: &config::Config) -> BTreeMap<String, ServerConfig> {
    if !cfg.capability_enabled(MCP_CAPABILITY) {
        return BTreeMap::new();
    }
    cfg.capabilities
        .get(MCP_CAPABILITY)
        .and_then(|entry| entry.configurations.get(CONFIG_SERVERS))
        .and_then(Value::as_object)
        .map(|servers| {
            servers
                .iter()
                .filter_map(|(id, value)| {
                    serde_json::from_value::<ServerConfig>(value.clone())
                        .map(|server| (id.clone(), server))
                        .map_err(|error| {
                            tracing::warn!(
                                mcp.server = id.as_str(),
                                error = %error,
                                "ignoring invalid MCP server config"
                            );
                        })
                        .ok()
                })
                .collect()
        })
        .unwrap_or_default()
}

fn summarize_call_result(result: &CallToolResult) -> Value {
    json!({
        "content": summarize_content_blocks(&result.content),
        "structuredContent": result.structured_content,
        "isError": result.is_error.unwrap_or(false),
    })
}

fn summarize_content_blocks(blocks: &[ContentBlock]) -> Value {
    Value::Array(
        blocks
            .iter()
            .map(|block| match block {
                ContentBlock::Text(text) => json!({ "type": "text", "text": text.text }),
                ContentBlock::Image(image) => {
                    json!({ "type": "image", "mimeType": image.mime_type, "bytes": image.data.len() })
                }
                ContentBlock::Audio(audio) => {
                    json!({ "type": "audio", "mimeType": audio.mime_type, "bytes": audio.data.len() })
                }
                ContentBlock::Resource(resource) => {
                    json!({ "type": "resource", "resource": summarize_resource(&resource.resource) })
                }
                ContentBlock::ResourceLink(resource) => json!({ "type": "resourceLink", "uri": resource.uri, "name": resource.name }),
                _ => json!({ "type": "unknown" }),
            })
            .collect(),
    )
}

fn summarize_resource(resource: &ResourceContents) -> Value {
    match resource {
        ResourceContents::TextResourceContents {
            uri,
            mime_type,
            text,
            ..
        } => json!({ "uri": uri, "mimeType": mime_type, "text": text }),
        ResourceContents::BlobResourceContents {
            uri,
            mime_type,
            blob,
            ..
        } => json!({ "uri": uri, "mimeType": mime_type, "bytes": blob.len() }),
        _ => json!({ "type": "unknown" }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The provider tool-name constraint, mirrored for test assertions.
    fn is_valid_tool_name(name: &str) -> bool {
        !name.is_empty()
            && name.len() <= MAX_TOOL_NAME_LEN
            && name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
    }

    #[test]
    fn parses_stdio_and_http_servers() {
        let cfg: config::Config = serde_yaml::from_str(
            r"
capabilities:
  mcp:
    configurations:
      servers:
        fs:
          transport: stdio
          command: npx
          args:
            - -y
            - '@modelcontextprotocol/server-filesystem'
          env_from:
            TOKEN: MCP_TOKEN
        docs:
          transport: http
          url: https://mcp.example.test/mcp
          bearer_token_env: DOCS_MCP_TOKEN
",
        )
        .unwrap();
        let parsed = parse_server_configs(&cfg);
        assert_eq!(parsed.len(), 2);
        assert!(matches!(parsed["fs"], ServerConfig::Stdio { .. }));
        assert!(matches!(parsed["docs"], ServerConfig::Http { .. }));
    }

    #[test]
    fn disabled_mcp_config_exposes_no_servers() {
        let cfg: config::Config = serde_yaml::from_str(
            r"
capabilities:
  mcp:
    enabled: false
    configurations:
      servers:
        fs:
          transport: stdio
          command: npx
",
        )
        .unwrap();

        assert!(parse_server_configs(&cfg).is_empty());
    }

    #[test]
    fn reload_global_propagates_config_load_errors() {
        let error = reload_global_blocking(config::Config::default(), || {
            Err("invalid global config".to_string())
        })
        .unwrap_err();

        assert_eq!(error, "invalid global config");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    async fn configure_empty_mcp_state_inside_tokio_runtime_does_not_panic() {
        let manager = Arc::new(McpManager::new());
        let state = Arc::new(RwLock::new(McpState::default()));

        // `force` so the empty-config path actually runs `close_all_blocking`
        // (the `block_on`-on-a-dedicated-thread route this regression test
        // guards) rather than short-circuiting on the unchanged-config skip.
        // That route also hands the sole `Arc<McpManager>` off to the blocking
        // thread, so its runtime drops there, not in this async context.
        configure_mcp_state(&config::Config::default(), manager, state.clone(), true);

        assert!(state
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .servers
            .is_empty());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    async fn run_mcp_on_manager_inside_tokio_runtime_does_not_panic() {
        let manager = Arc::new(McpManager::new());

        let got = run_mcp_on_manager(manager, |_| async { Ok(42) })
            .await
            .unwrap();

        assert_eq!(got, 42);
    }

    #[test]
    fn static_tool_metadata_is_complete() {
        capabilities_core::check_tool_metadata(&McpCapability::default().tools()).unwrap();
        for tool in McpCapability::default().tools() {
            assert!(
                is_valid_tool_name(&tool.def.name),
                "static tool name violates provider constraint: {}",
                tool.def.name
            );
        }
    }

    #[test]
    fn sanitizes_remote_tool_names() {
        assert_eq!(
            sanitize_name("slack/search messages"),
            "slack_search_messages"
        );
        assert_eq!(sanitize_name("!!!"), "unnamed");
    }

    #[test]
    fn sanitize_name_strips_dots() {
        // A dot is not in the provider-accepted charset, so it must collapse to
        // an underscore rather than pass through.
        assert_eq!(sanitize_name("weather.get.v2"), "weather_get_v2");
    }

    #[test]
    fn exposed_names_satisfy_provider_constraint_even_when_pathological() {
        let long_tool = "x".repeat(200);
        let tools = vec![
            McpTool::new("weather.get", "", JsonObject::new()),
            McpTool::new(long_tool, "", JsonObject::new()),
            McpTool::new("dup", "", JsonObject::new()),
            // Collision: same server + tool as the previous entry.
            McpTool::new("dup", "", JsonObject::new()),
        ];
        let discovered: Vec<DiscoveredTool> = tools
            .into_iter()
            .map(|t| discovered_tool("srv.with.dots", false, t))
            .collect();
        let deduped = dedupe_exposed_tool_names(discovered);

        let mut seen = HashSet::new();
        for tool in &deduped {
            assert!(
                is_valid_tool_name(&tool.exposed_name),
                "exposed name violates provider constraint: {}",
                tool.exposed_name
            );
            assert!(
                seen.insert(tool.exposed_name.clone()),
                "exposed names must be unique after dedupe: {}",
                tool.exposed_name
            );
        }
        // Dots became underscores in both segments.
        assert_eq!(deduped[0].exposed_name, "mcp__srv_with_dots__weather_get");
    }

    #[test]
    fn discovered_tool_backfills_missing_param_descriptions() {
        // External MCP servers routinely omit per-parameter descriptions; lulu's
        // agent-assembly guard (check_tool_metadata) requires one on every param,
        // so discovery must backfill or the agent build panics in debug.
        let schema: JsonObject = serde_json::from_value(json!({
            "type": "object",
            "properties": {
                "text": {"type": "string", "title": "Text"},
                "count": {"type": "integer"}
            }
        }))
        .unwrap();
        let discovered = discovered_tool(
            "srv",
            false,
            McpTool::new("do_thing", "does a thing", schema),
        );

        let props = discovered.parameters["properties"].as_object().unwrap();
        assert_eq!(props["text"]["description"], json!("Text")); // from title
        assert_eq!(props["count"]["description"], json!("count")); // from name

        // The resulting dynamic tool satisfies the agent-assembly metadata check.
        let dynamic = McpCapability::default().dynamic_tool(discovered);
        capabilities_core::check_tool_metadata(&[dynamic]).unwrap();
    }

    #[test]
    fn root_file_uri_percent_encodes_workspace_path() {
        assert_eq!(
            file_uri(Path::new("/tmp/lulu workspace/#1")),
            "file:///tmp/lulu%20workspace/%231"
        );
    }

    #[test]
    fn untrusted_tool_is_writable_even_with_read_only_hint() {
        let tool = McpTool::new("search", "", JsonObject::new())
            .with_annotations(rmcp::model::ToolAnnotations::new().read_only(true));
        assert!(!discovered_tool("slack", false, tool).read_only);
    }

    #[test]
    fn trusted_tool_can_use_read_only_hint() {
        let tool = McpTool::new("search", "", JsonObject::new())
            .with_annotations(rmcp::model::ToolAnnotations::new().read_only(true));
        assert!(discovered_tool("slack", true, tool).read_only);
    }
}
