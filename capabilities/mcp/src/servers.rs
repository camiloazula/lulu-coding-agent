use std::collections::BTreeMap;
use std::future::Future;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock, Weak};
use std::time::Duration;

use capabilities_core::RecoverPoisonedLock;
use rmcp::model::{
    ClientCapabilities, ClientInfo, Implementation, ListRootsResult, Root, RootsCapabilities,
    ServerPeerInfo,
};
use rmcp::service::{Peer, RoleClient, RunningService};
use rmcp::ClientHandler;

use capabilities_core::PluginMcpServers;

use super::error::McpError;
use super::inventory::{DiscoveredTool, PublishedAlias};
use super::secrets::{Held, Keyed, Recheck, SecretRefusal, ServerKeys};
use super::server_config::{file_uri, parse_server_configs, ServerConfig};
use super::transport::{connect_client, timeout_call};
use connections::Connections;
use tracked_work::TrackedWork;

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
    manager: Weak<McpServers>,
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
        let mut refresh = self.tracked_work.control.lock().recover_poisoned();
        refresh.accepting_work = enabled;
        let unchanged = state_store.read().recover_poisoned().servers == servers;
        if !force && unchanged {
            return None;
        }
        Some(Self::begin_refresh_locked(
            &mut refresh,
            state_store,
            servers,
        ))
    }

    pub(super) fn begin_reload(
        &self,
        state_store: &RwLock<McpState>,
        servers: BTreeMap<String, ServerConfig>,
        lifecycle_epoch: u64,
    ) -> Option<RefreshJob> {
        let mut refresh = self.tracked_work.control.lock().recover_poisoned();
        if !refresh.accepting_work || refresh.generation != lifecycle_epoch {
            return None;
        }
        Some(Self::begin_refresh_locked(
            &mut refresh,
            state_store,
            servers,
        ))
    }

    pub(super) fn work_ticket(&self) -> Option<u64> {
        let refresh = self.tracked_work.control.lock().recover_poisoned();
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
        *state_store.write().recover_poisoned() = McpState {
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

    pub(super) fn register_background(
        &self,
        generation: u64,
        cancel: tokio::sync::oneshot::Sender<()>,
        done: tokio::sync::oneshot::Receiver<()>,
    ) -> bool {
        let mut refresh = self.tracked_work.control.lock().recover_poisoned();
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

    fn reserve_operation(&self) -> Result<(u64, u64), McpError> {
        let mut refresh = self.tracked_work.control.lock().recover_poisoned();
        if !refresh.accepting_work {
            return Err(McpError::ShutDown);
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
        let mut refresh = self.tracked_work.control.lock().recover_poisoned();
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
        let mut refresh = self.tracked_work.control.lock().recover_poisoned();
        refresh.operations.remove(&operation_id);
        Self::reap_retired(&mut refresh);
    }

    pub(super) async fn run_tracked<F, Fut, T>(self: Arc<Self>, operation: F) -> Result<T, McpError>
    where
        F: FnOnce(Arc<McpServers>, u64) -> Fut + Send + 'static,
        Fut: Future<Output = Result<T, McpError>> + Send + 'static,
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
            start_rx.await.map_err(|_| McpError::CancelledBeforeStart)?;
            operation(worker_manager, generation).await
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
            Err(error) if error.is_cancelled() => Err(McpError::Cancelled),
            Err(error) => Err(McpError::Worker {
                error: Arc::new(error),
            }),
        }
    }

    pub(super) fn finish_background(&self, generation: u64) {
        let mut refresh = self.tracked_work.control.lock().recover_poisoned();
        if refresh.generation == generation {
            refresh.background = None;
        }
    }

    pub(super) fn cancel_refresh(
        &self,
        state_store: &RwLock<McpState>,
        clear_state: bool,
    ) -> (Vec<tokio::sync::oneshot::Receiver<()>>, Vec<ClientEntry>) {
        let mut refresh = self.tracked_work.control.lock().recover_poisoned();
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
        let clients = std::mem::take(&mut *self.connections.clients.lock().recover_poisoned())
            .into_values()
            .collect();
        let mut state = state_store.write().recover_poisoned();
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
        let mut refresh = self.tracked_work.control.lock().recover_poisoned();
        Self::reap_retired(&mut refresh);
        refresh.background.is_some() || !refresh.retired.is_empty()
    }

    #[cfg(test)]
    pub(super) fn has_active_operations(&self) -> bool {
        !self
            .tracked_work
            .control
            .lock()
            .recover_poisoned()
            .operations
            .is_empty()
    }

    #[cfg(test)]
    pub(super) fn hold_retired_completion(&self) -> tokio::sync::oneshot::Sender<()> {
        let (release, completion) = tokio::sync::oneshot::channel();
        self.tracked_work
            .control
            .lock()
            .recover_poisoned()
            .retired
            .push(completion);
        release
    }

    pub(super) async fn discovery_peer(
        &self,
        server: &str,
        cfg: &ServerConfig,
        generation: u64,
    ) -> Result<Peer<RoleClient>, McpError> {
        self.peer_for_generation(server, cfg, generation).await
    }

    pub(super) async fn peer_for_generation(
        &self,
        server: &str,
        cfg: &ServerConfig,
        generation: u64,
    ) -> Result<Peer<RoleClient>, McpError> {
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
    ) -> Result<Connection, McpError> {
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
            .connections
            .clients
            .lock()
            .recover_poisoned()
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
            self.connections
                .connecting
                .lock()
                .recover_poisoned()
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
    ) -> Result<Connection, McpError> {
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
            let refresh = self.tracked_work.control.lock().recover_poisoned();
            if refresh.accepting_work && refresh.generation == generation {
                let mut clients = self.connections.clients.lock().recover_poisoned();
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
                        serial: self.connections.serials.fetch_add(1, Ordering::Relaxed),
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
        selected.ok_or(McpError::Superseded)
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
    ) -> Result<Peer<RoleClient>, McpError> {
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
            Err(McpError::SecretMissing(Box::new(SecretRefusal {
                id: server.to_owned(),
                name: name.to_owned(),
                plugin: cfg.plugin().map(str::to_owned),
                tool: what.to_owned(),
                missing,
                off: self.keys.off_because(),
                mapped: cfg.secret_env(server),
            })))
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
    ) -> Result<Connection, McpError> {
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
        self.connections
            .clients
            .lock()
            .recover_poisoned()
            .get(server)
            .map(|entry| entry.serial)
    }

    /// Close the running connection to `server` and keep it cached, as a
    /// server that went away leaves it: closed, until the next request finds
    /// it so and connects again.
    #[cfg(test)]
    pub(super) async fn close_and_keep(&self, server: &str) {
        let removed = self
            .connections
            .clients
            .lock()
            .recover_poisoned()
            .remove(server);
        let Some(mut entry) = removed else {
            return;
        };
        let _ = entry
            .client
            .close_with_timeout(Duration::from_secs(2))
            .await;
        self.connections
            .clients
            .lock()
            .recover_poisoned()
            .insert(server.to_string(), entry);
    }

    /// Close the connection to `server` when it is still the one `serial`
    /// names, so the next request starts the server again. A connection a
    /// concurrent request made since is left alone.
    async fn evict(&self, server: &str, serial: u64) {
        let entry = {
            let mut clients = self.connections.clients.lock().recover_poisoned();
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
    ) -> Result<Option<Connection>, McpError> {
        let refresh = self.tracked_work.control.lock().recover_poisoned();
        if !refresh.accepting_work || refresh.generation != generation {
            return Err(McpError::Superseded);
        }
        let clients = self.connections.clients.lock().recover_poisoned();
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
            let refresh = self.tracked_work.control.lock().recover_poisoned();
            if refresh.generation != generation {
                return false;
            }
            let mut clients = self.connections.clients.lock().recover_poisoned();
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
        self.connections
            .clients
            .lock()
            .recover_poisoned()
            .iter()
            .filter(|(_, entry)| !entry.client.is_closed())
            .map(|(id, entry)| {
                let info = entry.client.peer().peer_info();
                (id.clone(), ConnectedServer::from(info.as_deref()))
            })
            .collect()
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

pub(super) async fn close_entries(entries: Vec<ClientEntry>) {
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
