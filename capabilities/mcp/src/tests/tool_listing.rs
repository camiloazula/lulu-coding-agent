//! Listing tools when servers failed, none is configured, or one is down.

use super::*;

/// The fixture server beside one that is down, for a listing across both.
fn fixture_and_dead_config() -> config::Config {
    let mut cfg = serde_json::to_value(fixture_config()).unwrap();
    cfg["capabilities"]["mcp"]["configurations"]["servers"]["down"] = json!({
        "transport": "http",
        "url": "http://127.0.0.1:1",
        "startup_timeout_secs": 2
    });
    serde_json::from_value(cfg).unwrap()
}

fn list_tools_tool(capability: &McpCapability) -> model::Tool<CapabilityContext> {
    capability
        .tools()
        .into_iter()
        .find(|tool| tool.def.name == "mcp_list_tools")
        .unwrap()
}

/// A `tool` that matches nothing while every selected server failed is not
/// "no tool on any of the 0 servers": no server was asked, and the summary
/// points at `failed`.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_tool_asked_of_servers_that_all_failed_points_at_the_failures() {
    let mut cfg = serde_json::to_value(fixture_and_dead_config()).unwrap();
    cfg["capabilities"]["mcp"]["configurations"]["servers"]
        .as_object_mut()
        .unwrap()
        .remove("fixture");
    let cfg: config::Config = serde_json::from_value(cfg).unwrap();
    let capability = McpCapability::default();
    configure_mcp_state(
        &cfg,
        capability.manager.clone(),
        capability.published.state.clone(),
        false,
    );
    wait_for_refresh(&capability.published.state).await;
    let list = list_tools_tool(&capability);

    let body = run_json(&list, json!({"tool": "nope"})).await;
    assert_eq!(body["code"], "ok", "{body}");
    assert_eq!(
        body["summary"], "no tool \"nope\" listed: no server answered, see `failed`",
        "{body}"
    );
    assert!(body["data"]["failed"]["down"].is_string(), "{body}");
    assert!(
        body["data"]["servers"].as_object().unwrap().is_empty(),
        "{body}"
    );

    capability
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
}

/// With no server configured nothing failed either, so the summary does not
/// point at a `failed` field that is not there.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_tool_asked_with_no_server_configured_says_so() {
    let mut cfg = serde_json::to_value(fixture_and_dead_config()).unwrap();
    cfg["capabilities"]["mcp"]["configurations"]["servers"]
        .as_object_mut()
        .unwrap()
        .clear();
    let cfg: config::Config = serde_json::from_value(cfg).unwrap();
    let capability = McpCapability::default();
    configure_mcp_state(
        &cfg,
        capability.manager.clone(),
        capability.published.state.clone(),
        false,
    );
    wait_for_refresh(&capability.published.state).await;
    let list = list_tools_tool(&capability);

    let body = run_json(&list, json!({"tool": "nope"})).await;
    assert_eq!(body["code"], "ok", "{body}");
    assert_eq!(
        body["summary"], "no tool \"nope\" listed: no MCP server is configured",
        "{body}"
    );
    assert!(body["data"].get("failed").is_none(), "{body}");
    assert!(
        body["data"]["servers"].as_object().unwrap().is_empty(),
        "{body}"
    );

    capability
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
}

/// One server down must not fail the listing: the healthy ones are listed and
/// the failing one is named with its reason. Asking for the failing server
/// alone is still an error. The listing carries no schema unless a tool is
/// named.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_down_server_is_reported_beside_the_listed_ones() {
    let capability = McpCapability::default();
    configure_mcp_state(
        &fixture_and_dead_config(),
        capability.manager.clone(),
        capability.published.state.clone(),
        false,
    );
    wait_for_refresh(&capability.published.state).await;
    let list = list_tools_tool(&capability);

    let all = (list.handler)(CapabilityContext::detached(), json!({}))
        .await
        .unwrap();
    let all: serde_json::Value = serde_json::from_str(&all).unwrap();
    assert_eq!(all["code"], "ok", "{all}");
    let data = &all["data"];
    assert_eq!(
        data["servers"]["fixture"]["tools"], "mcp__fixture__echo: Echo fixture text",
        "{all}"
    );
    assert_eq!(data["servers"]["fixture"]["count"], 1, "{all}");
    assert!(
        data["servers"]["fixture"].get("input_schema").is_none(),
        "no schema without a tool name: {all}"
    );
    assert!(data["servers"].get("down").is_none(), "{all}");
    assert!(data["failed"]["down"].is_string(), "{all}");

    let one = (list.handler)(
        CapabilityContext::detached(),
        json!({"server": "fixture", "tool": "echo"}),
    )
    .await
    .unwrap();
    let one: serde_json::Value = serde_json::from_str(&one).unwrap();
    let entry = &one["data"]["servers"]["fixture"];
    assert_eq!(entry["tools"], "mcp__fixture__echo: Echo fixture text");
    assert_eq!(
        entry["input_schema"]["properties"]["message"]["type"],
        "string"
    );
    assert!(one["data"].get("failed").is_none(), "{one}");

    let error = (list.handler)(CapabilityContext::detached(), json!({"server": "down"}))
        .await
        .unwrap_err()
        .to_string();
    assert!(!error.is_empty());

    capability
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
}

/// The capability tells the agent its tool list is out of date once discovery
/// publishes, and not again while nothing changed.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_tools_generation_changes_when_discovery_publishes() {
    let capability = McpCapability::default();
    let cfg = fixture_config();
    configure_mcp_state(
        &cfg,
        capability.manager.clone(),
        capability.published.state.clone(),
        false,
    );
    let before = capability.tools_generation();
    wait_for_refresh(&capability.published.state).await;
    let after = capability.tools_generation();
    assert_ne!(before, after, "discovery found a tool");
    assert!(capability
        .tools()
        .iter()
        .any(|tool| tool.def.name == "mcp__fixture__echo"));

    // A rebuild with the same config discovers nothing again.
    configure_mcp_state(
        &cfg,
        capability.manager.clone(),
        capability.published.state.clone(),
        false,
    );
    assert_eq!(capability.tools_generation(), after);

    capability
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
}
