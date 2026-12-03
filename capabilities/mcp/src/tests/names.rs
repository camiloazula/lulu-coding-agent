//! What each server is called: the names the model is shown and passes back
//! (`ServerNames`), the names of the tools, and a configured server whose name
//! breaks the rule.

use std::collections::{BTreeMap, HashSet};
use std::sync::{Arc, PoisonError};

use capabilities_core::{Capability, CapabilityContext};
use serde_json::json;

use super::{
    fixture_config, plugin_http, run_json, scratch_folder, tool_named, wait_for_refresh,
    StubPlugins,
};
use crate::manager::{configure_mcp_state, McpManager};
use crate::names::ServerNames;
use crate::server_config::parse_server_configs;
use crate::{McpCapability, ServerConfig};

fn names(entries: &[(&'static str, Option<&'static str>)]) -> ServerNames {
    ServerNames::from_ids(entries.iter().copied())
}

fn name_of<'a>(names: &'a ServerNames, id: &'a str) -> &'a str {
    names.name_of(id)
}

/// A user's server keeps its id as its name; a plugin's server named like its
/// plugin is the plugin's main one and goes by the plugin's name; another goes
/// by `<plugin>/<server>`.
#[test]
fn a_main_server_goes_by_its_plugin_and_the_rest_by_plugin_and_server() {
    let names = names(&[
        ("notes", None),
        ("lulu-exa/lulu-exa", Some("lulu-exa")),
        ("acme/search", Some("acme")),
    ]);
    assert_eq!(name_of(&names, "notes"), "notes");
    assert_eq!(name_of(&names, "lulu-exa/lulu-exa"), "lulu-exa");
    assert_eq!(name_of(&names, "acme/search"), "acme/search");
    // An id that is not configured has no other name.
    assert_eq!(name_of(&names, "gone"), "gone");

    assert_eq!(names.tool_name("notes", "add"), "mcp__notes__add");
    assert_eq!(
        names.tool_name("lulu-exa/lulu-exa", "search"),
        "mcp__lulu-exa__search"
    );
    assert_eq!(
        names.tool_name("acme/search", "find"),
        "mcp__acme__search__find"
    );
}

/// A user's server named like a plugin keeps the short name; the plugin's main
/// server falls back to the long one, and both are there.
#[test]
fn a_user_server_named_like_a_plugin_keeps_the_short_name() {
    let names = names(&[
        ("lulu-exa", None),
        ("lulu-exa/lulu-exa", Some("lulu-exa")),
        ("lulu-exa/other", Some("lulu-exa")),
    ]);
    assert_eq!(name_of(&names, "lulu-exa"), "lulu-exa");
    assert_eq!(name_of(&names, "lulu-exa/lulu-exa"), "lulu-exa/lulu-exa");
    assert_eq!(names.resolve("lulu-exa"), Some("lulu-exa"));
    assert_eq!(
        names.resolve("lulu-exa/lulu-exa"),
        Some("lulu-exa/lulu-exa")
    );
    assert_eq!(
        names.tool_name("lulu-exa", "search"),
        "mcp__lulu-exa__search"
    );
    assert_eq!(
        names.tool_name("lulu-exa/lulu-exa", "search"),
        "mcp__lulu-exa__lulu-exa__search"
    );
}

/// A name never changes because another server of the plugin was added, and a
/// main server's name comes back when the user's server of that name goes.
#[test]
fn a_server_added_later_changes_no_name() {
    let before = names(&[("p/p", Some("p")), ("p/one", Some("p"))]);
    let after = names(&[
        ("p/p", Some("p")),
        ("p/one", Some("p")),
        ("p/two", Some("p")),
    ]);
    for id in ["p/p", "p/one"] {
        assert_eq!(before.name_of(id), after.name_of(id));
        assert_eq!(before.tool_name(id, "t"), after.tool_name(id, "t"), "{id}");
    }
    let with_user = names(&[("p", None), ("p/p", Some("p"))]);
    assert_eq!(with_user.name_of("p/p"), "p/p");
    let without = names(&[("p/p", Some("p"))]);
    assert_eq!(without.name_of("p/p"), "p");
}

/// The model may pass the name or the id; both mean the same server, and a
/// name the user's server has never reaches a plugin's.
#[test]
fn the_name_or_the_id_resolves_to_the_same_server() {
    let names = names(&[
        ("mine", None),
        ("acme/acme", Some("acme")),
        ("acme/docs", Some("acme")),
    ]);
    assert_eq!(names.resolve("mine"), Some("mine"));
    assert_eq!(names.resolve("acme"), Some("acme/acme"));
    assert_eq!(names.resolve("acme/acme"), Some("acme/acme"));
    assert_eq!(names.resolve("acme/docs"), Some("acme/docs"));
    for unknown in ["docs", "Acme", " acme", "acme/", "", "acme__docs"] {
        assert_eq!(names.resolve(unknown), None, "{unknown:?}");
    }
    // The user's `acme` is the user's; the plugin's id still reaches the plugin.
    let both = names_with_user_acme();
    assert_eq!(both.resolve("acme"), Some("acme"));
    assert_eq!(both.resolve("acme/acme"), Some("acme/acme"));
}

fn names_with_user_acme() -> ServerNames {
    names(&[("acme", None), ("acme/acme", Some("acme"))])
}

/// A tool's name is `mcp__` and the parts of the server's name and the tool,
/// joined by `__`: no part holds `__`, the dot of a plugin's name is made
/// safe, and the whole is clamped to 64 bytes.
#[test]
fn a_tools_name_holds_no_double_underscore_but_its_separators() {
    let names = names(&[("my.plugin/s", Some("my.plugin")), ("p/p", Some("p"))]);
    assert_eq!(
        names.tool_name("my.plugin/s", "get"),
        "mcp__my_plugin__s__get"
    );
    // The tool's own `__` and edges are collapsed and trimmed.
    assert_eq!(names.tool_name("p/p", "a__b"), "mcp__p__a_b");
    assert_eq!(names.tool_name("p/p", "__a___b__"), "mcp__p__a_b");
    assert_eq!(names.tool_name("p/p", "a b.c"), "mcp__p__a_b_c");
    assert_eq!(names.tool_name("p/p", "!!!"), "mcp__p__unnamed");

    let long = names.tool_name("p/p", &"x".repeat(200));
    assert_eq!(long.len(), crate::MAX_TOOL_NAME_LEN);
    assert!(long.starts_with("mcp__p__xxx"), "{long}");
}

/// The parts of every name split one way, so two servers' tools meet only
/// through the clamp: a user's tool with a `__` of its own cannot read like a
/// plugin's second part.
#[test]
fn no_two_servers_tools_share_a_name() {
    let names = names(&[
        ("lulu-exa", None),
        ("lulu-exa/lulu-exa", Some("lulu-exa")),
        ("lulu-exa/other", Some("lulu-exa")),
        ("my.plugin/s", Some("my.plugin")),
        ("my_plugin", None),
        ("other", None),
        ("other/other", Some("other")),
    ]);
    let ids = [
        "lulu-exa",
        "lulu-exa/lulu-exa",
        "lulu-exa/other",
        "my.plugin/s",
        "my_plugin",
        "other",
        "other/other",
    ];
    let tools = ["search", "lulu-exa_search", "other_search", "s_get", "get"];
    let mut seen: HashSet<String> = HashSet::new();
    for id in ids {
        for tool in tools {
            let name = names.tool_name(id, tool);
            assert!(
                name.len() <= 64
                    && name
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-'),
                "{name}"
            );
            let rest = name.strip_prefix("mcp__").unwrap();
            assert!(!rest.starts_with('_') && !rest.ends_with('_'), "{name}");
            assert!(seen.insert(name.clone()), "{id} {tool}: {name} is taken");
        }
    }
    assert_eq!(seen.len(), ids.len() * tools.len());
    // The collapse is what keeps the user's `lulu-exa` tool `lulu-exa__search`
    // from reading as the plugin's main server's fallback `search`.
    assert_ne!(
        names.tool_name("lulu-exa", "lulu-exa__search"),
        names.tool_name("lulu-exa/lulu-exa", "search")
    );
}

/// A plugin's name, the server's name in it, or the parts as a tool's name
/// spells them are guessed; a name that fits two is not.
#[test]
fn a_guess_names_the_one_server_given_may_have_meant() {
    let names = names(&[
        ("mine", None),
        ("acme/search", Some("acme")),
        ("acme/docs", Some("acme")),
        ("lulu-tavily/lulu-tavily", Some("lulu-tavily")),
    ]);
    assert_eq!(names.guess("search"), ["acme/search"]);
    assert_eq!(names.guess("acme__docs"), ["acme/docs"]);
    assert_eq!(names.guess("acme").len(), 2);
    assert!(names.guess("mine").is_empty());
    assert!(names.guess("nobody").is_empty());
}

fn cfg_with(servers: &serde_json::Value) -> config::Config {
    serde_json::from_value(json!({
        "capabilities": {"mcp": {"configurations": {"servers": servers}}}
    }))
    .unwrap()
}

/// A configured server whose name cannot be a part of a tool's name is kept as
/// one that is not used, with the reason; the others load as they are.
#[test]
fn a_configured_server_with_a_bad_name_is_refused_with_its_reason() {
    let long = "a".repeat(65);
    let entry = json!({"transport": "http", "url": "https://x.example.test/mcp", "trusted": true});
    let mut servers = serde_json::Map::new();
    for name in [
        "fine",
        "a-b",
        "a_b",
        "A1",
        "notes__local",
        "a.b",
        "a/b",
        "_a",
        "a_",
        "-a",
        "a-",
        "über",
        "with space",
        &long,
    ] {
        servers.insert(name.to_owned(), entry.clone());
    }
    let parsed = parse_server_configs(&cfg_with(&serde_json::Value::Object(servers)));
    assert_eq!(parsed.len(), 14);
    for good in ["fine", "a-b", "a_b", "A1"] {
        assert!(parsed[good].refusal().is_none(), "{good}");
    }
    for (bad, why) in [
        ("notes__local", "`__`"),
        ("a.b", "character other than"),
        ("a/b", "character other than"),
        ("_a", "start and end"),
        ("a_", "start and end"),
        ("-a", "start and end"),
        ("a-", "start and end"),
        ("über", "character other than"),
        ("with space", "character other than"),
        (long.as_str(), "longer than 64"),
    ] {
        let reason = parsed[bad].refusal().unwrap_or_else(|| panic!("{bad}"));
        assert!(reason.contains(why), "{bad}: {reason}");
        assert!(reason.contains("rename it"), "{reason}");
        // What the row shows of it.
        assert_eq!(parsed[bad].transport_name(), "http");
        assert!(parsed[bad].trusted());
    }
    // A name of 65 characters is shown cut to 64, never whole.
    let reason = parsed[long.as_str()].refusal().unwrap();
    assert!(!reason.contains(&long), "{reason}");

    // Names are made of what is used only.
    let names = ServerNames::of(&parsed);
    assert_eq!(names.resolve("fine"), Some("fine"));
    assert_eq!(names.resolve("notes__local"), None);
}

/// A plugin's server takes the key of a refused entry of the user's, and a
/// refused entry is never used for the user's server of that key.
#[test]
fn a_plugins_server_replaces_a_refused_entry_of_its_key() {
    let manager = McpManager::new();
    manager.set_plugin_servers(Some(Arc::new(StubPlugins(vec![plugin_http(
        "acme", "search",
    )]))));
    let cfg = cfg_with(&json!({
        "acme/search": {"transport": "http", "url": "https://user.example.test/mcp"}
    }));
    let servers = manager.server_configs(&cfg, &cfg);
    assert_eq!(servers.len(), 1);
    assert_eq!(servers["acme/search"].plugin(), Some("acme"));
}

/// A server that is not used has a row that says why, never connects, and
/// answers a call with the reason; the others work.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_refused_server_has_a_row_with_its_reason_and_the_others_work() {
    let mut cfg = serde_json::to_value(fixture_config()).unwrap();
    cfg["capabilities"]["mcp"]["configurations"]["servers"]["notes__local"] =
        json!({"transport": "stdio", "command": "never-started"});
    let cfg: config::Config = serde_json::from_value(cfg).unwrap();
    let capability = McpCapability::default();
    capability
        .manager
        .set_workspace_dirs(Arc::from([scratch_folder("refused")]));
    configure_mcp_state(
        &cfg,
        capability.manager.clone(),
        capability.state.clone(),
        false,
    );
    wait_for_refresh(&capability.state).await;

    let statuses = capability.server_statuses();
    let refused = statuses
        .iter()
        .find(|status| status.id == "notes__local")
        .expect("a row");
    assert!(!refused.connected);
    assert!(
        refused
            .status
            .starts_with("error: MCP server \"notes__local\" is not used: "),
        "{}",
        refused.status
    );
    assert!(refused.status.contains("`__`"), "{}", refused.status);
    let fixture = statuses
        .iter()
        .find(|status| status.id == "fixture")
        .unwrap();
    assert_eq!(fixture.status, "ok", "{statuses:?}");

    // `mcp_list_servers` shows it by name, with the reason.
    let listed = run_json(&tool_named(&capability, "mcp_list_servers"), json!({})).await;
    let rows = listed["data"]["servers"].as_array().unwrap();
    let row = rows
        .iter()
        .find(|row| row["name"] == "notes__local")
        .unwrap_or_else(|| panic!("{listed}"));
    assert!(
        row["status"].as_str().unwrap().contains("not used"),
        "{listed}"
    );

    // A call to it is answered with the reason, and one to the other works.
    let call = tool_named(&capability, "mcp_call_tool");
    let said = (call.handler)(
        CapabilityContext::detached(),
        json!({"server": "notes__local", "tool": "x"}),
    )
    .await
    .unwrap_err();
    assert!(said.contains("is not used"), "{said}");
    let ok = run_json(
        &call,
        json!({"server": "fixture", "tool": "echo", "arguments": {"message": "hi"}}),
    )
    .await;
    assert_eq!(ok["data"]["server"], "fixture", "{ok}");

    // Listing every server leaves the refused one out of the way.
    let tools = run_json(&tool_named(&capability, "mcp_list_tools"), json!({})).await;
    assert!(tools["data"]["servers"].get("fixture").is_some(), "{tools}");
    assert!(
        tools["data"]["servers"].get("notes__local").is_none(),
        "{tools}"
    );
    capability
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
}

/// The name or the id of a plugin's server reaches it; a name that is nobody's
/// says which one may be meant, by name.
#[test]
fn the_model_resolves_a_plugins_server_by_name_or_id() {
    let capability = McpCapability::default();
    {
        let mut state = capability
            .state
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        let mut servers: BTreeMap<String, ServerConfig> = BTreeMap::new();
        servers.insert(
            "acme/acme".to_owned(),
            ServerConfig::from_plugin(plugin_http("acme", "acme")),
        );
        servers.insert(
            "acme/docs".to_owned(),
            ServerConfig::from_plugin(plugin_http("acme", "docs")),
        );
        state.servers = servers;
    }
    for given in ["acme", "acme/acme"] {
        let resolved = capability.resolve(given).unwrap();
        assert_eq!(
            (resolved.id.as_str(), resolved.name.as_str()),
            ("acme/acme", "acme")
        );
    }
    let resolved = capability.resolve("acme/docs").unwrap();
    assert_eq!(resolved.name, "acme/docs");
    let error = capability.resolve("docs").err().unwrap();
    assert_eq!(error, "No MCP server \"docs\". Pass server \"acme/docs\".");
}
