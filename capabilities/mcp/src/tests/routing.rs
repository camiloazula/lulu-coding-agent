//! How an MCP name routes a call to its server's tool, and the management tools' words.

use super::*;

fn capability_publishing(tools: Vec<DiscoveredTool>) -> McpCapability {
    let capability = McpCapability::default();
    capability.published.state.write().recover_poisoned().tools = tools;
    capability
}

#[test]
fn an_mcp_name_resolves_to_its_servers_tool() {
    let capability = capability_publishing(vec![published("A", "x", "mcp__A__x")]);
    assert_eq!(
        named(&capability, Some("A"), "mcp__A__x"),
        one(Some("A"), "x")
    );
    assert_eq!(named(&capability, None, "mcp__A__x"), one(Some("A"), "x"));
    assert_eq!(named(&capability, Some("A"), "x"), one(Some("A"), "x"));
    // Pasted: backticks, a whole line, the mark.
    for pasted in [
        " `mcp__A__x` ",
        "mcp__A__x: Does x",
        "`mcp__A__x: Does x [read-only]`",
        "mcp__A__x [read-only]",
    ] {
        assert_eq!(
            named(&capability, Some("A"), pasted),
            one(Some("A"), "x"),
            "{pasted}"
        );
    }
    // A server's own name in a pasted line, which is not published: both
    // readings are kept, the line first (`mcp_list_tools` reads the listing
    // for the one that is a tool).
    let (server, names) = named(&capability, Some("A"), "raw: Does raw [read-only]");
    assert_eq!(server.as_deref(), Some("A"));
    assert_eq!(names, ["raw: Does raw", "raw"]);
}

/// A server's own tool called as an `mcp__` name of another is its own.
#[test]
fn a_servers_own_tool_is_not_shadowed_by_an_mcp_name() {
    // A has `x` (published as `mcp__A__x`) and a tool literally named
    // `mcp__A__x`.
    let capability = capability_publishing(vec![
        published("A", "x", "mcp__A__x"),
        published("A", "mcp__A__x", "mcp__A__mcp__A__x"),
    ]);
    assert_eq!(
        named(&capability, Some("A"), "mcp__A__x"),
        one(Some("A"), "mcp__A__x"),
        "the literal wins"
    );
    assert_eq!(named(&capability, Some("A"), "x"), one(Some("A"), "x"));

    // B has a tool literally named `mcp__A__x` while A has `x`.
    let capability = capability_publishing(vec![
        published("A", "x", "mcp__A__x"),
        published("B", "mcp__A__x", "mcp__B__mcp__A__x"),
    ]);
    assert_eq!(
        named(&capability, Some("B"), "mcp__A__x"),
        one(Some("B"), "mcp__A__x")
    );
    assert_eq!(
        named(&capability, Some("A"), "mcp__A__x"),
        one(Some("A"), "x")
    );
}

/// `mcp_call_tool` cleans nothing: the text is a published `mcp__` name of the
/// server, which resolves, or it is what is sent.
#[test]
fn the_tool_a_call_sends_is_the_text_given_unless_it_is_the_servers_mcp_name() {
    let capability = capability_publishing(vec![
        published("A", "x", "mcp__A__x"),
        published("A", "mcp__A__x", "mcp__A__mcp__A__x"),
        published("B", "y", "mcp__B__y"),
    ]);
    // The server's own tool of that very name wins over the `mcp__` name.
    assert_eq!(capability.called_tool("A", "mcp__A__x"), "mcp__A__x");
    assert_eq!(capability.called_tool("A", "x"), "x");
    assert_eq!(capability.called_tool("B", "mcp__B__y"), "y");
    // Another server's `mcp__` name is a literal.
    assert_eq!(capability.called_tool("A", "mcp__B__y"), "mcp__B__y");
    // No cleaning: whitespace, backticks, a line and the mark stay.
    for given in [
        " x",
        "`x`",
        "x: Does x",
        "x [read-only]",
        "mcp__A__x: Does x",
    ] {
        assert_eq!(capability.called_tool("A", given), given);
    }
}

/// A server that is not the `mcp__` name's gets the name unchanged; lulu does
/// not send the model to another server.
#[test]
fn a_server_that_is_not_the_mcp_names_is_given_the_name_as_it_is() {
    let capability = capability_publishing(vec![published("A", "x", "mcp__A__x")]);
    assert_eq!(
        named(&capability, Some("B"), "mcp__A__x"),
        one(Some("B"), "mcp__A__x")
    );
    let (server, _) = named(&capability, Some("B"), "mcp__A__x: Does x");
    assert_eq!(server.as_deref(), Some("B"));
    // With no server, the name says it.
    assert_eq!(named(&capability, None, "mcp__A__x"), one(Some("A"), "x"));
    assert_eq!(named(&capability, None, "other"), one(None, "other"));
}

/// Two servers whose listings together are long give each one's count and the
/// servers to ask for; one server named is listed whole, however long.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_listing_of_every_server_too_long_to_show_gives_counts_and_the_servers_to_ask_for() {
    let mut cfg = serde_json::to_value(fixture_config()).unwrap();
    let servers = &mut cfg["capabilities"]["mcp"]["configurations"]["servers"];
    let template = servers["fixture"].clone();
    *servers = json!({});
    for id in ["a", "b"] {
        let mut server = template.clone();
        server["env"][FIXTURE_EXTRA_ENV] = json!("25");
        servers[id] = server;
    }
    let capability = McpCapability::default();
    configure_mcp_state(
        &serde_json::from_value(cfg).unwrap(),
        capability.manager.clone(),
        capability.published.state.clone(),
        false,
    );
    wait_for_refresh(&capability.published.state).await;
    let list = tool_named(&capability, "mcp_list_tools");

    let all = run_json(&list, json!({})).await;
    assert_eq!(all["code"], "truncated", "{all}");
    assert_eq!(
        all["next"],
        "Too long to list for every server at once. Call `mcp_list_tools` again with `server` \
         set to one of these names, each with its number of tools: `a` (26), `b` (26)."
    );
    for id in ["a", "b"] {
        assert_eq!(all["data"]["servers"][id], json!({"count": 26}), "{all}");
    }

    // A tool no server has is still said not to exist when the listing is
    // counts only.
    let missing = run_json(&list, json!({"tool": "nope"})).await;
    assert_eq!(missing["code"], "truncated", "{missing}");
    assert!(
        missing["summary"]
            .as_str()
            .unwrap()
            .starts_with("no tool \"nope\" on any of the 2 servers;"),
        "{missing}"
    );
    assert!(
        missing["next"]
            .as_str()
            .unwrap()
            .starts_with("No tool \"nope\" on any of these servers. Too long to list"),
        "{missing}"
    );
    assert_eq!(missing["data"]["servers"]["a"], json!({"count": 26}));

    let one = run_json(&list, json!({"server": "a"})).await;
    assert_eq!(one["code"], "ok", "{one}");
    let entry = &one["data"]["servers"]["a"];
    assert_eq!(entry["count"], 26);
    assert_eq!(entry["tools"].as_str().unwrap().lines().count(), 26);

    capability
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
}

/// What a weak model reads of each management tool: when to use it, and the
/// next tool to reach for. Pinned word for word.
#[test]
fn the_management_tools_say_when_to_use_them() {
    let capability = McpCapability::default();
    let said: Vec<(String, String)> = capability
        .tools()
        .into_iter()
        .map(|tool| (tool.def.name, tool.def.description))
        .collect();
    let said: Vec<(&str, &str)> = said
        .iter()
        .map(|(name, text)| (name.as_str(), text.as_str()))
        .collect();
    assert_eq!(
        said,
        [
            (
                "mcp_list_servers",
                "List the configured MCP servers and whether each is connected. Use it when an MCP tool fails or is missing."
            ),
            (
                "mcp_list_tools",
                "List the tools of MCP servers, one line each: the name to call, then what it does. Use it to find a tool or, with `tool`, to get one tool's argument schema."
            ),
            (
                "mcp_call_tool",
                "Call an MCP server's tool by server and tool name. Use it for a tool that has no `mcp__` name of its own; get names and argument schemas from `mcp_list_tools`."
            ),
            (
                "mcp_list_resources",
                "List the resources (files, records) MCP servers offer to read. Read one with `mcp_read_resource`."
            ),
            (
                "mcp_read_resource",
                "Read one MCP resource by its URI, taken from `mcp_list_resources`."
            ),
            (
                "mcp_list_prompts",
                "List the prompt templates MCP servers offer. Render one with `mcp_get_prompt`."
            ),
            (
                "mcp_get_prompt",
                "Render one MCP prompt template by name, taken from `mcp_list_prompts`, with its arguments."
            ),
        ]
    );
}
