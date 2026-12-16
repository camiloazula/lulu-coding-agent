//! A refresh of what the servers offer: one is scheduled when the
//! configuration is applied and awaited by a reload, runs discovery in the
//! background, and publishes its result unless a newer one replaced it.

use std::collections::BTreeMap;
use std::sync::{Arc, RwLock};

use capabilities_core::RecoverPoisonedLock;

use crate::error::McpError;
use crate::inventory::Inventory;
use crate::server_config::ServerConfig;
use crate::servers::{McpServers, McpState, RefreshJob};
use crate::transport::refresh_inventory;

#[cfg(test)]
pub(super) fn configure_mcp_state(
    cfg: &config::Config,
    manager: Arc<McpServers>,
    state_store: Arc<RwLock<McpState>>,
    force: bool,
) {
    configure_mcp_state_applying(cfg, cfg, manager, state_store, force);
}

/// [`configure_mcp_state`] for servers written in `user` and plugins' servers
/// decided by `applied_cfg`, the config the rebuild applies.
pub(super) fn configure_mcp_state_applying(
    applied_cfg: &config::Config,
    cfg: &config::Config,
    manager: Arc<McpServers>,
    state_store: Arc<RwLock<McpState>>,
    force: bool,
) {
    if cfg.capability_enabled(crate::ID) {
        let servers = manager.server_configs(cfg, applied_cfg);
        schedule_refresh(manager, state_store, servers, true, force);
    } else {
        schedule_refresh(manager, state_store, BTreeMap::new(), false, force);
    }
}

fn schedule_refresh(
    manager: Arc<McpServers>,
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
    manager: Arc<McpServers>,
    state_store: Arc<RwLock<McpState>>,
    job: RefreshJob,
) -> Result<tokio::sync::oneshot::Receiver<bool>, McpError> {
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

pub(super) async fn refresh_mcp_state(
    servers: BTreeMap<String, ServerConfig>,
    manager: Arc<McpServers>,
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
    result: Result<Inventory, McpError>,
) -> bool {
    let mut state = state_store.write().recover_poisoned();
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
            state.errors = BTreeMap::from([("*".to_string(), error.to_string())]);
        }
    }
    state.refreshing = false;
    true
}
