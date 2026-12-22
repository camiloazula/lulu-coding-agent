//! The servers' connections: each server's client, the serial of the next
//! connection, and the lock a request holds while it connects.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use capabilities_core::RecoverPoisonedLock;
use rmcp::service::{Peer, RoleClient};

use crate::error::McpError;
use crate::secrets::{Held, Keyed, Recheck, SecretRefusal};
use crate::server_config::ServerConfig;
use crate::transport::{connect_client, timeout_call};

use super::{ConnectedServer, McpClient, McpServers};

/// The connections of [`McpServers`](super::McpServers): each lock its own,
/// taken where it was before it was a part.
pub(super) struct Connections {
    pub(super) clients: Mutex<BTreeMap<String, ClientEntry>>,
    /// The serial of the next connection made.
    pub(super) serials: AtomicU64,
    /// One lock per server, held while a request connects to it (at first,
    /// or again for a key that changed): concurrent requests start it once.
    pub(super) connecting: Mutex<BTreeMap<String, Arc<tokio::sync::Mutex<()>>>>,
}

pub(crate) struct ClientEntry {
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
pub(crate) struct Connection {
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

impl McpServers {
    pub(crate) async fn discovery_peer(
        &self,
        server: &str,
        cfg: &ServerConfig,
        generation: u64,
    ) -> Result<Peer<RoleClient>, McpError> {
        self.peer_for_generation(server, cfg, generation).await
    }

    pub(crate) async fn peer_for_generation(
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
    pub(crate) async fn keyed_peer(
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
    pub(crate) async fn restart_for_keys(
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
    pub(crate) fn running_serial(&self, server: &str) -> Option<u64> {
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
    pub(crate) async fn close_and_keep(&self, server: &str) {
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

    pub(crate) async fn reconcile(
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

    /// Close the connection of every plugin's server that runs from `folder`,
    /// and return once their processes have ended: longer than rmcp gives a
    /// server to exit by itself before it kills it and waits.
    pub(super) async fn close_in(&self, folder: &Path) {
        let running: Vec<ClientEntry> = {
            let mut clients = self.connections.clients.lock().recover_poisoned();
            let ids: Vec<String> = clients
                .iter()
                .filter(|(_, entry)| entry.config.runs_from(folder))
                .map(|(id, _)| id.clone())
                .collect();
            ids.into_iter()
                .filter_map(|id| clients.remove(&id))
                .collect()
        };
        close_within(running, Duration::from_secs(10)).await;
    }

    pub(crate) fn connection_snapshot(&self) -> BTreeMap<String, ConnectedServer> {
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

pub(crate) async fn close_entries(entries: Vec<ClientEntry>) {
    close_within(entries, Duration::from_secs(2)).await;
}

/// Close `entries` together, giving each `limit`.
async fn close_within(entries: Vec<ClientEntry>, limit: Duration) {
    let mut pending = tokio::task::JoinSet::new();
    for mut entry in entries {
        pending.spawn(async move {
            let _ = Box::pin(entry.client.close_with_timeout(limit)).await;
        });
    }
    // Every service has its own close timeout and all run together,
    // so teardown remains below the agent's ten-second capability deadline
    // regardless of how many MCP servers were configured.
    while pending.join_next().await.is_some() {
        // Join errors only mean one close worker failed; shutdown is best-effort
        // per service and the remaining workers must still be drained.
    }
}
