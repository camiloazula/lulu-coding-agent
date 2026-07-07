use std::collections::HashSet;
use std::path::Path;
use std::sync::{Arc, PoisonError, RwLock};

use capabilities_core::Capability;
use rmcp::model::{JsonObject, Tool as McpTool};
use serde_json::json;

use crate::dynamic_tools::{dedupe_exposed_tool_names, discovered_tool, sanitize_name};
use crate::manager::{configure_mcp_state, reload_global_blocking, McpManager, McpState};
use crate::server_config::{file_uri, parse_server_configs};
use crate::transport::run_mcp_on_manager;
use crate::{DiscoveredTool, McpCapability, ServerConfig, MAX_TOOL_NAME_LEN};

/// The provider tool-name constraint, mirrored for test assertions.
fn is_valid_tool_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_TOOL_NAME_LEN
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
}

#[test]
fn parses_stdio_and_http_servers() {
    let cfg: config::Config = serde_yaml::from_str(
        r"
capabilities:
  mcp:
    configurations:
      servers:
        fs:
          transport: stdio
          command: npx
          args:
            - -y
            - '@modelcontextprotocol/server-filesystem'
          env_from:
            TOKEN: MCP_TOKEN
        docs:
          transport: http
          url: https://mcp.example.test/mcp
          bearer_token_env: DOCS_MCP_TOKEN
",
    )
    .unwrap();
    let parsed = parse_server_configs(&cfg);
    assert_eq!(parsed.len(), 2);
    assert!(matches!(parsed["fs"], ServerConfig::Stdio { .. }));
    assert!(matches!(parsed["docs"], ServerConfig::Http { .. }));
}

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

#[test]
fn reload_global_propagates_config_load_errors() {
    let error = reload_global_blocking(config::Config::default(), || {
        Err("invalid global config".to_string())
    })
    .unwrap_err();

    assert_eq!(error, "invalid global config");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 1)]
async fn configure_empty_mcp_state_inside_tokio_runtime_does_not_panic() {
    let manager = Arc::new(McpManager::new());
    let state = Arc::new(RwLock::new(McpState::default()));

    // `force` so the empty-config path actually runs `close_all_blocking`
    // (the `block_on`-on-a-dedicated-thread route this regression test
    // guards) rather than short-circuiting on the unchanged-config skip.
    // That route also hands the sole `Arc<McpManager>` off to the blocking
    // thread, so its runtime drops there, not in this async context.
    configure_mcp_state(&config::Config::default(), manager, state.clone(), true);

    assert!(state
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .servers
        .is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 1)]
async fn run_mcp_on_manager_inside_tokio_runtime_does_not_panic() {
    let manager = Arc::new(McpManager::new());

    let got = run_mcp_on_manager(manager, |_| async { Ok(42) })
        .await
        .unwrap();

    assert_eq!(got, 42);
}

#[test]
fn static_tool_metadata_is_complete() {
    capabilities_core::check_tool_metadata(&McpCapability::default().tools()).unwrap();
    for tool in McpCapability::default().tools() {
        assert!(
            is_valid_tool_name(&tool.def.name),
            "static tool name violates provider constraint: {}",
            tool.def.name
        );
    }
}

#[test]
fn sanitizes_remote_tool_names() {
    assert_eq!(
        sanitize_name("slack/search messages"),
        "slack_search_messages"
    );
    assert_eq!(sanitize_name("!!!"), "unnamed");
}

#[test]
fn sanitize_name_strips_dots() {
    // A dot is not in the provider-accepted charset, so it must collapse to
    // an underscore rather than pass through.
    assert_eq!(sanitize_name("weather.get.v2"), "weather_get_v2");
}

#[test]
fn exposed_names_satisfy_provider_constraint_even_when_pathological() {
    let long_tool = "x".repeat(200);
    let tools = vec![
        McpTool::new("weather.get", "", JsonObject::new()),
        McpTool::new(long_tool, "", JsonObject::new()),
        McpTool::new("dup", "", JsonObject::new()),
        // Collision: same server + tool as the previous entry.
        McpTool::new("dup", "", JsonObject::new()),
    ];
    let discovered: Vec<DiscoveredTool> = tools
        .into_iter()
        .map(|t| discovered_tool("srv.with.dots", false, t))
        .collect();
    let deduped = dedupe_exposed_tool_names(discovered);

    let mut seen = HashSet::new();
    for tool in &deduped {
        assert!(
            is_valid_tool_name(&tool.exposed_name),
            "exposed name violates provider constraint: {}",
            tool.exposed_name
        );
        assert!(
            seen.insert(tool.exposed_name.clone()),
            "exposed names must be unique after dedupe: {}",
            tool.exposed_name
        );
    }
    // Dots became underscores in both segments.
    assert_eq!(deduped[0].exposed_name, "mcp__srv_with_dots__weather_get");
}

#[test]
fn discovered_tool_backfills_missing_param_descriptions() {
    // External MCP servers routinely omit per-parameter descriptions; lulu's
    // agent-assembly guard (check_tool_metadata) requires one on every param,
    // so discovery must backfill or the agent build panics in debug.
    let schema: JsonObject = serde_json::from_value(json!({
        "type": "object",
        "properties": {
            "text": {"type": "string", "title": "Text"},
            "count": {"type": "integer"}
        }
    }))
    .unwrap();
    let discovered = discovered_tool(
        "srv",
        false,
        McpTool::new("do_thing", "does a thing", schema),
    );

    let props = discovered.parameters["properties"].as_object().unwrap();
    assert_eq!(props["text"]["description"], json!("Text")); // from title
    assert_eq!(props["count"]["description"], json!("count")); // from name

    // The resulting dynamic tool satisfies the agent-assembly metadata check.
    let dynamic = McpCapability::default().dynamic_tool(discovered);
    capabilities_core::check_tool_metadata(&[dynamic]).unwrap();
}

#[test]
fn root_file_uri_percent_encodes_workspace_path() {
    assert_eq!(
        file_uri(Path::new("/tmp/lulu workspace/#1")),
        "file:///tmp/lulu%20workspace/%231"
    );
}

#[test]
fn untrusted_tool_is_writable_even_with_read_only_hint() {
    let tool = McpTool::new("search", "", JsonObject::new())
        .with_annotations(rmcp::model::ToolAnnotations::new().read_only(true));
    assert!(!discovered_tool("slack", false, tool).read_only);
}

#[test]
fn trusted_tool_can_use_read_only_hint() {
    let tool = McpTool::new("search", "", JsonObject::new())
        .with_annotations(rmcp::model::ToolAnnotations::new().read_only(true));
    assert!(discovered_tool("slack", true, tool).read_only);
}
