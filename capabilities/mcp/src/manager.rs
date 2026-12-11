use std::collections::BTreeMap;
use std::future::Future;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError, RwLock, Weak};
use std::time::Duration;

use rmcp::model::{
    ClientCapabilities, ClientInfo, Implementation, ListRootsResult, Root, RootsCapabilities,
    ServerPeerInfo,
};
use rmcp::service::{Peer, RoleClient, RunningService};
use rmcp::ClientHandler;

use capabilities_core::{McpServerStatus, PluginMcpServers};

use super::images::DEFAULT_MAX_IMAGE_BYTES;
use super::secrets::{Held, Keyed, Recheck, ServerKeys};
use super::server_config::{file_uri, parse_server_configs};
use super::transport::{connect_client, refresh_inventory, run_mcp_on_manager, timeout_call};
use super::{
    DiscoveredTool, Inventory, McpCapability, PublishedAlias, ServerConfig, MCP_CAPABILITY,
};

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

impl Default for McpCapability {
    fn default() -> Self {
        Self {
            state: Arc::new(RwLock::new(McpState::default())),
            manager: Arc::new(McpManager::new()),
            max_image_bytes: Arc::new(AtomicU64::new(DEFAULT_MAX_IMAGE_BYTES)),
        }
    }
}

pub(super) type McpClient = RunningService<RoleClient, LuluClientHandler>;

pub(super) struct ClientEntry {
    config: ServerConfig,
    client: McpClient,
    /// What the spawn that made this connection read from the credential
    /// store: its own, so a later spawn of the same server never speaks for
    /// it.
    keyed: Keyed,
    /// Which connection this is, so a call that judged it stale closes it
    /// and never the fresh one a concurrent call made.
    serial: u64,
}

/// A connection to one server, as a request uses it.
pub(super) struct Connection {
    peer: Peer<RoleClient>,
    keyed: Keyed,
    serial: u64,
}

impl Connection {
    fn of(entry: &ClientEntry) -> Self {
        Self {
            peer: entry.client.peer().clone(),
            keyed: entry.keyed.clone(),
            serial: entry.serial,
        }
    }
}

#[derive(Default)]
struct RefreshControl {
    generation: u64,
    background: Option<BackgroundRefresh>,
    retired: Vec<tokio::sync::oneshot::Receiver<()>>,
    operations: BTreeMap<u64, ActiveOperation>,
    next_operation_id: u64,
    /// Defaults closed: stable frontend handles also exist while MCP is
    /// disabled, and only enabled bundle configuration opens admission.
    accepting_work: bool,
}

struct BackgroundRefresh {
    cancel: tokio::sync::oneshot::Sender<()>,
    done: tokio::sync::oneshot::Receiver<()>,
}

struct ActiveOperation {
    abort: tokio::task::AbortHandle,
    done: tokio::sync::oneshot::Receiver<()>,
}

struct OperationCompletion {
    manager: Weak<McpManager>,
    operation_id: u64,
    done: Option<tokio::sync::oneshot::Sender<()>>,
}

struct AbortOnDrop {
    abort: Option<tokio::task::AbortHandle>,
}

impl AbortOnDrop {
    fn new(abort: tokio::task::AbortHandle) -> Self {
        Self { abort: Some(abort) }
    }

    fn disarm(&mut self) {
        self.abort = None;
    }
}

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        if let Some(abort) = self.abort.take() {
            abort.abort();
        }
    }
}

impl Drop for OperationCompletion {
    fn drop(&mut self) {
        if let Some(manager) = self.manager.upgrade() {
            manager.finish_operation(self.operation_id);
        }
        // This is deliberately last: a shutdown that owns the corresponding
        // receiver does not resume until the task has finished all lifecycle
        // bookkeeping as well as the remote operation itself.
        if let Some(done) = self.done.take() {
            let _ = done.send(());
        }
    }
}

#[derive(Clone)]
pub(super) struct RefreshJob {
    generation: u64,
    servers: BTreeMap<String, ServerConfig>,
}

pub(super) struct McpManager {
    runtime: OnceLock<Result<tokio::runtime::Runtime, String>>,
    clients: Mutex<BTreeMap<String, ClientEntry>>,
    workspace_dirs: Arc<RwLock<Arc<[PathBuf]>>>,
    /// The servers plugins add, when the plugins capability is loaded.
    plugin_servers: RwLock<Option<Arc<dyn PluginMcpServers>>>,
    /// The credential store and what each server's last spawn found in it.
    pub(super) keys: Arc<ServerKeys>,
    /// The serial of the next connection made.
    serials: AtomicU64,
    /// One lock per server, held while a request connects to it (at first,
    /// or again for a key that changed): concurrent requests start it once.
    connecting: Mutex<BTreeMap<String, Arc<tokio::sync::Mutex<()>>>>,
    refresh: Mutex<RefreshControl>,
}

impl McpManager {
    pub(super) fn new() -> Self {
        Self {
            runtime: OnceLock::new(),
            clients: Mutex::new(BTreeMap::new()),
            workspace_dirs: Arc::new(RwLock::new(Arc::from([]))),
            plugin_servers: RwLock::new(None),
            keys: Arc::default(),
            serials: AtomicU64::new(0),
            connecting: Mutex::new(BTreeMap::new()),
            refresh: Mutex::new(RefreshControl::default()),
        }
    }

    pub(super) fn set_workspace_dirs(&self, workspace_dirs: Arc<[PathBuf]>) {
        *self
            .workspace_dirs
            .write()
            .unwrap_or_else(PoisonError::into_inner) = workspace_dirs;
    }

    pub(super) fn set_plugin_servers(&self, servers: Option<Arc<dyn PluginMcpServers>>) {
        *self
            .plugin_servers
            .write()
            .unwrap_or_else(PoisonError::into_inner) = servers;
    }

    /// Every server to run: the ones in `user`, the config the user wrote, and
    /// the ones plugins add under `applied`, the config being applied (a
    /// switch or a trust reaches the servers in the rebuild that carries it).
    /// A plugin's server is keyed `<plugin>/<server>`; a user server's name
    /// holds no `/`, so the two never share a key, and what the model calls
    /// each is decided by [`ServerNames`](super::names::ServerNames). A user
    /// server whose name breaks the rule is kept as one that is not used, and
    /// keeps its key: a plugin's server of that key is not started, so what the
    /// user stored under the key (`mcp:<key>:<VAR>`) is never handed to it.
    pub(super) fn server_configs(
        &self,
        user: &config::Config,
        applied: &config::Config,
    ) -> BTreeMap<String, ServerConfig> {
        let mut servers = parse_server_configs(user);
        if !user.capability_enabled(MCP_CAPABILITY) {
            return servers;
        }
        // Read from the user's own config, which a project never reaches.
        let secret_env = capabilities_core::SecretEnv::of_config(user);
        let provider = self
            .plugin_servers
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        for server in provider
            .iter()
            .flat_map(|plugins| plugins.mcp_servers(applied))
        {
            let id = server.id();
            if let Some(existing) = servers.get_mut(&id) {
                // A user entry that is not used says it keeps the plugin's
                // server from starting too.
                if let ServerConfig::Refused { reason, .. } = existing {
                    *reason = format!(
                        "{reason}; it also keeps the server {:?} of the plugin {:?} from starting",
                        server.name, server.plugin
                    );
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

    pub(super) fn client_handler(&self) -> LuluClientHandler {
        LuluClientHandler {
            workspace_dirs: self.workspace_dirs.clone(),
        }
    }

    pub(super) fn block_on<Fut, T>(&self, fut: Fut) -> Result<T, String>
    where
        Fut: Future<Output = Result<T, String>>,
    {
        self.runtime()?.block_on(fut)
    }

    fn spawn_background(
        &self,
        future: impl Future<Output = ()> + Send + 'static,
    ) -> Result<(), String> {
        let task = self.runtime()?.spawn(future);
        drop(task);
        Ok(())
    }

    fn runtime(&self) -> Result<&tokio::runtime::Runtime, String> {
        match self.runtime.get_or_init(|| {
            tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .thread_name("lulu-mcp")
                .build()
                .map_err(|error| format!("failed to initialize MCP runtime: {error}"))
        }) {
            Ok(runtime) => Ok(runtime),
            Err(error) => Err(error.clone()),
        }
    }

    pub(super) fn runtime_initialized(&self) -> bool {
        self.runtime.get().is_some()
    }

    pub(super) fn begin_configure(
        &self,
        state_store: &RwLock<McpState>,
        servers: BTreeMap<String, ServerConfig>,
        enabled: bool,
        force: bool,
    ) -> Option<RefreshJob> {
        // Publication and generation advancement share this lock. That makes
        // concurrent configure/reload calls linearizable: an older caller can
        // never publish its config after a newer generation has started.
        let mut refresh = self.refresh.lock().unwrap_or_else(PoisonError::into_inner);
        refresh.accepting_work = enabled;
        let unchanged = state_store
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .servers
            == servers;
        if !force && unchanged {
            return None;
        }
        Some(Self::begin_refresh_locked(
            &mut refresh,
            state_store,
            servers,
        ))
    }

    fn begin_reload(
        &self,
        state_store: &RwLock<McpState>,
        servers: BTreeMap<String, ServerConfig>,
        lifecycle_epoch: u64,
    ) -> Option<RefreshJob> {
        let mut refresh = self.refresh.lock().unwrap_or_else(PoisonError::into_inner);
        if !refresh.accepting_work || refresh.generation != lifecycle_epoch {
            return None;
        }
        Some(Self::begin_refresh_locked(
            &mut refresh,
            state_store,
            servers,
        ))
    }

    fn work_ticket(&self) -> Option<u64> {
        let refresh = self.refresh.lock().unwrap_or_else(PoisonError::into_inner);
        refresh.accepting_work.then_some(refresh.generation)
    }

    fn begin_refresh_locked(
        refresh: &mut RefreshControl,
        state_store: &RwLock<McpState>,
        servers: BTreeMap<String, ServerConfig>,
    ) -> RefreshJob {
        if let Some(background) = refresh.background.take() {
            Self::retire_background(refresh, background);
        }
        Self::retire_operations(refresh);
        refresh.generation = refresh.generation.wrapping_add(1).max(1);
        let generation = refresh.generation;
        *state_store.write().unwrap_or_else(PoisonError::into_inner) = McpState {
            refreshing: true,
            servers: servers.clone(),
            tools: Vec::new(),
            aliases: Vec::new(),
            alias_notes: BTreeMap::new(),
            errors: BTreeMap::new(),
            generation,
        };
        RefreshJob {
            generation,
            servers,
        }
    }

    fn register_background(
        &self,
        generation: u64,
        cancel: tokio::sync::oneshot::Sender<()>,
        done: tokio::sync::oneshot::Receiver<()>,
    ) -> bool {
        let mut refresh = self.refresh.lock().unwrap_or_else(PoisonError::into_inner);
        if refresh.generation == generation {
            let background = BackgroundRefresh { cancel, done };
            if let Some(previous) = refresh.background.replace(background) {
                Self::retire_background(&mut refresh, previous);
            }
            true
        } else {
            // A newer configure won the race between spawning this task and
            // registering its cancellation handle. Retain its completion so a
            // later shutdown still joins this stale generation.
            Self::retire_background(&mut refresh, BackgroundRefresh { cancel, done });
            false
        }
    }

    fn retire_background(refresh: &mut RefreshControl, background: BackgroundRefresh) {
        let _ = background.cancel.send(());
        Self::reap_retired(refresh);
        refresh.retired.push(background.done);
    }

    fn reap_retired(refresh: &mut RefreshControl) {
        refresh.retired.retain_mut(|completion| {
            matches!(
                completion.try_recv(),
                Err(tokio::sync::oneshot::error::TryRecvError::Empty)
            )
        });
    }

    fn retire_operations(refresh: &mut RefreshControl) {
        Self::reap_retired(refresh);
        for operation in std::mem::take(&mut refresh.operations).into_values() {
            operation.abort.abort();
            refresh.retired.push(operation.done);
        }
    }

    fn reserve_operation(&self) -> Result<(u64, u64), String> {
        let mut refresh = self.refresh.lock().unwrap_or_else(PoisonError::into_inner);
        if !refresh.accepting_work {
            return Err("MCP capability is shut down".to_string());
        }
        refresh.next_operation_id = refresh.next_operation_id.wrapping_add(1).max(1);
        Ok((refresh.generation, refresh.next_operation_id))
    }

    fn register_operation(
        &self,
        generation: u64,
        operation_id: u64,
        operation: ActiveOperation,
    ) -> bool {
        let mut refresh = self.refresh.lock().unwrap_or_else(PoisonError::into_inner);
        if refresh.accepting_work && refresh.generation == generation {
            refresh.operations.insert(operation_id, operation);
            true
        } else {
            // The start gate means no MCP work has run yet. Abort the private
            // runtime task and retain its completion until its drop guard has
            // observed cancellation.
            operation.abort.abort();
            Self::reap_retired(&mut refresh);
            refresh.retired.push(operation.done);
            false
        }
    }

    fn finish_operation(&self, operation_id: u64) {
        let mut refresh = self.refresh.lock().unwrap_or_else(PoisonError::into_inner);
        refresh.operations.remove(&operation_id);
        Self::reap_retired(&mut refresh);
    }

    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    pub(super) async fn run_tracked<F, Fut, T>(self: Arc<Self>, f: F) -> Result<T, String>
    where
        F: FnOnce(Arc<McpManager>, u64) -> Fut + Send + 'static,
        Fut: Future<Output = Result<T, String>> + Send + 'static,
        T: Send + 'static,
    {
        let (generation, operation_id) = self.reserve_operation()?;
        let (start_tx, start_rx) = tokio::sync::oneshot::channel();
        let (done_tx, done_rx) = tokio::sync::oneshot::channel();
        let completion = OperationCompletion {
            manager: Arc::downgrade(&self),
            operation_id,
            done: Some(done_tx),
        };
        let worker_manager = self.clone();
        let task = self.runtime()?.spawn(async move {
            // Constructed before spawn, this guard is dropped even if lifecycle
            // cancellation aborts the task before its first poll.
            let _completion = completion;
            start_rx
                .await
                .map_err(|_| "MCP operation cancelled before start".to_string())?;
            f(worker_manager, generation).await
        });
        // Tokio detaches a task when its JoinHandle is dropped. A turn-level
        // cancellation must abort the remote MCP request instead of allowing
        // a possibly mutating call to continue until its timeout.
        let mut abort_on_drop = AbortOnDrop::new(task.abort_handle());
        let registered = self.register_operation(
            generation,
            operation_id,
            ActiveOperation {
                abort: task.abort_handle(),
                done: done_rx,
            },
        );
        if registered {
            let _ = start_tx.send(());
        }
        let result = task.await;
        abort_on_drop.disarm();
        match result {
            Ok(result) => result,
            Err(error) if error.is_cancelled() => {
                Err("MCP operation cancelled by lifecycle change".to_string())
            }
            Err(error) => Err(format!("MCP worker failed: {error}")),
        }
    }

    fn finish_background(&self, generation: u64) {
        let mut refresh = self.refresh.lock().unwrap_or_else(PoisonError::into_inner);
        if refresh.generation == generation {
            refresh.background = None;
        }
    }

    fn cancel_refresh(
        &self,
        state_store: &RwLock<McpState>,
        clear_state: bool,
    ) -> (Vec<tokio::sync::oneshot::Receiver<()>>, Vec<ClientEntry>) {
        let mut refresh = self.refresh.lock().unwrap_or_else(PoisonError::into_inner);
        Self::retire_operations(&mut refresh);
        Self::reap_retired(&mut refresh);
        let mut completions = std::mem::take(&mut refresh.retired);
        if let Some(background) = refresh.background.take() {
            let _ = background.cancel.send(());
            completions.push(background.done);
        }
        if clear_state {
            refresh.accepting_work = false;
        }
        refresh.generation = refresh.generation.wrapping_add(1).max(1);
        // Detach exactly the connections owned by the generation being
        // cancelled while the refresh gate still excludes new adoption. A
        // non-shutdown disconnect reopens immediately at the new generation;
        // those successor connections must not be swept up after we await old
        // operation completion below.
        let clients =
            std::mem::take(&mut *self.clients.lock().unwrap_or_else(PoisonError::into_inner))
                .into_values()
                .collect();
        let mut state = state_store.write().unwrap_or_else(PoisonError::into_inner);
        if clear_state {
            *state = McpState {
                generation: refresh.generation,
                ..McpState::default()
            };
        } else {
            state.generation = refresh.generation;
            state.refreshing = false;
        }
        (completions, clients)
    }

    #[cfg(test)]
    pub(super) fn has_background_refresh(&self) -> bool {
        let mut refresh = self.refresh.lock().unwrap_or_else(PoisonError::into_inner);
        Self::reap_retired(&mut refresh);
        refresh.background.is_some() || !refresh.retired.is_empty()
    }

    #[cfg(test)]
    pub(super) fn has_active_operations(&self) -> bool {
        !self
            .refresh
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .operations
            .is_empty()
    }

    #[cfg(test)]
    pub(super) fn hold_retired_completion(&self) -> tokio::sync::oneshot::Sender<()> {
        let (release, completion) = tokio::sync::oneshot::channel();
        self.refresh
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retired
            .push(completion);
        release
    }

    pub(super) async fn discovery_peer(
        &self,
        server: &str,
        cfg: &ServerConfig,
        generation: u64,
    ) -> Result<Peer<RoleClient>, String> {
        self.peer_for_generation(server, cfg, generation).await
    }

    pub(super) async fn peer_for_generation(
        &self,
        server: &str,
        cfg: &ServerConfig,
        generation: u64,
    ) -> Result<Peer<RoleClient>, String> {
        self.connection(server, cfg, generation)
            .await
            .map(|connection| connection.peer)
    }

    /// The connection to `server`, connecting when there is none, with what
    /// the spawn that made it read from the credential store. One request at
    /// a time per server connects, so requests that find none at once (a
    /// call beside discovery, two calls after a restart) start it once.
    async fn connection(
        &self,
        server: &str,
        cfg: &ServerConfig,
        generation: u64,
    ) -> Result<Connection, String> {
        if let Some(cached) = self.cached_connection(server, cfg, generation)? {
            return Ok(cached);
        }
        let lock = self.connect_lock(server);
        let _connecting = lock.lock().await;
        if let Some(cached) = self.cached_connection(server, cfg, generation)? {
            return Ok(cached);
        }
        self.warn_if_dropped(server, cfg);
        self.connect_new(server, cfg, generation).await
    }

    /// Say it when the cached connection to a server is closed and a new one
    /// is about to replace it: the server went away mid-session. For an HTTP
    /// server the transport worker's own `ERROR` is kept out of the log (see
    /// `telemetry`), so this is the one line that says so; a stdio server's
    /// drop is said the same way. Called with the server's connect lock held,
    /// so it is said once per reconnect.
    fn warn_if_dropped(&self, server: &str, cfg: &ServerConfig) {
        let dropped = self
            .clients
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(server)
            .is_some_and(|entry| entry.config == *cfg && entry.client.is_closed());
        if dropped {
            let mut address = cfg.address();
            redaction::scrub_text(&mut address);
            tracing::warn!(
                mcp.server = server,
                address = address.as_str(),
                "MCP server {server} ({address}) dropped its connection; connecting again"
            );
        }
    }

    /// The lock one server's connects take.
    fn connect_lock(&self, server: &str) -> Arc<tokio::sync::Mutex<()>> {
        Arc::clone(
            self.connecting
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .entry(server.to_owned())
                .or_default(),
        )
    }

    /// Connect to `server` and keep the connection, with its connect lock
    /// held ([`Self::connect_lock`]).
    async fn connect_new(
        &self,
        server: &str,
        cfg: &ServerConfig,
        generation: u64,
    ) -> Result<Connection, String> {
        // Bound the connect + MCP initialize handshake by the server's startup
        // timeout. Without this a server that spawns but never completes
        // initialize (a hung stdio child, a stalled HTTP endpoint) blocks
        // forever. Startup discovery is detached from bundle construction, but
        // explicit reload and direct tool calls still await this operation.
        let handler = self.client_handler();
        let (client, keyed) = timeout_call(
            cfg.startup_timeout(),
            connect_client(server, cfg, handler, &self.keys, true),
        )
        .await?;
        let mut pending_client = Some(client);
        let mut selected = None;
        let mut displaced_client = None;
        // Generation and insertion are checked under the same control lock
        // used by configure/shutdown. Either adoption happens first and
        // teardown removes it, or the lifecycle epoch advances first and this
        // stale pending service is closed below without ever entering cache.
        {
            let refresh = self.refresh.lock().unwrap_or_else(PoisonError::into_inner);
            if refresh.accepting_work && refresh.generation == generation {
                let mut clients = self.clients.lock().unwrap_or_else(PoisonError::into_inner);
                if let Some(entry) = clients
                    .get(server)
                    .filter(|entry| entry.config == *cfg && !entry.client.is_closed())
                {
                    // Another spawn won: its connection, with what it found.
                    self.keys.record(server, &entry.keyed);
                    selected = Some(Connection::of(entry));
                } else if let Some(client) = pending_client.take() {
                    self.keys.record(server, &keyed);
                    let entry = ClientEntry {
                        config: cfg.clone(),
                        client,
                        keyed,
                        serial: self.serials.fetch_add(1, Ordering::Relaxed),
                    };
                    selected = Some(Connection::of(&entry));
                    displaced_client = clients.insert(server.to_string(), entry);
                }
            }
        }
        if let Some(mut client) = pending_client {
            let _ = client.close_with_timeout(Duration::from_secs(2)).await;
        }
        if let Some(mut entry) = displaced_client {
            let _ = entry
                .client
                .close_with_timeout(Duration::from_secs(2))
                .await;
        }
        selected.ok_or_else(|| "MCP operation superseded by lifecycle change".to_string())
    }

    /// The peer of `server` for a request `what` (a tool call, a resource
    /// read, a prompt) that may reach the server's vendor, on a connection
    /// whose keys are the ones the credential store holds now.
    ///
    /// The store is read again for each entry the connection was made with:
    /// when one differs (a key changed, one was set, one was forgotten) the
    /// server is started again with what the store holds now. A read that
    /// fails or does not answer in time keeps the running connection. Then a
    /// required secret that connection's spawn did not find refuses the
    /// request before it reaches the server. The keys judged are always the
    /// connection's own.
    pub(super) async fn keyed_peer(
        &self,
        server: &str,
        name: &str,
        cfg: &ServerConfig,
        generation: u64,
        what: &str,
    ) -> Result<Peer<RoleClient>, String> {
        let mut connection = self.connection(server, cfg, generation).await?;
        if let Recheck::Changed(now) = self.keys.recheck(server, &connection.keyed.held).await {
            connection = self
                .restart_for_keys(server, cfg, generation, connection.serial, &now)
                .await?;
        }
        let missing = crate::secrets::missing(&connection.keyed.found);
        if missing.is_empty() {
            Ok(connection.peer)
        } else {
            Err(crate::secrets::refusal(
                server,
                name,
                cfg.plugin(),
                what,
                &missing,
                self.keys.off_because().as_deref(),
                &cfg.secret_env(server),
            ))
        }
    }

    /// A connection to `server` in place of the one `stale` names, whose keys
    /// differ from what the store holds `now`: that one is closed, if it
    /// still runs, and the server started again. When another connection
    /// runs instead (a concurrent request already started the server again)
    /// it is used, never closed: it was started after this request judged
    /// `stale`, and closing it would cut that request's call. It holds the
    /// server's connect lock, so concurrent requests start the server once.
    pub(super) async fn restart_for_keys(
        &self,
        server: &str,
        cfg: &ServerConfig,
        generation: u64,
        stale: u64,
        now: &Held,
    ) -> Result<Connection, String> {
        let lock = self.connect_lock(server);
        let _connecting = lock.lock().await;
        if let Some(running) = self.cached_connection(server, cfg, generation)? {
            if running.serial != stale {
                if running.keyed.held != *now {
                    // Changed again since, or its spawn could not read the
                    // store: the next request reads it again.
                    tracing::debug!(
                        mcp.server = server,
                        "another request started the MCP server again; this request uses that connection"
                    );
                }
                return Ok(running);
            }
            self.evict(server, running.serial).await;
        }
        self.connect_new(server, cfg, generation).await
    }

    /// The serial of the connection to `server` that runs now.
    #[cfg(test)]
    pub(super) fn running_serial(&self, server: &str) -> Option<u64> {
        self.clients
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(server)
            .map(|entry| entry.serial)
    }

    /// Close the running connection to `server` and keep it cached, as a
    /// server that went away leaves it: closed, until the next request finds
    /// it so and connects again.
    #[cfg(test)]
    pub(super) async fn close_and_keep(&self, server: &str) {
        let removed = self
            .clients
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(server);
        let Some(mut entry) = removed else {
            return;
        };
        let _ = entry
            .client
            .close_with_timeout(Duration::from_secs(2))
            .await;
        self.clients
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(server.to_string(), entry);
    }

    /// Close the connection to `server` when it is still the one `serial`
    /// names, so the next request starts the server again. A connection a
    /// concurrent request made since is left alone.
    async fn evict(&self, server: &str, serial: u64) {
        let entry = {
            let mut clients = self.clients.lock().unwrap_or_else(PoisonError::into_inner);
            if clients
                .get(server)
                .is_some_and(|entry| entry.serial == serial)
            {
                clients.remove(server)
            } else {
                None
            }
        };
        if let Some(entry) = entry {
            close_entries(vec![entry]).await;
        }
    }

    fn cached_connection(
        &self,
        server: &str,
        cfg: &ServerConfig,
        generation: u64,
    ) -> Result<Option<Connection>, String> {
        let refresh = self.refresh.lock().unwrap_or_else(PoisonError::into_inner);
        if !refresh.accepting_work || refresh.generation != generation {
            return Err("MCP operation superseded by lifecycle change".to_string());
        }
        let clients = self.clients.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(entry) = clients.get(server) else {
            return Ok(None);
        };
        if entry.config != *cfg || entry.client.is_closed() {
            return Ok(None);
        }
        Ok(Some(Connection::of(entry)))
    }

    pub(super) async fn reconcile(
        &self,
        servers: &BTreeMap<String, ServerConfig>,
        generation: u64,
    ) -> bool {
        let stale: Vec<ClientEntry> = {
            // Protect cache mutation with the same generation lock as client
            // adoption. A cancelled old refresh must not remove connections
            // established for a newer configuration.
            let refresh = self.refresh.lock().unwrap_or_else(PoisonError::into_inner);
            if refresh.generation != generation {
                return false;
            }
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
        true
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

impl Drop for McpManager {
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

async fn close_entries(entries: Vec<ClientEntry>) {
    let mut pending = tokio::task::JoinSet::new();
    for mut entry in entries {
        pending.spawn(async move {
            let _ = Box::pin(entry.client.close_with_timeout(Duration::from_secs(2))).await;
        });
    }
    // Every service has its own two-second close timeout and all run together,
    // so teardown remains below the agent's ten-second capability deadline
    // regardless of how many MCP servers were configured.
    while pending.join_next().await.is_some() {
        // Join errors only mean one close worker failed; shutdown is best-effort
        // per service and the remaining workers must still be drained.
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
                .await?;
                let peer = client.peer().clone();
                let implementation =
                    ConnectedServer::from(peer.peer_info().as_deref()).implementation;
                let listed = timeout_call(server.startup_timeout(), peer.list_all_tools()).await;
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
        let state = self.state.read().unwrap_or_else(PoisonError::into_inner);
        let connected = self.manager.connection_snapshot();
        let names = super::names::ServerNames::of(&state.servers);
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
        let servers = if cfg.capability_enabled(MCP_CAPABILITY) {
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

#[cfg(test)]
pub(super) fn configure_mcp_state(
    cfg: &config::Config,
    manager: Arc<McpManager>,
    state_store: Arc<RwLock<McpState>>,
    force: bool,
) {
    configure_mcp_state_applying(cfg, cfg, manager, state_store, force);
}

/// [`configure_mcp_state`] for servers written in `user` and plugins' servers
/// decided by `applied`, the config the rebuild applies.
pub(super) fn configure_mcp_state_applying(
    applied: &config::Config,
    cfg: &config::Config,
    manager: Arc<McpManager>,
    state_store: Arc<RwLock<McpState>>,
    force: bool,
) {
    if cfg.capability_enabled(MCP_CAPABILITY) {
        let servers = manager.server_configs(cfg, applied);
        schedule_refresh(manager, state_store, servers, true, force);
    } else {
        schedule_refresh(manager, state_store, BTreeMap::new(), false, force);
    }
}

fn schedule_refresh(
    manager: Arc<McpManager>,
    state_store: Arc<RwLock<McpState>>,
    servers: BTreeMap<String, ServerConfig>,
    enabled: bool,
    force: bool,
) {
    // Skip re-discovery on config-unchanged rebuilds. `Capability::configure`
    // runs on every bundle rebuild (model switch, thinking change, ...); without
    // this guard each one would restart background discovery. Explicit test and
    // maintenance paths may pass `force`; `/mcp` reload uses the awaited path
    // below so its subsequent bundle rebuild receives the completed inventory.
    let Some(job) = manager.begin_configure(&state_store, servers, enabled, force) else {
        return;
    };
    if let Ok(completed) = spawn_refresh_job(manager, state_store, job) {
        // Configure is deliberately detached. The manager retains the
        // cancellation handle; dropping only this observer leaves the refresh
        // running.
        drop(completed);
    }
}

fn spawn_refresh_job(
    manager: Arc<McpManager>,
    state_store: Arc<RwLock<McpState>>,
    job: RefreshJob,
) -> Result<tokio::sync::oneshot::Receiver<bool>, String> {
    let generation = job.generation;
    let worker_manager = manager.clone();
    let worker_state = state_store.clone();
    let worker_job = job.clone();
    // The start gate prevents a fast refresh (for example an invalid command)
    // from completing before its cancellation handle has been registered. Without
    // this ordering, completion could clear an empty slot and registration
    // would then leave a finished task recorded as active.
    let (start_tx, start_rx) = tokio::sync::oneshot::channel();
    let (cancel_tx, cancel_rx) = tokio::sync::oneshot::channel();
    let (done_tx, done_rx) = tokio::sync::oneshot::channel();
    let (published_tx, published_rx) = tokio::sync::oneshot::channel();
    let spawn_result = manager.spawn_background(async move {
        // The receiver treats both send and sender-drop as completion. Keeping
        // this sender in the task means aborting the task is also observable by
        // an awaited shutdown, even if cancellation happens before first poll.
        let _completion = done_tx;
        if start_rx.await.is_err() {
            return;
        }
        let result = refresh_inventory(
            worker_manager.clone(),
            worker_job.servers.clone(),
            worker_job.generation,
            cancel_rx,
        )
        .await;
        let published = result
            .is_some_and(|result| publish_refresh_result(&worker_state, &worker_job, Ok(result)));
        // Clear the registered task before waking an explicit reload waiter.
        // Sending first lets that waiter rebuild its wrapper snapshot while
        // this completed generation is still recorded as active.
        worker_manager.finish_background(worker_job.generation);
        let _ = published_tx.send(published);
    });
    match spawn_result {
        Ok(()) => {
            if manager.register_background(generation, cancel_tx, done_rx) {
                let _ = start_tx.send(());
            }
            Ok(published_rx)
        }
        Err(error) => {
            manager.finish_background(generation);
            publish_refresh_result(&state_store, &job, Err(error.clone()));
            Err(error)
        }
    }
}

async fn refresh_mcp_state(
    servers: BTreeMap<String, ServerConfig>,
    manager: Arc<McpManager>,
    state_store: Arc<RwLock<McpState>>,
    lifecycle_epoch: u64,
) {
    let Some(job) = manager.begin_reload(&state_store, servers, lifecycle_epoch) else {
        tracing::debug!("ignoring MCP reload after capability shutdown");
        return;
    };
    if let Ok(completed) = spawn_refresh_job(manager, state_store, job) {
        // A shutdown/configure cancellation drops the sender. Either outcome
        // means this reload no longer owns publishable inventory.
        let _ = completed.await;
    }
}

pub(super) fn publish_refresh_result(
    state_store: &RwLock<McpState>,
    job: &RefreshJob,
    result: Result<Inventory, String>,
) -> bool {
    let mut state = state_store.write().unwrap_or_else(PoisonError::into_inner);
    if state.generation != job.generation || state.servers != job.servers {
        tracing::debug!(
            mcp.generation = job.generation,
            "discarding stale MCP discovery result"
        );
        return false;
    }
    match result {
        Ok(inventory) => {
            // Said here, once the result is known to be current: a discovery
            // that a newer configuration replaced says nothing of a server
            // that may be up. A server that is not used (its config is refused)
            // is the config's own finding, said where it is read.
            let names = super::names::ServerNames::of(&job.servers);
            for (id, error) in &inventory.errors {
                if let Some(cfg) = job.servers.get(id).filter(|cfg| cfg.refusal().is_none()) {
                    super::transport::warn_unavailable(
                        names.name_of(id),
                        &cfg.address(),
                        &cfg.with_address_shown(error),
                    );
                }
            }
            state.tools = inventory.tools;
            state.aliases = inventory.aliases;
            state.alias_notes = inventory.alias_notes;
            state.errors = inventory.errors;
        }
        Err(error) => {
            state.tools.clear();
            state.aliases.clear();
            state.alias_notes.clear();
            state.errors = BTreeMap::from([("*".to_string(), error)]);
        }
    }
    state.refreshing = false;
    true
}

#[derive(Default, Clone)]
pub(super) struct ConnectedServer {
    pub(super) protocol_version: Option<String>,
    pub(super) implementation: Option<String>,
}

impl ConnectedServer {
    fn from(info: Option<&ServerPeerInfo>) -> Self {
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

#[derive(Clone)]
pub(super) struct LuluClientHandler {
    workspace_dirs: Arc<RwLock<Arc<[PathBuf]>>>,
}

impl LuluClientHandler {
    /// The folder a stdio server starts in: the first folder the capability is
    /// bound to, or none when it is bound to none (the process's folder then).
    pub(super) fn workspace_folder(&self) -> Option<PathBuf> {
        self.workspace_dirs
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .first()
            .cloned()
    }

    pub(super) fn roots(&self) -> Vec<Root> {
        self.workspace_dirs
            .read()
            .unwrap_or_else(PoisonError::into_inner)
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

impl ClientHandler for LuluClientHandler {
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
