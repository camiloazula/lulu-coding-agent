//! The tool a canonical name reserves: the server's own tool behind a plugin's
//! `web_search` alias is reached as `web_search` and no other way. It has no
//! `mcp__` wrapper, `mcp_list_tools` lists it as `web_search`, and
//! `mcp_call_tool` refuses it (under any spelling the model may have seen)
//! with the name to call.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use capabilities_core::{
    CanonicalTool, Capability as _, PluginMcpTransport, ToolAlias, WithheldReason, WithheldTool,
    MAX_ERROR_BYTES,
};
use rmcp::model::{JsonObject, Tool as McpTool};
use serde_json::json;

use super::names::plugin_fixture;
use super::{
    configure_mcp_state, fixture_config, plugin_http, run_json, scratch_folder, tool_named,
    wait_for_refresh, StubPlugins, FIXTURE_CALLS_ENV, FIXTURE_EXTRA_ENV,
};
use crate::dynamic_tools::{dedupe_exposed_tool_names, discovered_tool};
use crate::names::ServerNames;
use crate::transport::split_tools;
use crate::{McpCapability, ServerConfig};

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

/// The plugin `acme`'s main server, running the fixture: `echo` is the
/// alias's tool and `extra_00` another. Each call it gets is a line of
/// `calls`.
async fn acme_serving_web_search(calls: &Path) -> McpCapability {
    let data = scratch_folder("reserved-data");
    let mut server = plugin_fixture("acme", "acme", &data);
    server.aliases = vec![echo_alias("acme")];
    if let PluginMcpTransport::Stdio { env, .. } = &mut server.transport {
        env.insert(FIXTURE_EXTRA_ENV.to_owned(), "1".to_owned());
        env.insert(FIXTURE_CALLS_ENV.to_owned(), calls.display().to_string());
    }
    let mut cfg = serde_json::to_value(fixture_config()).unwrap();
    cfg["capabilities"]["mcp"]["configurations"]["servers"] = json!({});
    let cfg: config::Config = serde_json::from_value(cfg).unwrap();
    let capability = McpCapability::default();
    capability
        .manager
        .set_workspace_dirs(Arc::from([scratch_folder("reserved-workspace")]));
    capability
        .manager
        .set_plugin_servers(Some(Arc::new(StubPlugins(vec![server]))));
    configure_mcp_state(
        &cfg,
        capability.manager.clone(),
        capability.state.clone(),
        false,
    );
    wait_for_refresh(&capability.state).await;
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
        json!({"tool": "web_search"}),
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
    let said = crate::tools::reserved_tool("acme", "echo", CanonicalTool::WebSearch);
    assert_eq!(
        said,
        "\"echo\" on MCP server \"acme\" is served as web_search, not through mcp_call_tool. \
         Next: call web_search (query, optional max_results)."
    );
    let long = "x".repeat(600);
    let said = crate::tools::reserved_tool("acme", &long, CanonicalTool::WebSearch);
    assert!(said.len() <= MAX_ERROR_BYTES, "{}", said.len());
    assert!(said.contains("call web_search"), "{said}");
}
