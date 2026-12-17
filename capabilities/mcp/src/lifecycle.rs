//! What a frontend asks of the servers outside a turn: a test of one, a
//! reload of the config, and closing every connection.

use crate::error::McpError;
use crate::refresh::refresh_mcp_state;
use crate::servers::close_entries;
use crate::servers::ConnectedServer;
use crate::servers::McpTestReport;
use crate::transport::connect_client;
use crate::transport::run_mcp_on_manager;
use crate::transport::timeout_call;
use crate::McpCapability;
use capabilities_core::McpServerStatus;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

/// The test [`McpCapability::test_server`] runs.
pub(crate) async fn test_server(
    mcp: &McpCapability,
    cfg: &config::Config,
    id: &str,
) -> Result<McpTestReport, McpError> {
    let server = mcp
        .manager
        .server_configs(cfg, cfg)
        .remove(id)
        .ok_or_else(|| McpError::NotConfigured { id: id.to_owned() })?;
    let id = id.to_owned();
    run_mcp_on_manager(
        mcp.manager.clone(),
        move |manager, _generation| async move {
            // Not recorded: this connection serves no call, so the row
            // stays the running server's.
            let (mut client, _) = timeout_call(
                server.startup_timeout(),
                connect_client(&id, &server, manager.client_handler(), &manager.keys, false),
            )
            .await?;
            let peer = client.peer().clone();
            let implementation = ConnectedServer::from(peer.peer_info().as_deref()).implementation;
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

/// The reload [`McpCapability::reload_global`] runs, with the global config
/// read by `load_global`.
pub(crate) async fn reload_global_with(
    mcp: &McpCapability,
    cfg: config::Config,
    load_global: impl FnOnce() -> Result<config::Config, config::ConfigError> + Send + 'static,
) -> Result<Vec<McpServerStatus>, McpError> {
    let Some(lifecycle_epoch) = mcp.manager.work_ticket() else {
        return Ok(mcp.server_statuses());
    };
    // The global file holds the user's servers; `cfg`, the session's
    // config, decides the plugins'. Reading the plugin folders is file
    // work too, so it runs beside the file's read, off this task.
    let servers = if cfg.capability_enabled(crate::ID) {
        let manager = mcp.manager.clone();
        tokio::task::spawn_blocking(move || {
            load_global().map(|global| manager.server_configs(&global, &cfg))
        })
        .await
        .map_err(|error| McpError::ReloadWorker {
            error: Arc::new(error),
        })?
        .map_err(|error| McpError::Config(Arc::new(error)))?
    } else {
        BTreeMap::new()
    };
    refresh_mcp_state(
        servers,
        mcp.manager.clone(),
        mcp.published.state.clone(),
        lifecycle_epoch,
    )
    .await;
    Ok(mcp.server_statuses())
}

/// Close every connection, after the refreshes and operations that may still
/// make one are cancelled and joined; with `clear_state`, for good.
pub(crate) async fn disconnect_clients(
    mcp: &McpCapability,
    clear_state: bool,
) -> Result<(), McpError> {
    let (completions, clients) = mcp
        .manager
        .cancel_refresh(&mcp.published.state, clear_state);
    // Cancellation is not, by itself, a join. Drain the current refresh
    // and every superseded generation before taking the client map,
    // otherwise an older task can outlive shutdown with a stdio child.
    for completion in completions {
        let _ = completion.await;
    }
    if clients.is_empty() || !mcp.manager.runtime_initialized() {
        return Ok(());
    }
    let manager = mcp.manager.clone();
    tokio::task::spawn_blocking(move || {
        manager.block_on(async move {
            close_entries(clients).await;
            Ok(())
        })
    })
    .await
    .map_err(|error| McpError::DisconnectWorker {
        error: Arc::new(error),
    })?
}
