//! The tool a canonical name reserves: the server's own tool behind a plugin's
//! `web_search` alias is reached as `web_search` and no other way. It has no
//! `mcp__` wrapper, `mcp_list_tools` lists it as `web_search`, and
//! `mcp_call_tool` refuses it (under any spelling the model may have seen)
//! with the name to call.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use capabilities_core::{
    CanonicalTool, Capability as _, CapabilityContext, Lifecycle, PluginMcpTransport, ToolAlias,
    WithheldReason, WithheldTool, MAX_ERROR_BYTES,
};
use rmcp::model::{JsonObject, Tool as McpTool};
use serde_json::json;

use super::names::plugin_fixture;
use super::{
    configure_mcp_state, fixture_config, plugin_http, run_json, scratch_folder, tool_named,
    wait_for_refresh, StubPlugins, FIXTURE_CALLS_ENV, FIXTURE_EXTRA_ENV, FIXTURE_TOOL_ENV,
};
use crate::capability::{named_tool, reserved_tool};
use crate::dynamic_tools::{dedupe_exposed_tool_names, discovered_tool};
use crate::names::ServerNames;
use crate::server_config::ServerConfig;
use crate::transport::split_tools;
use crate::McpCapability;

/// `web_search` served by the fixture's `echo`, `query` as its `message`.
fn echo_alias(server: &str) -> ToolAlias {
    ToolAlias {
        canonical: CanonicalTool::WebSearch,
        server: server.to_owned(),
        tool: "echo".to_owned(),
        args: BTreeMap::from([("query".to_owned(), "message".to_owned())]),
    }
}

fn tool(name: &str) -> McpTool {
    McpTool::new(name.to_owned(), "Does a thing.", JsonObject::new())
}

fn held(tool: &str, reason: WithheldReason) -> WithheldTool {
    WithheldTool {
        tool: tool.to_owned(),
        reason,
    }
}

/// The plugin `acme`'s main server, running the fixture: `echo` is one tool
/// and `extra_00` another, and `alias` (a tool name, when there is one) is the
/// tool the plugin's `web_search` alias names. Each call the server gets is a
/// line of `calls`.
fn acme(alias: Option<&str>, calls: &Path) -> capabilities_core::PluginMcpServer {
    let data = scratch_folder("reserved-data");
    let mut server = plugin_fixture("acme", "acme", &data);
    server.aliases = alias
        .map(|tool| ToolAlias {
            tool: tool.to_owned(),
            ..echo_alias("acme")
        })
        .into_iter()
        .collect();
    if let PluginMcpTransport::Stdio { env, .. } = &mut server.transport {
        env.insert(FIXTURE_EXTRA_ENV.to_owned(), "1".to_owned());
        env.insert(FIXTURE_CALLS_ENV.to_owned(), calls.display().to_string());
    }
    server
}

/// `server` configured as the capability's one server, and discovered.
async fn serve(capability: &McpCapability, server: capabilities_core::PluginMcpServer) {
    let mut cfg = serde_json::to_value(fixture_config()).unwrap();
    cfg["capabilities"]["mcp"]["configurations"]["servers"] = json!({});
    let cfg: config::Config = serde_json::from_value(cfg).unwrap();
    capability
        .manager
        .set_workspace_dirs(Arc::from([scratch_folder("reserved-workspace")]));
    capability
        .manager
        .set_plugin_servers(Some(Arc::new(StubPlugins(vec![server]))));
    configure_mcp_state(
        &cfg,
        capability.manager.clone(),
        capability.published.state.clone(),
        false,
    );
    wait_for_refresh(&capability.published.state).await;
}

async fn acme_serving_web_search(calls: &Path) -> McpCapability {
    let capability = McpCapability::default();
    serve(&capability, acme(Some("echo"), calls)).await;
    capability
}

fn calls_made(calls: &Path) -> Vec<String> {
    std::fs::read_to_string(calls)
        .unwrap_or_default()
        .lines()
        .map(str::to_owned)
        .collect()
}

/// The server's tool behind the alias takes no wrapper; its line is the
/// canonical tool's; asking for it under any name gets that line and the
/// contract's schema; calling it through `mcp_call_tool` is refused, under
/// every spelling, with the name to call, and the server never sees the call;
/// the canonical tool itself still reaches it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_reserved_tool_is_listed_and_called_only_as_its_canonical_name() {
    let calls = scratch_folder("reserved-calls").join("calls");
    let capability = acme_serving_web_search(&calls).await;

    let names: Vec<String> = capability
        .tools()
        .into_iter()
        .map(|tool| tool.def.name)
        .collect();
    assert!(!names.contains(&"mcp__acme__echo".to_owned()), "{names:?}");
    assert!(
        names.contains(&"mcp__acme__extra_00".to_owned()),
        "{names:?}"
    );
    assert!(names.contains(&"web_search".to_owned()), "{names:?}");

    // A server whose tool is reserved is not empty: the line is the name to call.
    let list = tool_named(&capability, "mcp_list_tools");
    let whole = run_json(&list, json!({"server": "acme"})).await;
    let entry = &whole["data"]["servers"]["acme"];
    assert_eq!(entry["count"], 2, "{whole}");
    let lines: Vec<&str> = entry["tools"].as_str().unwrap().lines().collect();
    assert!(
        lines.contains(&"web_search: Search the web for information [read-only]"),
        "{whole}"
    );
    assert!(lines.iter().all(|line| !line.contains("echo")), "{whole}");
    assert!(entry.get("via_mcp_call_tool").is_none(), "{whole}");

    for args in [
        json!({"server": "acme", "tool": "echo"}),
        json!({"server": "acme", "tool": "mcp__acme__echo"}),
        json!({"tool": "mcp__acme__echo"}),
        json!({"server": "acme", "tool": "`echo`"}),
        json!({"server": "acme", "tool": "echo: Echo fixture text. [read-only]"}),
        json!({"server": "acme", "tool": "web_search"}),
    ] {
        let body = run_json(&list, args.clone()).await;
        let entry = &body["data"]["servers"]["acme"];
        assert_eq!(entry["count"], 1, "{args}: {body}");
        assert_eq!(
            entry["tools"], "web_search: Search the web for information [read-only]",
            "{args}: {body}"
        );
        assert_eq!(
            entry["input_schema"],
            CanonicalTool::WebSearch.tool_def().parameters,
            "the contract's schema, not the vendor's: {args}: {body}"
        );
    }

    // With no server given the canonical name is found on every server that
    // serves it, and the answer says so.
    for tool in [
        "web_search",
        "`web_search`",
        "web_search: Search the web for information",
    ] {
        let body = run_json(&list, json!({"tool": tool})).await;
        assert_eq!(
            body["summary"], "tool \"web_search\" found on acme",
            "{tool}: {body}"
        );
        let entry = &body["data"]["servers"]["acme"];
        assert_eq!(
            entry["tools"], "web_search: Search the web for information [read-only]",
            "{tool}: {body}"
        );
        assert_eq!(
            entry["input_schema"],
            CanonicalTool::WebSearch.tool_def().parameters,
            "{tool}: {body}"
        );
    }

    let call = tool_named(&capability, "mcp_call_tool");
    for tool in [
        "echo",
        "Echo ",
        "mcp__acme__echo",
        "`echo`",
        "echo: Echo fixture text. [read-only]",
        "web_search",
    ] {
        let body = run_json(
            &call,
            json!({"server": "acme", "tool": tool, "arguments": {"message": "hi"}}),
        )
        .await;
        assert_ne!(body["code"], "ok", "{tool}: {body}");
        let said = body["error"].as_str().unwrap();
        assert!(
            said.contains("served as web_search")
                && said.contains("Next: call web_search (query, optional max_results)."),
            "{tool}: {said}"
        );
        assert!(!said.contains("No such tool"), "{tool}: {said}");
    }
    // The id reads the same as the name.
    let by_id = run_json(&call, json!({"server": "acme/acme", "tool": "echo"})).await;
    assert!(
        by_id["error"].as_str().unwrap().contains("web_search"),
        "{by_id}"
    );
    assert!(
        calls_made(&calls).is_empty(),
        "no refused call reached the server"
    );

    // Another tool of the server is still sent (the fixture refuses it, as it
    // has no such tool, in the server's own words).
    let other = run_json(
        &call,
        json!({"server": "acme", "tool": "mcp__acme__extra_00"}),
    )
    .await;
    assert!(
        !other["error"].as_str().unwrap().contains("served as"),
        "{other}"
    );
    assert_eq!(calls_made(&calls), ["extra_00"], "the server saw it");

    // The canonical tool reaches it, as the alias maps the arguments.
    let search = tool_named(&capability, "web_search");
    let said = run_json(&search, json!({"query": "rust"})).await;
    assert_eq!(said["code"], "ok", "{said}");
    assert_eq!(said["data"]["server"], "acme", "{said}");
    assert!(calls_made(&calls).contains(&"echo".to_owned()));

    capability
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
}

/// A tool is reserved by the letters, digits and `_ - . /` of its name, as a
/// withheld one is, and by the `mcp__` names it had; another tool is not.
#[test]
fn a_reserved_tool_is_found_under_every_spelling_a_server_may_read_as_it() {
    let mut server = plugin_http("acme", "acme");
    server.aliases = vec![echo_alias("acme")];
    let cfg = ServerConfig::from_plugin(server);
    for spelling in ["echo", "Echo", " echo\n", "\u{feff}echo", "ec\u{200b}ho"] {
        assert!(cfg.reserved(spelling).is_some(), "{spelling:?}");
    }
    for other in ["echo2", "ech", "", "  ", "$%"] {
        assert!(cfg.reserved(other).is_none(), "{other:?}");
    }

    // A main server the user's displaced goes by two names: both are the old
    // `mcp__` spellings.
    let displaced = ServerNames::from_ids([("p", None), ("p/p", Some("p"))]);
    assert_eq!(
        displaced.spellings("p/p", "search"),
        ["mcp__p__p__search", "mcp__p__search"]
    );
    let home = ServerNames::from_ids([("p/p", Some("p"))]);
    assert_eq!(home.spellings("p/p", "search"), ["mcp__p__search"]);
}

/// What discovery does with a listing: the reserved tool is no wrapper and
/// takes no name from its siblings; a withheld tool says why; an alias to a
/// tool the server lacks reserves nothing.
#[test]
fn discovery_gives_a_reserved_tool_no_wrapper_and_no_name() {
    let mut server = plugin_http("p", "p");
    server.aliases = vec![ToolAlias {
        tool: "web_search_exa".to_owned(),
        ..echo_alias("p")
    }];
    let cfg = ServerConfig::from_plugin(server);
    let listed = vec![
        tool("web_search_exa"),
        tool("web.search.exa"),
        tool("other"),
    ];
    let split = split_tools("p/p", &cfg, listed);
    assert_eq!(split.notes, ["serves web_search"]);
    assert_eq!(split.aliases.len(), 1);
    let kept: Vec<&str> = split.wrappers.iter().map(|tool| &*tool.name).collect();
    assert_eq!(kept, ["web.search.exa", "other"]);
    // The sibling the sanitizer makes of the same name keeps it whole.
    let names = ServerNames::from_ids([("p/p", Some("p"))]);
    let wrappers = split
        .wrappers
        .into_iter()
        .map(|tool| discovered_tool("p/p", &names, false, tool))
        .collect();
    let wrappers = dedupe_exposed_tool_names(wrappers);
    assert_eq!(wrappers[0].exposed_name, "mcp__p__web_search_exa");

    // Not listed: nothing is published, and nothing is reserved away.
    let split = split_tools("p/p", &cfg, vec![tool("other")]);
    assert_eq!(split.notes, ["web_search: tool not found: web_search_exa"]);
    assert!(split.aliases.is_empty());
    assert_eq!(split.wrappers.len(), 1);

    // A claimant another plugin shadows: its search tool is withheld, with
    // who serves the name; a switched-off one says so.
    let mut shadowed = plugin_http("beta", "beta");
    shadowed.withheld_tools = vec![
        held(
            "search",
            WithheldReason::ServedBy {
                canonical: CanonicalTool::WebSearch,
                plugin: "alpha".to_owned(),
            },
        ),
        held("lookup", WithheldReason::SwitchedOff),
    ];
    let cfg = ServerConfig::from_plugin(shadowed);
    let split = split_tools(
        "beta/beta",
        &cfg,
        vec![tool("search"), tool("lookup"), tool("fetch")],
    );
    assert_eq!(
        split.notes,
        [
            "search withheld: web_search is served by alpha",
            "lookup withheld: switched off by the config"
        ]
    );
    assert_eq!(split.wrappers.len(), 1);
}

/// The refusal fits the envelope however long the name it quotes is, and always
/// says the name to call.
#[test]
fn the_refusal_says_the_name_to_call_within_the_envelope() {
    let said = crate::tools::reserved_tool("acme", "echo", CanonicalTool::WebSearch, true);
    assert_eq!(
        said,
        "\"echo\" on MCP server \"acme\" is served as web_search, not through mcp_call_tool. \
         Next: call web_search (query, optional max_results)."
    );
    let long = "x".repeat(600);
    let said = crate::tools::reserved_tool("acme", &long, CanonicalTool::WebSearch, true);
    assert!(said.len() <= MAX_ERROR_BYTES, "{}", said.len());
    assert!(said.contains("call web_search"), "{said}");
}

/// A server's tool that the reserved one took the name of, or a real tool
/// called `web_search`, is not reserved: the reserved tool holds no name, so a
/// sibling the sanitizer makes of the same name now has it, and
/// `mcp_call_tool` calls the sibling, not refuses it.
#[test]
fn a_tool_that_holds_the_name_of_a_reserved_one_is_not_reserved() {
    let server = || {
        let mut server = plugin_http("p", "p");
        server.aliases = vec![ToolAlias {
            tool: "web_search_exa".to_owned(),
            ..echo_alias("p")
        }];
        server
    };
    let with = |listed: Vec<McpTool>| {
        let capability = McpCapability::default();
        let server = server();
        let id = server.id();
        let servers = BTreeMap::from([(id.clone(), ServerConfig::from_plugin(server))]);
        let names = ServerNames::of(&servers);
        let split = split_tools(&id, &servers[&id], listed);
        let wrappers = split
            .wrappers
            .into_iter()
            .map(|tool| discovered_tool(&id, &names, false, tool))
            .collect();
        {
            let mut state = capability.published.state.write().unwrap();
            state.servers = servers;
            state.tools = dedupe_exposed_tool_names(wrappers);
            state.aliases = split.aliases;
        }
        capability
    };

    let crowded = with(vec![
        tool("web_search_exa"),
        tool("web.search.exa"),
        tool("web_search"),
    ]);
    let reserved = |name: &str| reserved_tool(&crowded, "p/p", name, false);
    assert!(reserved("web_search_exa").is_some(), "its own name");
    assert!(
        reserved("mcp__p__web_search_exa").is_none(),
        "the sibling has the name it had"
    );
    assert!(reserved("web_search").is_none(), "a real tool of that name");
    assert!(reserved("mcp__p__web_search").is_none());
    assert!(reserved("web.search.exa").is_none());

    // Alone, the old name and the canonical name are the reserved tool's.
    let alone = with(vec![tool("web_search_exa")]);
    assert!(reserved_tool(&alone, "p/p", "mcp__p__web_search_exa", false).is_some());
    assert!(reserved_tool(&alone, "p/p", "web_search", false).is_some());
    // With no server given, a tool's own name is left to the listing.
    assert!(named_tool(&alone, None, "web_search_exa").server.is_none());
    assert!(named_tool(&alone, None, "web_search").server.is_none());
    assert_eq!(
        named_tool(&alone, None, "mcp__p__web_search_exa")
            .server
            .as_deref(),
        Some("p/p")
    );
}

/// The tool is found as it is reserved, by the key of its name: a server that
/// lists `Web_Search_Exa` for the alias's `web_search_exa` serves the canonical
/// tool, which is called by the spelling the server lists.
#[test]
fn an_alias_is_published_for_the_tool_by_the_key_of_its_name() {
    let mut server = plugin_http("p", "p");
    server.aliases = vec![ToolAlias {
        tool: "web_search_exa".to_owned(),
        ..echo_alias("p")
    }];
    let cfg = ServerConfig::from_plugin(server);
    let split = split_tools("p/p", &cfg, vec![tool("Web_Search_Exa"), tool("other")]);
    assert_eq!(split.notes, ["serves web_search"]);
    assert_eq!(split.aliases.len(), 1);
    assert_eq!(split.aliases[0].alias.tool, "Web_Search_Exa");
    assert_eq!(split.wrappers.len(), 1, "the tool takes no wrapper");

    // The exact name wins a tie; both are reserved.
    let split = split_tools(
        "p/p",
        &cfg,
        vec![tool("Web_Search_Exa"), tool("web_search_exa")],
    );
    assert_eq!(split.aliases[0].alias.tool, "web_search_exa");
    assert!(split.wrappers.is_empty());
}

/// An alias whose tool the server does not list serves nothing: the name to
/// call is not there, so the refusal of that tool says so and does not send the
/// model to `web_search`, and no listing names it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_reserved_tool_the_server_does_not_list_says_the_search_is_not_available() {
    let calls = scratch_folder("reserved-missing").join("calls");
    let capability = McpCapability::default();
    serve(&capability, acme(Some("nope"), &calls)).await;
    assert!(capability
        .tools()
        .iter()
        .all(|tool| tool.def.name != "web_search"));

    let call = tool_named(&capability, "mcp_call_tool");
    let body = run_json(&call, json!({"server": "acme", "tool": "nope"})).await;
    let said = body["error"].as_str().unwrap();
    assert!(said.contains("not available here"), "{said}");
    assert!(!said.contains("Next: call web_search"), "{said}");

    let list = tool_named(&capability, "mcp_list_tools");
    let listed = run_json(&list, json!({"server": "acme"})).await;
    assert!(
        !listed["data"]["servers"]["acme"]["tools"]
            .as_str()
            .unwrap()
            .contains("web_search:"),
        "{listed}"
    );
    capability
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
}

/// A wrapper built before its tool was reserved (a bundle's tool list is
/// older than the config) is refused by the config the call runs with, and
/// the server never sees it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_wrapper_built_before_the_tool_was_reserved_is_refused() {
    let calls = scratch_folder("reserved-stale").join("calls");
    let capability = McpCapability::default();
    serve(&capability, acme(None, &calls)).await;
    let stale = tool_named(&capability, "mcp__acme__echo");
    let said = run_json(&stale, json!({"message": "before"})).await;
    assert_eq!(said["server"], "acme", "{said}");
    assert_eq!(calls_made(&calls), ["echo"]);

    // The plugin now owns `web_search`, served by `echo`.
    serve(&capability, acme(Some("echo"), &calls)).await;
    let refused = (stale.handler)(CapabilityContext::detached(), json!({"message": "after"}))
        .await
        .unwrap_err()
        .to_string();
    assert!(refused.contains("served as web_search"), "{refused}");
    assert_eq!(
        calls_made(&calls),
        ["echo"],
        "the server saw only the first"
    );
    capability
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
}

/// The server lists the tool but discovery published no alias (it timed out
/// then, or a reload cut it short): the tool is not listed under its own name
/// either, and asking for it, or calling it, says that `web_search` is not
/// available, so the model is not shown a tool every call to which is refused.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_listed_reserved_tool_whose_alias_is_not_served_is_not_offered() {
    let calls = scratch_folder("reserved-unserved").join("calls");
    let capability = acme_serving_web_search(&calls).await;
    {
        let mut state = capability.published.state.write().unwrap();
        state.aliases.clear();
        assert!(!state.refreshing);
    }
    let list = tool_named(&capability, "mcp_list_tools");
    let whole = run_json(&list, json!({"server": "acme"})).await;
    let entry = &whole["data"]["servers"]["acme"];
    assert_eq!(entry["count"], 1, "only extra_00: {whole}");
    let text = entry.to_string();
    assert!(
        !text.contains("echo") && !text.contains("web_search"),
        "{whole}"
    );

    for tool in ["echo", "mcp__acme__echo", "web_search"] {
        let body = run_json(&list, json!({"server": "acme", "tool": tool})).await;
        assert_eq!(body["code"], "error", "{tool}: {body}");
        let said = body["error"].as_str().unwrap();
        assert!(said.contains("not available here"), "{tool}: {said}");
        assert!(body.get("data").is_none(), "no vendor schema: {body}");
    }
    // Nothing serves the name and no server has a tool of it: no tool.
    let none = run_json(&list, json!({"tool": "web_search"})).await;
    assert!(
        none["summary"]
            .as_str()
            .unwrap()
            .contains("no tool \"web_search\""),
        "{none}"
    );
    let call = tool_named(&capability, "mcp_call_tool");
    let body = run_json(&call, json!({"server": "acme", "tool": "echo"})).await;
    assert!(
        body["error"]
            .as_str()
            .unwrap()
            .contains("not available here"),
        "{body}"
    );
    assert!(calls_made(&calls).is_empty());
    capability
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
}

/// A name a plugin serves and a user's server has as a real tool: with no
/// server given, both are answered, the plugin's as the canonical tool with the
/// contract's schema and the user's with its own, and the summary names both.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_name_a_plugin_serves_and_a_user_server_has_is_answered_on_both() {
    let calls = scratch_folder("reserved-both").join("calls");
    let mut cfg = serde_json::to_value(fixture_config()).unwrap();
    let servers = &mut cfg["capabilities"]["mcp"]["configurations"]["servers"];
    servers["mine"] = servers["fixture"].clone();
    servers.as_object_mut().unwrap().remove("fixture");
    servers["mine"]["env"][FIXTURE_TOOL_ENV] = json!("web_search");
    let cfg: config::Config = serde_json::from_value(cfg).unwrap();
    let capability = McpCapability::default();
    capability
        .manager
        .set_workspace_dirs(Arc::from([scratch_folder("reserved-both-workspace")]));
    capability
        .manager
        .set_plugin_servers(Some(Arc::new(StubPlugins(vec![acme(
            Some("echo"),
            &calls,
        )]))));
    configure_mcp_state(
        &cfg,
        capability.manager.clone(),
        capability.published.state.clone(),
        false,
    );
    wait_for_refresh(&capability.published.state).await;

    let list = tool_named(&capability, "mcp_list_tools");
    let body = run_json(&list, json!({"tool": "web_search"})).await;
    assert_eq!(body["code"], "ok", "{body}");
    assert_eq!(
        body["summary"], "tool \"web_search\" found on acme, mine",
        "{body}"
    );
    let servers = &body["data"]["servers"];
    assert_eq!(
        servers["acme"]["tools"], "web_search: Search the web for information [read-only]",
        "{body}"
    );
    assert_eq!(
        servers["acme"]["input_schema"],
        CanonicalTool::WebSearch.tool_def().parameters,
        "{body}"
    );
    assert_eq!(
        servers["mine"]["tools"], "mcp__mine__web_search: Echo fixture text",
        "{body}"
    );
    assert_eq!(
        servers["mine"]["input_schema"]["properties"]["message"]["type"], "string",
        "its own schema: {body}"
    );
    capability
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
}
