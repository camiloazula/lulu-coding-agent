use std::collections::BTreeMap;
use std::future::Future;
use std::sync::{Arc, Mutex, OnceLock, PoisonError, RwLock};
use std::time::Duration;

use rmcp::model::{
    ClientCapabilities, ClientInfo, Implementation, ListRootsResult, Root, RootsCapabilities,
    ServerInfo,
};
use rmcp::service::{Peer, RoleClient, RunningService};
use rmcp::ClientHandler;

use super::server_config::{file_uri, parse_server_configs};
use super::transport::{
    close_all_blocking, connect_client, refresh_inventory_blocking, timeout_call,
};
use super::{DiscoveredTool, McpCapability, ServerConfig, MCP_CAPABILITY};

#[derive(Default, Clone)]
pub(super) struct McpState {
    pub(super) servers: BTreeMap<String, ServerConfig>,
    pub(super) tools: Vec<DiscoveredTool>,
    pub(super) errors: BTreeMap<String, String>,
}

impl Default for McpCapability {
    fn default() -> Self {
        Self {
            state: shared_state(),
            manager: shared_manager(),
        }
    }
}

pub(super) type McpClient = RunningService<RoleClient, LuluClientHandler>;

pub(super) struct ClientEntry {
    config: ServerConfig,
    client: McpClient,
}

pub(super) struct McpManager {
    runtime: tokio::runtime::Runtime,
    clients: Mutex<BTreeMap<String, ClientEntry>>,
}

impl McpManager {
    pub(super) fn new() -> Self {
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

    pub(super) fn block_on<Fut, T>(&self, fut: Fut) -> T
    where
        Fut: Future<Output = T>,
    {
        self.runtime.block_on(fut)
    }

    pub(super) async fn peer(
        &self,
        server: &str,
        cfg: &ServerConfig,
    ) -> Result<Peer<RoleClient>, String> {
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

    pub(super) fn cached_peer(&self, server: &str, cfg: &ServerConfig) -> Option<Peer<RoleClient>> {
        let clients = self.clients.lock().unwrap_or_else(PoisonError::into_inner);
        let entry = clients.get(server)?;
        if entry.config != *cfg || entry.client.is_closed() {
            return None;
        }
        Some(entry.client.peer().clone())
    }

    pub(super) async fn reconcile(&self, servers: &BTreeMap<String, ServerConfig>) {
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

    pub(super) async fn close_all(&self) {
        let entries: Vec<ClientEntry> = {
            let mut clients = self.clients.lock().unwrap_or_else(PoisonError::into_inner);
            let entries = std::mem::take(&mut *clients);
            entries.into_values().collect()
        };
        close_entries(entries).await;
    }

    pub(super) fn connection_snapshot(&self) -> BTreeMap<String, ConnectedServer> {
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

pub(super) fn reload_global_blocking(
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

pub(super) fn configure_mcp_state(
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

pub(super) fn clear_mcp_state(manager: Arc<McpManager>, state_store: Arc<RwLock<McpState>>) {
    if let Err(error) = close_all_blocking(manager) {
        tracing::warn!(%error, "failed to close MCP clients while clearing state");
    }
    *state_store.write().unwrap_or_else(PoisonError::into_inner) = McpState::default();
}

#[derive(Default, Clone)]
pub(super) struct ConnectedServer {
    pub(super) protocol_version: Option<String>,
    pub(super) implementation: Option<String>,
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
pub(super) struct LuluClientHandler;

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

pub(super) fn shared_state() -> Arc<RwLock<McpState>> {
    MCP_STATE
        .get_or_init(|| Arc::new(RwLock::new(McpState::default())))
        .clone()
}

pub(super) fn shared_manager() -> Arc<McpManager> {
    MCP_MANAGER
        .get_or_init(|| Arc::new(McpManager::new()))
        .clone()
}
