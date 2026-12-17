//! Reload, shutdown and the runtime: what a manager's generations keep apart.

use super::*;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn explicit_reload_finishes_inventory_before_wrapper_snapshot() {
    let capability = McpCapability::default();
    enable_empty(&capability);
    let statuses = capability
        .reload_global_with(config::Config::default(), || Ok(fixture_config()))
        .await
        .unwrap();

    assert_eq!(statuses.len(), 1);
    assert_eq!(statuses[0].status, "ok");
    assert!(!capability.manager.has_background_refresh());
    assert!(capability
        .tools()
        .iter()
        .any(|tool| tool.def.name == "mcp__fixture__echo"));

    capability
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
}

#[tokio::test]
async fn disabled_explicit_reload_clears_without_loading_global_config() {
    let disabled: config::Config = serde_yaml::from_str(
        r"
capabilities:
  mcp:
    enabled: false
    configurations:
      servers:
        ignored:
          transport: stdio
          command: must-not-run
",
    )
    .unwrap();
    let capability = McpCapability::default();

    let statuses = capability
        .reload_global_with(disabled, || panic!("disabled reload loaded global config"))
        .await
        .unwrap();

    assert!(statuses.is_empty());
    assert!(capability
        .published
        .state
        .read()
        .recover_poisoned()
        .servers
        .is_empty());
    assert!(capability.manager.connection_snapshot().is_empty());
    assert!(!capability.manager.runtime_initialized());
    assert!(!capability.manager.has_background_refresh());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn shutdown_cancels_in_flight_discovery_and_is_idempotent() {
    let capability = McpCapability::default();
    configure_mcp_state(
        &fixture_config(),
        capability.manager.clone(),
        capability.published.state.clone(),
        false,
    );
    assert!(
        capability
            .published
            .state
            .read()
            .recover_poisoned()
            .refreshing
    );

    capability
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
    capability
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;

    assert!(!capability.manager.has_background_refresh());
    assert!(capability.manager.connection_snapshot().is_empty());
    {
        let state = capability.published.state.read().recover_poisoned();
        assert!(!state.refreshing);
        assert!(state.servers.is_empty());
        assert!(state.tools.is_empty());
    }

    // A detached reload may resume after the agent has retired this stable
    // capability instance. Closed lifecycle state must reject that new work,
    // not merely discard refreshes that happened to start before shutdown.
    let statuses = capability
        .reload_global_with(config::Config::default(), || Ok(fixture_config()))
        .await
        .unwrap();
    assert!(statuses.is_empty());
    assert!(!capability.manager.has_background_refresh());
    assert!(capability.manager.connection_snapshot().is_empty());

    // Registry/frontends may reuse a stable capability Arc after disable.
    // Shutdown clearing ensures the same config starts a fresh discovery when
    // that instance is enabled again instead of hitting the unchanged guard.
    configure_mcp_state(
        &fixture_config(),
        capability.manager.clone(),
        capability.published.state.clone(),
        false,
    );
    assert!(
        capability
            .published
            .state
            .read()
            .recover_poisoned()
            .refreshing
    );
    capability
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn reload_epoch_cannot_cross_shutdown_and_reenable() {
    let capability = McpCapability::default();
    enable_empty(&capability);
    let reload_capability = capability.clone();
    let (load_started_tx, load_started_rx) = tokio::sync::oneshot::channel();
    let (resume_load_tx, resume_load_rx) = std::sync::mpsc::channel();

    let reload = tokio::spawn(async move {
        reload_capability
            .reload_global_with(config::Config::default(), move || {
                let _ = load_started_tx.send(());
                resume_load_rx.recv().expect("reload test gate failed");
                Ok(fixture_config())
            })
            .await
    });
    load_started_rx.await.unwrap();

    capability
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
    // Reopen the same stable Arc with an enabled, empty config while the old
    // reload is still suspended in its config loader.
    configure_mcp_state(
        &config::Config::default(),
        capability.manager.clone(),
        capability.published.state.clone(),
        false,
    );
    resume_load_tx.send(()).unwrap();

    let statuses = reload.await.unwrap().unwrap();
    assert!(statuses.is_empty());
    assert!(!capability.manager.has_background_refresh());
    assert!(capability.manager.connection_snapshot().is_empty());
    assert!(capability
        .published
        .state
        .read()
        .recover_poisoned()
        .servers
        .is_empty());

    capability
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 1)]
async fn configure_empty_mcp_state_inside_tokio_runtime_does_not_panic() {
    let manager = Arc::new(McpServers::new());
    let state = Arc::new(RwLock::new(McpState::default()));

    // `force` so the unchanged empty config still schedules the detached
    // reconcile path. It must be safe when configure is called from Tokio.
    configure_mcp_state(
        &config::Config::default(),
        manager.clone(),
        state.clone(),
        true,
    );

    wait_for_refresh(&state).await;

    assert!(state.read().recover_poisoned().servers.is_empty());
    assert!(!manager.has_background_refresh());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 1)]
async fn run_mcp_on_manager_inside_tokio_runtime_does_not_panic() {
    let manager = Arc::new(McpServers::new());
    let state = Arc::new(RwLock::new(McpState::default()));
    configure_mcp_state(&config::Config::default(), manager.clone(), state, false);

    let got = run_mcp_on_manager(manager, |_, _| async { Ok(42) })
        .await
        .unwrap();

    assert_eq!(got, 42);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 1)]
async fn tool_server_snapshot_must_match_its_reserved_generation() {
    let capability = McpCapability::default();
    enable_empty(&capability);
    {
        // Model the only unsafe interleaving: manager admission has reserved
        // generation 0 while a newer state snapshot is already visible. Tool
        // selection must reject the mismatch before connecting to that newer
        // endpoint under the older ticket.
        let mut state = capability.published.state.write().recover_poisoned();
        state.servers = parse_server_configs(&fixture_config());
        state.generation = 1;
    }
    let list_tools = capability
        .tools()
        .into_iter()
        .find(|tool| tool.def.name == "mcp_list_tools")
        .unwrap();

    let error = (list_tools.handler)(CapabilityContext::detached(), json!({"server": "fixture"}))
        .await
        .unwrap_err()
        .to_string();

    assert_eq!(error, "MCP operation superseded by lifecycle change");
    // A tool of one named server reads its config by the same check.
    let read_resource = capability
        .tools()
        .into_iter()
        .find(|tool| tool.def.name == "mcp_read_resource")
        .unwrap();
    let error = (read_resource.handler)(
        CapabilityContext::detached(),
        json!({"server": "fixture", "uri": "file:///fixture"}),
    )
    .await
    .unwrap_err()
    .to_string();
    assert_eq!(error, "MCP operation superseded by lifecycle change");
    assert!(capability.manager.connection_snapshot().is_empty());
    capability
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 1)]
async fn caller_cancellation_aborts_a_direct_operation() {
    let capability = McpCapability::default();
    enable_empty(&capability);
    let manager = capability.manager.clone();
    let (started_tx, started_rx) = tokio::sync::oneshot::channel();
    let caller = tokio::spawn(run_mcp_on_manager(manager, move |_, _| async move {
        let _ = started_tx.send(());
        std::future::pending::<Result<(), crate::error::McpError>>().await
    }));
    started_rx.await.unwrap();
    assert!(capability.manager.has_active_operations());

    // Dropping the caller's future must abort the private-runtime task; a
    // possibly mutating MCP request must not continue after turn cancellation.
    caller.abort();
    let _ = caller.await;
    tokio::time::timeout(Duration::from_secs(2), async {
        while capability.manager.has_active_operations() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("cancelled MCP operation remained active");
    assert!(!capability.manager.has_active_operations());

    capability
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
    assert!(!capability.manager.has_background_refresh());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 1)]
async fn shutdown_cancels_and_joins_an_active_direct_operation() {
    let capability = McpCapability::default();
    enable_empty(&capability);
    let manager = capability.manager.clone();
    let (started_tx, started_rx) = tokio::sync::oneshot::channel();
    let caller = tokio::spawn(run_mcp_on_manager(manager, move |_, _| async move {
        let _ = started_tx.send(());
        std::future::pending::<Result<(), crate::error::McpError>>().await
    }));
    started_rx.await.unwrap();

    tokio::time::timeout(
        Duration::from_secs(2),
        capability.shutdown(capabilities_core::SessionEndReason::AgentShutdown),
    )
    .await
    .expect("MCP shutdown did not join an active direct operation");
    let result = caller.await.unwrap();

    assert_eq!(
        result.unwrap_err().to_string(),
        "MCP operation cancelled by lifecycle change"
    );
    assert!(!capability.manager.has_active_operations());
    assert!(!capability.manager.has_background_refresh());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn disconnect_does_not_close_a_client_adopted_by_the_new_generation() {
    let capability = McpCapability::default();
    let cfg = fixture_config();
    configure_mcp_state(
        &cfg,
        capability.manager.clone(),
        capability.published.state.clone(),
        false,
    );
    wait_for_refresh(&capability.published.state).await;
    assert_eq!(capability.manager.connection_snapshot().len(), 1);

    // Keep disconnect waiting after it publishes the next generation. This
    // creates a deterministic window for a new operation to reconnect.
    let release_disconnect = capability.manager.hold_retired_completion();
    let prior_generation = capability
        .published
        .state
        .read()
        .recover_poisoned()
        .generation;
    let disconnect_capability = capability.clone();
    let disconnect = tokio::spawn(async move { disconnect_capability.disconnect_all().await });
    tokio::time::timeout(Duration::from_secs(2), async {
        while capability
            .published
            .state
            .read()
            .recover_poisoned()
            .generation
            == prior_generation
        {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("disconnect did not publish its lifecycle generation");

    let server_cfg = parse_server_configs(&cfg)
        .remove("fixture")
        .expect("fixture server config");
    let manager = capability.manager.clone();
    let (client_ready_tx, client_ready_rx) = tokio::sync::oneshot::channel();
    let (inspect_client_tx, inspect_client_rx) = tokio::sync::oneshot::channel();
    let successor = tokio::spawn(run_mcp_on_manager(
        manager,
        move |manager, generation| async move {
            let peer = manager
                .peer_for_generation("fixture", &server_cfg, generation)
                .await?;
            let _ = client_ready_tx.send(());
            inspect_client_rx
                .await
                .expect("successor inspection cancelled");
            Ok(!peer.is_transport_closed())
        },
    ));
    client_ready_rx
        .await
        .expect("successor client was not adopted");

    let _ = release_disconnect.send(());
    disconnect
        .await
        .expect("disconnect task panicked")
        .expect("disconnect failed");
    let _ = inspect_client_tx.send(());
    assert!(successor.await.unwrap().unwrap());
    assert_eq!(capability.manager.connection_snapshot().len(), 1);

    capability
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 1)]
async fn default_and_empty_shutdown_keep_the_private_runtime_lazy() {
    let capability = McpCapability::default();
    assert!(!capability.manager.runtime_initialized());

    capability
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;

    assert!(!capability.manager.runtime_initialized());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 1)]
async fn manager_can_be_dropped_inside_an_async_runtime() {
    drop(McpServers::new());
}

#[test]
fn client_roots_are_scoped_to_the_owning_manager() {
    let first = Arc::new(McpServers::new());
    let second = Arc::new(McpServers::new());
    first.set_workspace_dirs(Arc::from([std::path::PathBuf::from("/work/first")]));
    second.set_workspace_dirs(Arc::from([std::path::PathBuf::from("/work/second")]));

    let first_roots = first.client_handler().roots();
    let second_roots = second.client_handler().roots();

    assert_eq!(first_roots.len(), 1);
    assert_eq!(first_roots[0].name.as_deref(), Some("first"));
    assert_eq!(second_roots.len(), 1);
    assert_eq!(second_roots[0].name.as_deref(), Some("second"));
}

/// The words of an operation a shut-down manager refuses, of one whose
/// worker panicked, and of a request that ran out of time, as the caller
/// reads them. Pinned as text, whatever type carries them.
#[tokio::test(flavor = "multi_thread", worker_threads = 1)]
async fn a_lifecycle_failure_says_what_happened() {
    let capability = McpCapability::default();
    enable_empty(&capability);

    let panicked = words(
        run_mcp_on_manager::<_, _, ()>(
            capability.manager.clone(),
            |_, _| async move { panic!("boom") },
        )
        .await
        .unwrap_err(),
    );
    assert!(
        panicked.starts_with("MCP worker failed: task ")
            && panicked.ends_with(" panicked with message \"boom\""),
        "{panicked}"
    );

    capability
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
    let refused = words(
        run_mcp_on_manager(capability.manager.clone(), |_, _| async move {
            Ok::<(), crate::error::McpError>(())
        })
        .await
        .unwrap_err(),
    );
    assert_eq!(refused, "MCP capability is shut down");

    let late = words(
        crate::transport::timeout_call(
            Duration::ZERO,
            std::future::pending::<Result<(), rmcp::ServiceError>>(),
        )
        .await
        .unwrap_err(),
    );
    assert_eq!(late, "MCP request timed out after 0s");
    // The server's own words, in rmcp's error, are passed on whole.
    let answered = || {
        rmcp::ServiceError::McpError(rmcp::model::ErrorData::internal_error(
            "the server's own words",
            None,
        ))
    };
    let said = words(
        crate::transport::timeout_call(Duration::from_secs(5), async { Err::<(), _>(answered()) })
            .await
            .unwrap_err(),
    );
    assert_eq!(said, answered().to_string());
    assert!(said.contains("the server's own words"), "{said}");
}

/// A connection asked for under a generation a newer configuration replaced
/// is refused before anything connects, in the words a tool's own check of
/// the generation gives.
#[tokio::test(flavor = "multi_thread", worker_threads = 1)]
async fn a_connection_for_a_replaced_generation_is_superseded() {
    let capability = McpCapability::default();
    enable_empty(&capability);
    let server_cfg = parse_server_configs(&fixture_config())
        .remove("fixture")
        .expect("fixture server config");
    let stale = capability
        .published
        .state
        .read()
        .recover_poisoned()
        .generation
        + 1;

    let refused = words(
        capability
            .manager
            .peer_for_generation("fixture", &server_cfg, stale)
            .await
            .unwrap_err(),
    );

    assert_eq!(refused, "MCP operation superseded by lifecycle change");
    assert!(capability.manager.connection_snapshot().is_empty());
    capability
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
}

/// What a reader of `error` reads.
fn words(error: impl std::fmt::Display) -> String {
    error.to_string()
}
