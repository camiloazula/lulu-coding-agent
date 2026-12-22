//! Discovery: the servers a config exposes, and where and when a server starts.

use super::*;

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

#[tokio::test]
async fn reload_global_propagates_config_load_errors() {
    let capability = McpCapability::default();
    enable_empty(&capability);
    let unreadable = || config::ConfigError::Io {
        path: "config.yaml".into(),
        source: std::io::Error::other("invalid global config"),
    };
    let error = capability
        .reload_global_with(config::Config::default(), move || Err(unreadable()))
        .await
        .unwrap_err();

    assert_eq!(error.to_string(), unreadable().to_string());
    assert_eq!(error.to_string(), "config.yaml: invalid global config");
}

/// With no server configured the seven `mcp_*` management tools can only say
/// "nothing configured": they leave the tool list and the discovery note, and
/// stay loadable. With a server only `mcp_list_tools` and `mcp_call_tool` stay
/// advertised; the other five are deferred but named, on one line.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn management_tools_are_hidden_with_no_server_and_two_are_advertised_with_one() {
    let none = McpCapability::default();
    enable_empty(&none);
    let tools = none.tools();
    assert_eq!(tools.len(), 7, "the seven management tools");
    for tool in &tools {
        assert!(tool.def.deferred, "{} is deferred", tool.def.name);
        assert!(tool.def.unlisted, "{} is unlisted", tool.def.name);
        assert_eq!(tool.def.group, None, "{} has no shared line", tool.def.name);
    }

    // With a server, the two a task starts from are advertised; the other
    // five are deferred, named in the discovery note, and share one line.
    let some = McpCapability::default();
    configure_mcp_state(
        &fixture_config(),
        some.manager.clone(),
        some.published.state.clone(),
        false,
    );
    let tools = some.tools();
    assert_eq!(tools.len(), 7);
    for tool in &tools {
        let name = tool.def.name.as_str();
        assert!(!tool.def.unlisted, "{name} is listed");
        if matches!(name, "mcp_list_tools" | "mcp_call_tool") {
            assert!(!tool.def.deferred, "{name} is advertised");
            assert_eq!(tool.def.group, None, "{name}");
        } else {
            assert!(tool.def.deferred, "{name} is deferred");
            assert_eq!(
                tool.def.group,
                Some("MCP server status, resources and prompt templates"),
                "{name}"
            );
        }
    }
    let deferred: Vec<&str> = tools
        .iter()
        .filter(|tool| tool.def.deferred)
        .map(|tool| tool.def.name.as_str())
        .collect();
    assert_eq!(
        deferred,
        [
            "mcp_list_servers",
            "mcp_list_resources",
            "mcp_read_resource",
            "mcp_list_prompts",
            "mcp_get_prompt"
        ]
    );
    some.shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn startup_discovery_is_non_blocking_and_initial_generic_tools_remain_live() {
    let capability = McpCapability::default();
    let cfg = fixture_config();

    let started = Instant::now();
    configure_mcp_state(
        &cfg,
        capability.manager.clone(),
        capability.published.state.clone(),
        false,
    );
    assert!(
        started.elapsed() < Duration::from_millis(200),
        "configure waited for MCP discovery: {:?}",
        started.elapsed()
    );

    // This is the same snapshot agent assembly takes. Background discovery
    // cannot mutate that vector, so startup intentionally relies on the live
    // generic tools until an explicit reload/rebuild adopts deferred wrappers.
    let initial_tools = capability.tools();
    assert!(initial_tools
        .iter()
        .any(|tool| tool.def.name == "mcp_list_tools"));
    assert!(initial_tools
        .iter()
        .any(|tool| tool.def.name == "mcp_call_tool"));
    assert!(!initial_tools
        .iter()
        .any(|tool| tool.def.name.starts_with("mcp__fixture__")));
    assert_eq!(capability.server_statuses()[0].status, "discovering");

    // Invoke a generic tool from the pre-discovery snapshot while background
    // discovery is connecting. Both paths may race to connect; they must share
    // the winning cached service rather than invalidating one another's peer.
    let list_tool = initial_tools
        .iter()
        .find(|tool| tool.def.name == "mcp_list_tools")
        .unwrap();
    let listed = (list_tool.handler)(CapabilityContext::detached(), json!({"server": "fixture"}))
        .await
        .unwrap();
    assert!(
        listed.contains(FIXTURE_TOOL),
        "unexpected tool list: {listed}"
    );

    wait_for_refresh(&capability.published.state).await;
    assert!(!capability.manager.has_background_refresh());
    let statuses = capability.server_statuses();
    assert_eq!(statuses.len(), 1);
    assert_eq!(statuses[0].status, "ok");
    assert!(statuses[0].connected);
    assert!(capability
        .published
        .state
        .read()
        .recover_poisoned()
        .tools
        .iter()
        .any(|tool| tool.original_name == FIXTURE_TOOL));

    let call_tool = initial_tools
        .iter()
        .find(|tool| tool.def.name == "mcp_call_tool")
        .unwrap();
    let called = (call_tool.handler)(
        CapabilityContext::detached(),
        json!({
            "server": "fixture",
            "tool": FIXTURE_TOOL,
            "arguments": {"message": "hello"}
        }),
    )
    .await
    .unwrap();
    assert!(
        called.contains("fixture-ok"),
        "unexpected tool result: {called}"
    );
    let called: serde_json::Value = serde_json::from_str(&called).unwrap();
    assert_eq!(called["code"], "ok", "{called}");

    // A reply the server marked `isError` is an error envelope, and the reply
    // stays in `data`.
    let failed = (call_tool.handler)(
        CapabilityContext::detached(),
        json!({
            "server": "fixture",
            "tool": FIXTURE_TOOL,
            "arguments": {"message": "fail"}
        }),
    )
    .await
    .unwrap();
    let failed: serde_json::Value = serde_json::from_str(&failed).unwrap();
    assert_eq!(failed["code"], "error", "{failed}");
    assert_eq!(failed["summary"], "called echo on fixture", "{failed}");
    assert!(
        failed["data"]["result"]["content"]
            .to_string()
            .contains("fixture-failed"),
        "the reply is kept: {failed}"
    );

    capability
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
    assert!(capability.manager.connection_snapshot().is_empty());
}

/// A stdio server starts in the folder of the workspace its capability is
/// bound to, whatever folder the process runs in: the app has one capability
/// for each workspace and one process folder.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stdio_server_starts_in_the_folder_its_capability_is_bound_to() {
    let first = scratch_folder("first");
    let second = scratch_folder("second");
    let capabilities = [
        fixture_capability_in(&first).await,
        fixture_capability_in(&second).await,
    ];

    for (capability, folder) in capabilities.iter().zip([&first, &second]) {
        assert_eq!(capability.server_statuses()[0].status, "ok");
        let tools = capability.tools();
        let call_tool = tools
            .iter()
            .find(|tool| tool.def.name == "mcp_call_tool")
            .unwrap();
        let called = (call_tool.handler)(
            CapabilityContext::detached(),
            json!({
                "server": "fixture",
                "tool": FIXTURE_TOOL,
                "arguments": {"message": "cwd"}
            }),
        )
        .await
        .unwrap();
        assert_eq!(
            said(&called),
            format!("cwd={}", folder.display()),
            "the server started elsewhere: {called}"
        );
        capability
            .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
            .await;
    }
}

/// A workspace folder that is gone fails the start and says so, instead of
/// starting the server somewhere else.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stdio_server_does_not_start_when_the_workspace_folder_is_gone() {
    let gone = std::env::temp_dir().join(format!("lulu-mcp-{}-gone", std::process::id()));
    let capability = fixture_capability_in(&gone).await;

    let statuses = capability.server_statuses();
    assert!(!statuses[0].connected);
    assert_eq!(
        statuses[0].status,
        format!(
            "error: the folder of this project is gone ({}); MCP stdio server `{}` was not started",
            gone.display(),
            std::env::current_exe().unwrap().display()
        )
    );
}

/// A test connects on a connection of its own: it reports what the server
/// lists and leaves the capability's state and kept connections as they were.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn testing_a_server_reports_its_tools_and_leaves_the_session_alone() {
    let folder = scratch_folder("test-ok");
    let capability = fixture_capability_in(&folder).await;
    let before = capability.server_statuses();
    let kept = capability.manager.connection_snapshot().len();

    let report = capability
        .test_server(&fixture_config(), "fixture")
        .await
        .unwrap();

    assert_eq!(report.tools, 1);
    assert_eq!(report.implementation.as_deref(), Some("lulu-test-mcp 1"));
    assert_eq!(capability.server_statuses(), before);
    assert_eq!(capability.manager.connection_snapshot().len(), kept);
    capability
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
}

/// A server that cannot start fails its test with the error whole, and a
/// server the config does not hold says so.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn testing_a_server_that_cannot_start_gives_the_error() {
    let gone = std::env::temp_dir().join(format!("lulu-mcp-{}-test-gone", std::process::id()));
    let capability = fixture_capability_in(&gone).await;

    let error = capability
        .test_server(&fixture_config(), "fixture")
        .await
        .unwrap_err()
        .to_string();
    assert!(
        error.starts_with("the folder of this project is gone"),
        "{error}"
    );

    let missing = capability
        .test_server(&fixture_config(), "nope")
        .await
        .unwrap_err()
        .to_string();
    assert_eq!(
        missing,
        "MCP server `nope` is not in the config, or MCP is turned off"
    );
    capability
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
}

#[test]
fn stale_discovery_result_cannot_overwrite_newer_config() {
    let manager = McpServers::new();
    let state = RwLock::new(McpState::default());
    let first = parse_server_configs(
        &serde_yaml::from_str(
            r"
capabilities:
  mcp:
    configurations:
      servers:
        first:
          transport: stdio
          command: first
",
        )
        .unwrap(),
    );
    let second = parse_server_configs(
        &serde_yaml::from_str(
            r"
capabilities:
  mcp:
    configurations:
      servers:
        second:
          transport: stdio
          command: second
",
        )
        .unwrap(),
    );

    let stale_job = manager.begin_configure(&state, Some(first), true).unwrap();
    let current_job = manager.begin_configure(&state, Some(second), true).unwrap();
    assert!(!publish_refresh_result(
        &state,
        &stale_job,
        Err(crate::error::McpError::Superseded)
    ));
    {
        let current = state.read().recover_poisoned();
        assert!(current.servers.contains_key("second"));
        assert!(!current.errors.contains_key("*"));
        assert!(current.refreshing);
    }
    assert!(publish_refresh_result(
        &state,
        &current_job,
        Ok(crate::inventory::Inventory::default())
    ));
    assert!(!state.read().recover_poisoned().refreshing);
}
