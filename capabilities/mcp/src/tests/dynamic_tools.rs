//! The tools built from a server's list: their names, schemas, hints and gate.

use super::*;
use crate::dynamic_tools::dynamic_tool;

/// The provider tool-name constraint, mirrored for test assertions.
fn is_valid_tool_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_TOOL_NAME_LEN
        && name
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-'))
}

#[test]
fn static_tool_metadata_is_complete() {
    capabilities_core::check_tool_metadata(&McpCapability::default().tools()).unwrap();
    capabilities_core::check_tool_display(&McpCapability::default().tools()).unwrap();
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
    // A plugin whose name holds a dot: its tools are never short, and the dot
    // is made safe.
    let dotted = ServerNames::from_ids([("srv.with.dots/x", Some("srv.with.dots"))]);
    let discovered: Vec<DiscoveredTool> = tools
        .into_iter()
        .map(|listed| discovered_tool("srv.with.dots/x", &dotted, false, listed))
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
    assert_eq!(
        deduped[0].exposed_name,
        "mcp__srv_with_dots__x__weather_get"
    );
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
        &ServerNames::default(),
        false,
        McpTool::new("do_thing", "does a thing", schema),
    );

    let props = discovered.parameters["properties"].as_object().unwrap();
    assert_eq!(props["text"]["description"], json!("Text")); // from title
    assert_eq!(props["count"]["description"], json!("count")); // from name

    // The resulting dynamic tool satisfies the agent-assembly metadata check.
    let dynamic = dynamic_tool(&McpCapability::default(), discovered);
    capabilities_core::check_tool_metadata(&[dynamic]).unwrap();
}

#[test]
fn proxy_tool_is_built_from_the_server_schema_without_the_derives() {
    // A proxy tool is exempt from `ToolArgs`/`ToolResult`: its parameters
    // are the server's own schema. The only change allowed is a description
    // filled in for a property that has none, so the model reads the server's
    // text wherever it wrote one.
    let server_schema = json!({
        "type": "object",
        "properties": {
            "query": {"type": "string", "description": "What to search for."},
            "limit": {"type": "integer", "title": "Limit"},
            "exact": {"type": "boolean"}
        },
        "required": ["query"]
    });
    let schema: JsonObject = serde_json::from_value(server_schema.clone()).unwrap();
    let discovered = discovered_tool(
        "srv",
        &ServerNames::default(),
        false,
        McpTool::new("search", "finds", schema),
    );

    let mut expected = server_schema;
    expected["properties"]["limit"]["description"] = json!("Limit");
    expected["properties"]["exact"]["description"] = json!("exact");
    assert_eq!(discovered.parameters, expected);

    let dynamic = dynamic_tool(&McpCapability::default(), discovered);
    assert_eq!(dynamic.def.parameters, expected);
    assert_eq!(dynamic.def.name, "mcp__srv__search");
}

/// A person sees an MCP tool's own name made readable, on its server, with
/// its main argument; never the exposed `mcp__server__tool` id. So does a
/// call through `mcp_call_tool`.
#[test]
fn an_mcp_tool_reads_as_its_name_in_words() {
    let schema: JsonObject = serde_json::from_value(json!({
        "type": "object",
        "properties": { "query": {"type": "string", "description": "What to find"} }
    }))
    .unwrap();
    let discovered = discovered_tool(
        "github",
        &ServerNames::default(),
        false,
        McpTool::new("search_issues", "Search issues", schema),
    );
    let dynamic = dynamic_tool(&McpCapability::default(), discovered);
    assert_eq!(dynamic.def.name, "mcp__github__search_issues");
    let label = dynamic.def.label(&json!({ "query": "is:open" }));
    assert_eq!(label.text(), "Search issues github: is:open");

    let tools = McpCapability::default().tools();
    let call = tools
        .iter()
        .find(|tool| tool.def.name == "mcp_call_tool")
        .expect("mcp_call_tool");
    let label = call.def.label(&json!({
        "server": "github",
        "tool": "list-pull-requests",
        "arguments": { "repo": "lulu" },
    }));
    assert_eq!(label.text(), "List pull requests github: lulu");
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
    assert!(!discovered_tool("slack", &ServerNames::default(), false, tool).read_only);
}

#[test]
fn trusted_tool_can_use_read_only_hint() {
    let tool = McpTool::new("search", "", JsonObject::new())
        .with_annotations(rmcp::model::ToolAnnotations::new().read_only(true));
    assert!(discovered_tool("slack", &ServerNames::default(), true, tool).read_only);
}

/// The permission gate reads an MCP call's `url`, `uri` and `href` arguments
/// by the names `capabilities-core` spells once: a discovered tool is
/// `mcp__server__tool`, and `mcp_call_tool` carries the called tool's
/// arguments in `arguments`. The gate and this capability cannot disagree.
#[test]
fn the_gate_reads_an_mcp_call_by_the_names_this_capability_gives_its_tools() {
    let dynamic = dynamic_tool(
        &McpCapability::default(),
        discovered_tool(
            "fetch",
            &ServerNames::default(),
            false,
            McpTool::new("get", "", JsonObject::new()),
        ),
    );
    assert!(dynamic
        .def
        .name
        .starts_with(capabilities_core::MCP_TOOL_PREFIX));
    let args = json!({ "url": "http://169.254.169.254/" });
    assert_eq!(
        capabilities_core::mcp_addresses(&dynamic.def.name, &args),
        Some(vec!["http://169.254.169.254/"])
    );

    let tools = McpCapability::default().tools();
    let call = tools
        .iter()
        .find(|tool| tool.def.name == capabilities_core::MCP_CALL_TOOL)
        .expect("mcp_call_tool is registered under the name the gate matches");
    assert!(
        call.def.parameters["properties"].get("arguments").is_some(),
        "the called tool's arguments are in `arguments`: {}",
        call.def.parameters
    );
    // `mcp_get_prompt` sends its `arguments` to the server too, and is read the
    // same way.
    let prompt = tools
        .iter()
        .find(|tool| tool.def.name == capabilities_core::MCP_GET_PROMPT)
        .expect("mcp_get_prompt is registered under the name the gate matches");
    assert!(
        prompt.def.parameters["properties"]
            .get("arguments")
            .is_some(),
        "{}",
        prompt.def.parameters
    );
    assert_eq!(
        capabilities_core::mcp_addresses(
            &prompt.def.name,
            &json!({ "server": "s", "prompt": "p", "arguments": { "uri": "http://a/" } })
        ),
        Some(vec!["http://a/"])
    );
    // The other `mcp_*` tools are not read for an address.
    for tool in tools.iter().filter(|listed| {
        listed.def.name != capabilities_core::MCP_CALL_TOOL
            && listed.def.name != capabilities_core::MCP_GET_PROMPT
    }) {
        assert_eq!(
            capabilities_core::mcp_addresses(&tool.def.name, &args),
            None,
            "{}",
            tool.def.name
        );
    }
}
