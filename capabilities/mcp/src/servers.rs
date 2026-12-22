use std::collections::BTreeMap;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicU64;
use std::sync::{Arc, Mutex, OnceLock, RwLock};

use capabilities_core::RecoverPoisonedLock;
use rmcp::model::{
    ClientCapabilities, ClientInfo, Implementation, ListRootsResult, Root, RootsCapabilities,
    ServerPeerInfo,
};
use rmcp::service::{RoleClient, RunningService};
use rmcp::ClientHandler;

use capabilities_core::{FolderPrograms, PluginMcpServers};

use super::error::McpError;
use super::inventory::{DiscoveredTool, PublishedAlias};
use super::secrets::ServerKeys;
use super::server_config::{file_uri, parse_server_configs, ServerConfig};
pub(super) use connections::close_entries;
use connections::Connections;
use tracked_work::{RefreshControl, TrackedWork};

mod connections;
mod tracked_work;

#[derive(Default, Clone)]
pub(super) struct McpState {
    pub(super) servers: BTreeMap<String, ServerConfig>,
    pub(super) tools: Vec<DiscoveredTool>,
    /// The plugins' aliases whose tools their servers list.
    pub(super) aliases: Vec<PublishedAlias>,
    /// What each server's aliases say on its row, by server id.
    pub(super) alias_notes: BTreeMap<String, Vec<String>>,
    pub(super) errors: BTreeMap<String, String>,
    pub(super) generation: u64,
    pub(super) refreshing: bool,
}

impl McpState {
    /// Whether any configured server is used: one that is refused only has a
    /// row that says why, and gives the model nothing to call.
    pub(super) fn has_usable_server(&self) -> bool {
        self.servers.values().any(|cfg| cfg.refusal().is_none())
    }
}

pub(super) type McpClient = RunningService<RoleClient, WorkspaceRoots>;

#[derive(Clone)]
pub(super) struct RefreshJob {
    pub(super) generation: u64,
    pub(super) servers: BTreeMap<String, ServerConfig>,
}

pub(super) struct McpServers {
    runtime: OnceLock<Result<tokio::runtime::Runtime, McpError>>,
    connections: Connections,
    workspace_dirs: Arc<RwLock<Arc<[PathBuf]>>>,
    /// The servers plugins add, when the plugins capability is loaded.
    plugin_servers: RwLock<Option<Arc<dyn PluginMcpServers>>>,
    /// The credential store and what each server's last spawn found in it.
    pub(super) keys: Arc<ServerKeys>,
    tracked_work: TrackedWork,
}

impl McpServers {
    /// The servers of one capability, known to what removes a plugin's folder
    /// ([`capabilities_core::stop_programs_in`]).
    pub(super) fn shared() -> Arc<Self> {
        let servers = Arc::new(Self::new());
        let holder = Arc::downgrade(&servers);
        capabilities_core::register_folder_programs(holder);
        servers
    }

    pub(super) fn new() -> Self {
        Self {
            runtime: OnceLock::new(),
            connections: Connections {
                clients: Mutex::new(BTreeMap::new()),
                serials: AtomicU64::new(0),
                connecting: Mutex::new(BTreeMap::new()),
            },
            workspace_dirs: Arc::new(RwLock::new(Arc::from([]))),
            plugin_servers: RwLock::new(None),
            keys: Arc::default(),
            tracked_work: TrackedWork {
                control: Mutex::new(RefreshControl::default()),
            },
        }
    }

    pub(super) fn set_workspace_dirs(&self, workspace_dirs: Arc<[PathBuf]>) {
        *self.workspace_dirs.write().recover_poisoned() = workspace_dirs;
    }

    pub(super) fn set_plugin_servers(&self, servers: Option<Arc<dyn PluginMcpServers>>) {
        *self.plugin_servers.write().recover_poisoned() = servers;
    }

    /// Every server to run: the ones in `user_cfg`, the config the user wrote, and
    /// the ones plugins add under `applied_cfg`, the config being applied (a
    /// switch or a trust reaches the servers in the rebuild that carries it).
    /// A plugin's server is keyed `<plugin>/<server>`; a user server's name
    /// holds no `/`, so the two never share a key, and what the model calls
    /// each is decided by [`ServerNames`](super::names::ServerNames). A user
    /// server whose name breaks the rule is kept as one that is not used, and
    /// keeps its key: a plugin's server of that key is not started, so what the
    /// user stored under the key (`mcp:<key>:<VAR>`) is never handed to it.
    pub(super) fn server_configs(
        &self,
        user_cfg: &config::Config,
        applied_cfg: &config::Config,
    ) -> BTreeMap<String, ServerConfig> {
        let mut servers = parse_server_configs(user_cfg);
        if !user_cfg.capability_enabled(crate::ID) {
            return servers;
        }
        // Read from the user's own config, which a project never reaches.
        let secret_env = capabilities_core::SecretEnv::of_config(user_cfg);
        let provider = self.plugin_servers.read().recover_poisoned().clone();
        for server in provider
            .iter()
            .flat_map(|plugins| plugins.mcp_servers(applied_cfg))
        {
            let id = server.id();
            if let Some(existing) = servers.get_mut(&id) {
                // A user entry that is not used says it keeps the plugin's
                // server from starting too.
                if let ServerConfig::Refused { reason, .. } = existing {
                    reason.also_keeps(server.name.clone(), server.plugin.clone());
                }
                tracing::warn!(
                    mcp.server = id.as_str(),
                    "a plugin's MCP server has the key of one the user configured: the user's one keeps it"
                );
                continue;
            }
            servers.insert(id, ServerConfig::from_plugin(server));
        }
        servers
            .into_iter()
            .map(|(id, config)| {
                let config = config.with_secret_env(&id, &secret_env);
                (id, config)
            })
            .collect()
    }

    pub(super) fn client_handler(&self) -> WorkspaceRoots {
        WorkspaceRoots {
            workspace_dirs: self.workspace_dirs.clone(),
        }
    }

    pub(super) fn block_on<Fut, T>(&self, future: Fut) -> Result<T, McpError>
    where
        Fut: Future<Output = Result<T, McpError>>,
    {
        self.runtime()?.block_on(future)
    }

    pub(super) fn spawn_background(
        &self,
        future: impl Future<Output = ()> + Send + 'static,
    ) -> Result<(), McpError> {
        let task = self.runtime()?.spawn(future);
        drop(task);
        Ok(())
    }

    fn runtime(&self) -> Result<&tokio::runtime::Runtime, McpError> {
        match self.runtime.get_or_init(|| {
            tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .thread_name("lulu-mcp")
                .build()
                .map_err(|error| McpError::Runtime {
                    error: Arc::new(error),
                })
        }) {
            Ok(runtime) => Ok(runtime),
            Err(error) => Err(error.clone()),
        }
    }

    pub(super) fn runtime_initialized(&self) -> bool {
        self.runtime.get().is_some()
    }
}

impl Drop for McpServers {
    fn drop(&mut self) {
        // `Runtime::drop` blocks while shutting its worker threads down and
        // therefore panics when the last controller reference is released
        // from another Tokio runtime (the normal TUI shutdown path).
        // Background shutdown is explicitly non-blocking and safe there.
        if let Some(Ok(runtime)) = self.runtime.take() {
            runtime.shutdown_background();
        }
    }
}

impl FolderPrograms for McpServers {
    fn stop_in(&self, folder: &Path) {
        if !self.runtime_initialized() {
            return;
        }
        let Ok(folder) = dunce::canonicalize(folder) else {
            return;
        };
        // A thread of its own: the caller may be on another runtime's, which
        // may not block on this one.
        std::thread::scope(|scope| {
            scope.spawn(|| {
                let stopped = self.block_on(async {
                    self.close_in(&folder).await;
                    Ok(())
                });
                if let Err(error) = stopped {
                    tracing::warn!("MCP servers were not stopped: {error}");
                }
            });
        });
    }
}

/// What a test connection to one server found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpTestReport {
    /// How many tools the server lists.
    pub tools: usize,
    /// The server's own name and version, when it gave them.
    pub implementation: Option<String>,
}

#[derive(Default, Clone)]
pub(super) struct ConnectedServer {
    pub(super) protocol_version: Option<String>,
    pub(super) implementation: Option<String>,
}

impl ConnectedServer {
    pub(super) fn from(info: Option<&ServerPeerInfo>) -> Self {
        match info {
            Some(info) => Self {
                protocol_version: Some(info.protocol_version.to_string()),
                // Optional since rmcp 3: a server may omit `serverInfo`.
                implementation: info
                    .server_info
                    .as_ref()
                    .map(|server| format!("{} {}", server.name, server.version)),
            },
            None => Self::default(),
        }
    }
}

/// What lulu is to a server as its MCP client: it answers the server's
/// `roots/list` with the folders the capability is bound to, and names lulu.
#[derive(Clone)]
pub(super) struct WorkspaceRoots {
    workspace_dirs: Arc<RwLock<Arc<[PathBuf]>>>,
}

impl WorkspaceRoots {
    /// The folder a stdio server starts in: the first folder the capability is
    /// bound to, or none when it is bound to none (the process's folder then).
    pub(super) fn workspace_folder(&self) -> Option<PathBuf> {
        self.workspace_dirs
            .read()
            .recover_poisoned()
            .first()
            .cloned()
    }

    pub(super) fn roots(&self) -> Vec<Root> {
        self.workspace_dirs
            .read()
            .recover_poisoned()
            .iter()
            .map(|path| {
                let name = path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .map_or_else(|| path.display().to_string(), str::to_string);
                Root::new(file_uri(path)).with_name(name)
            })
            .collect()
    }
}

impl ClientHandler for WorkspaceRoots {
    fn list_roots(
        &self,
        _context: rmcp::service::RequestContext<RoleClient>,
    ) -> impl Future<Output = Result<ListRootsResult, rmcp::ErrorData>>
           + rmcp::service::MaybeSendFuture
           + '_ {
        std::future::ready(Ok(ListRootsResult::new(self.roots())))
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

#[cfg(test)]
mod connected_server_tests {
    use rmcp::model::{Implementation, ProtocolVersion, ServerCapabilities, ServerPeerInfo};

    use super::ConnectedServer;

    #[test]
    fn names_the_implementation_when_the_server_sends_one() {
        let info = ServerPeerInfo::new(ProtocolVersion::LATEST, ServerCapabilities::default())
            .with_server_info(Implementation::new("fixture", "1.2.3"));
        let server = ConnectedServer::from(Some(&info));
        assert_eq!(server.implementation.as_deref(), Some("fixture 1.2.3"));
        assert_eq!(
            server.protocol_version,
            Some(ProtocolVersion::LATEST.to_string())
        );
    }

    #[test]
    fn leaves_the_implementation_empty_when_server_info_is_omitted() {
        let info = ServerPeerInfo::new(ProtocolVersion::LATEST, ServerCapabilities::default());
        let server = ConnectedServer::from(Some(&info));
        assert_eq!(server.implementation, None);
        assert!(server.protocol_version.is_some());
    }
}
