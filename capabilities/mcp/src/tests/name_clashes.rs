//! Two servers or tools of one name: suffixes, home names and which one runs.

use std::sync::Arc;

use capabilities_core::Lifecycle;
use serde_json::json;

use super::names::{fixture_exe_dir, name_of, names, plugin_fixture};
use super::{fixture_config, run_json, scratch_folder, tool_named, wait_for_refresh, StubPlugins};
use crate::capability::dynamic_tool;
use crate::dynamic_tools::{dedupe_exposed_tool_names, discovered_tool};
use crate::inventory::DiscoveredTool;
use crate::names::ServerNames;
use crate::refresh::configure_mcp_state;
use crate::server_config::parse_server_configs;
use crate::McpCapability;

fn discovered(server: &str, names: &ServerNames, original: &str) -> DiscoveredTool {
    discovered_tool(
        server,
        names,
        false,
        rmcp::model::Tool::new(original.to_owned(), "", rmcp::model::JsonObject::new()),
    )
}

/// A name the clamp cut gives way to a sibling's own: the server whose id
/// sorts first does not push a whole name aside.
#[test]
fn a_clamped_name_never_pushes_a_whole_one_to_a_suffix() {
    let names = names(&[("a", None), ("b", None)]);
    // `a`'s tool is long and is cut to 64 bytes; `b`'s own tool is exactly what it was cut to.
    let long_tool = "t".repeat(80);
    let (cut, clamped) = names.exposed("a", &long_tool);
    assert!(clamped);
    assert_eq!(cut.len(), 64);
    let whole_tool = cut.strip_prefix("mcp__a__").unwrap().to_owned();
    let (whole, was_cut) = names.exposed("a", &whole_tool);
    assert!(!was_cut);
    assert_eq!(whole, cut, "the same text, one cut and one whole");

    let make = |tool: &str, original: &str| {
        let (exposed_name, clamped) = names.exposed("a", original);
        DiscoveredTool {
            server: "a".to_owned(),
            server_name: "a".to_owned(),
            original_name: tool.to_owned(),
            exposed_name,
            clamped,
            home_name: None,
            home_clamped: false,
            description: String::new(),
            parameters: json!({}),
            read_only: false,
        }
    };
    // The long tool comes first, as its server's tools may.
    let tools =
        dedupe_exposed_tool_names(vec![make("long", &long_tool), make("whole", &whole_tool)]);
    assert_eq!(tools[1].exposed_name, whole, "the whole name stays");
    assert_ne!(tools[0].exposed_name, whole);
    assert!(
        tools[0].exposed_name.ends_with("_2"),
        "{}",
        tools[0].exposed_name
    );
    assert!(tools[0].exposed_name.len() <= 64);
}

/// A tool's session rule is bound to its server.
#[test]
fn a_dynamic_tool_is_owned_by_its_servers_id() {
    let names = names(&[("acme/acme", Some("acme"))]);
    let tool = dynamic_tool(
        &McpCapability::default(),
        discovered_tool(
            "acme/acme",
            &names,
            false,
            rmcp::model::Tool::new("echo", "", rmcp::model::JsonObject::new()),
        ),
    );
    assert_eq!(tool.def.name, "mcp__acme__echo");
    assert_eq!(tool.def.owner.as_deref(), Some("acme/acme\necho"));
    // Two tools of one server that come to share a name are not one owner's.
    let dotted = dynamic_tool(
        &McpCapability::default(),
        discovered_tool(
            "acme/acme",
            &names,
            false,
            rmcp::model::Tool::new("e.cho", "", rmcp::model::JsonObject::new()),
        ),
    );
    let underscored = dynamic_tool(
        &McpCapability::default(),
        discovered_tool(
            "acme/acme",
            &names,
            false,
            rmcp::model::Tool::new("e_cho", "", rmcp::model::JsonObject::new()),
        ),
    );
    assert_eq!(dotted.def.name, underscored.def.name);
    assert_ne!(dotted.def.owner, underscored.def.owner);
}

/// The user's `acme` and the plugin's main server beside it: both run, the
/// user's keeps the short name and the plugin's is `acme/acme`; each is
/// reached by `mcp_call_tool` under its name, the plugin's under its id too;
/// a server that fails is told by its name in `failed`; a person reads each
/// tool on its server by that name.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_user_server_and_a_plugins_main_server_of_one_name_both_run() {
    let data = scratch_folder("acme-data");
    let mut down = plugin_fixture("acme", "down", &data);
    if let capabilities_core::PluginMcpTransport::Stdio { command, .. } = &mut down.transport {
        *command = fixture_exe_dir()
            .join("no-such-program")
            .display()
            .to_string();
    }
    let mut cfg = serde_json::to_value(fixture_config()).unwrap();
    let servers = &mut cfg["capabilities"]["mcp"]["configurations"]["servers"];
    servers["acme"] = servers["fixture"].clone();
    servers.as_object_mut().unwrap().remove("fixture");
    let cfg: config::Config = serde_json::from_value(cfg).unwrap();

    let capability = McpCapability::default();
    capability
        .manager
        .set_workspace_dirs(Arc::from([scratch_folder("acme-workspace")]));
    capability
        .manager
        .set_plugin_servers(Some(Arc::new(StubPlugins(vec![
            plugin_fixture("acme", "acme", &data),
            down,
        ]))));
    configure_mcp_state(
        &cfg,
        capability.manager.clone(),
        capability.published.state.clone(),
        false,
    );
    wait_for_refresh(&capability.published.state).await;

    let rows = run_json(&tool_named(&capability, "mcp_list_servers"), json!({})).await;
    let mut shown: Vec<(String, String)> = rows["data"]["servers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            (
                row["name"].as_str().unwrap().to_owned(),
                row["status"].as_str().unwrap().to_owned(),
            )
        })
        .collect();
    shown.sort();
    assert_eq!(shown[0], ("acme".to_owned(), "ok".to_owned()), "{rows}");
    assert_eq!(
        shown[1],
        ("acme/acme".to_owned(), "ok".to_owned()),
        "{rows}"
    );
    assert!(
        shown[2].0 == "acme/down" && shown[2].1.starts_with("error"),
        "{rows}"
    );

    // Two tools, one name each, and a person reads each on its server.
    let user = tool_named(&capability, "mcp__acme__echo");
    let plugin = tool_named(&capability, "mcp__acme__acme__echo");
    assert_eq!(user.def.owner.as_deref(), Some("acme\necho"));
    assert_eq!(plugin.def.owner.as_deref(), Some("acme/acme\necho"));
    // The plugin's tool has the name it would have at home; the user's none.
    assert_eq!(plugin.def.home_name.as_deref(), Some("mcp__acme__echo"));
    assert_eq!(user.def.home_name, None);
    let label = user.def.label(&json!({"message": "x"})).text();
    assert!(
        label.contains("acme") && !label.contains("acme/"),
        "{label}"
    );
    let label = plugin.def.label(&json!({"message": "x"})).text();
    assert!(label.contains("acme/acme"), "{label}");

    // Each is reached under its name, the plugin's under its id too, and the
    // answer says the name.
    let call = tool_named(&capability, "mcp_call_tool");
    for (given, name) in [("acme", "acme"), ("acme/acme", "acme/acme")] {
        let said = run_json(
            &call,
            json!({"server": given, "tool": "echo", "arguments": {"message": "hi"}}),
        )
        .await;
        assert_eq!(said["data"]["server"], name, "{given}: {said}");
    }

    // Every server at once: the failure is under its name.
    let listed = run_json(&tool_named(&capability, "mcp_list_tools"), json!({})).await;
    let failed = listed["data"]["failed"].as_object().unwrap();
    assert_eq!(failed.keys().collect::<Vec<_>>(), ["acme/down"], "{listed}");
    let servers = listed["data"]["servers"].as_object().unwrap();
    assert_eq!(
        servers.keys().collect::<Vec<_>>(),
        ["acme", "acme/acme"],
        "{listed}"
    );

    capability
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
}

/// A plugin's main server the user's server of its name displaced has a home
/// name; no other tool has one.
#[test]
fn a_displaced_main_server_has_the_name_it_has_at_home() {
    let displaced = names(&[("p", None), ("p/p", Some("p")), ("p/other", Some("p"))]);
    assert_eq!(displaced.tool_name("p/p", "search"), "mcp__p__p__search");
    assert_eq!(
        displaced
            .home("p/p", "search")
            .map(|home| home.0)
            .as_deref(),
        Some("mcp__p__search")
    );
    assert_eq!(displaced.home("p/other", "search"), None);
    assert_eq!(displaced.home("p", "search"), None, "the user's own");
    assert_eq!(displaced.home("gone", "search"), None);
    // Sanitized and clamped as its name is.
    let long = "x".repeat(100);
    let (cut, clamped) = displaced.home("p/p", &long).unwrap();
    assert_eq!((cut.len(), clamped), (64, true));
    // At home already: nothing to say.
    let home = names(&[("p/p", Some("p"))]);
    assert_eq!(home.home("p/p", "search"), None);
}

/// A tool whose name another took keeps no one else's: the suffix goes to the
/// one that lost, never to a tool whose own name it is, and a tool whose own
/// name is already what the sanitizer makes of it keeps it before one it changed.
#[test]
fn a_real_numbered_name_is_never_taken_by_a_suffix() {
    let names = names(&[("s", None)]);
    let found = dedupe_exposed_tool_names(
        ["foo.bar", "foo_bar", "foo_bar_2"]
            .map(|original| discovered("s", &names, original))
            .to_vec(),
    );
    let exposed: Vec<(&str, &str)> = found
        .iter()
        .map(|tool| (tool.original_name.as_str(), tool.exposed_name.as_str()))
        .collect();
    assert_eq!(
        exposed,
        [
            ("foo.bar", "mcp__s__foo_bar_3"),
            ("foo_bar", "mcp__s__foo_bar"),
            ("foo_bar_2", "mcp__s__foo_bar_2"),
        ]
    );
}

/// The home names of a displaced server's tools meet and are numbered as the
/// exposed ones are, so a tool's home name is the name it would have at home.
#[test]
fn the_home_names_of_a_displaced_servers_tools_are_numbered_like_the_exposed_ones() {
    let names = names(&[("p", None), ("p/p", Some("p")), ("p/q", Some("p"))]);
    let found = dedupe_exposed_tool_names(vec![
        discovered("p/p", &names, "e.cho"),
        discovered("p/p", &names, "e_cho"),
        discovered("p/q", &names, "e_cho"),
        discovered("p", &names, "e_cho"),
    ]);
    let pairs: Vec<(&str, Option<&str>)> = found
        .iter()
        .map(|tool| (tool.exposed_name.as_str(), tool.home_name.as_deref()))
        .collect();
    assert_eq!(
        pairs,
        [
            ("mcp__p__p__e_cho_2", Some("mcp__p__e_cho_2")),
            ("mcp__p__p__e_cho", Some("mcp__p__e_cho")),
            ("mcp__p__q__e_cho", None),
            ("mcp__p__e_cho", None),
        ]
    );
}

/// A user's server and a plugin's main server that make one part of a tool's
/// name displace each other whatever the spelling: the plugin falls back to
/// its long form, and keeps the name it would have at home.
#[test]
fn a_user_server_displaces_a_plugin_whose_name_sanitizes_alike() {
    let names = names(&[("a_b", None), ("a.b/a.b", Some("a.b"))]);
    assert_eq!(name_of(&names, "a.b/a.b"), "a.b/a.b");
    assert_eq!(names.tool_name("a.b/a.b", "t"), "mcp__a_b__a_b__t");
    assert_eq!(
        names.home("a.b/a.b", "t"),
        Some(("mcp__a_b__t".to_owned(), false))
    );
    assert_eq!(names.tool_name("a_b", "t"), "mcp__a_b__t");
    assert_eq!(names.home("a_b", "t"), None);
}

/// The home name is shorter than the exposed one, so a tool can be cut at the
/// exposed name and whole at home: it keeps its plain home name against a
/// sibling that is cut down to the same text there, whichever came first.
#[test]
fn a_tool_whole_at_home_keeps_its_home_name_against_a_sibling_cut_to_it() {
    let names = names(&[("p", None), ("p/p", Some("p"))]);
    // `mcp__p__` and the tool is 63 bytes at home: whole. The sibling starts
    // with it and is cut to 64 at home, its trailing `_` stripped: the same.
    let whole = "x".repeat(55);
    let sibling = format!("{whole}_zz");
    let found = dedupe_exposed_tool_names(vec![
        discovered("p/p", &names, &sibling),
        discovered("p/p", &names, &whole),
    ]);
    let (y, x) = (&found[0], &found[1]);
    assert!(y.clamped && x.clamped, "both are cut at the exposed name");
    assert!(!x.home_clamped && y.home_clamped);
    assert_eq!(
        x.home_name.as_deref(),
        Some(format!("mcp__p__{whole}").as_str())
    );
    assert_ne!(y.home_name, x.home_name);
    assert!(y.home_name.as_deref().unwrap().ends_with("_2"));
    // At the exposed names the sibling came first and both are cut, so the
    // order they came in holds.
    assert_ne!(y.exposed_name, x.exposed_name);
}

/// What the capability keeps of the servers a person wrote is what
/// `capabilities_core::mcp_user_server_usable` says: both read an entry with
/// `read_mcp_user_server`, and the agent asks it for a server that is not
/// loaded, so a plugin's main server is named alike for the model and for
/// people.
#[test]
fn the_servers_the_capability_runs_are_the_ones_the_shared_rule_calls_usable() {
    let entries = [
        ("fs", json!({"transport": "stdio", "command": "x"})),
        (
            "remote",
            json!({"transport": "http", "url": "https://e.test"}),
        ),
        ("no-transport", json!({"command": "x"})),
        ("no-command", json!({"transport": "stdio"})),
        ("bad-transport", json!({"transport": "ssh", "command": "x"})),
        ("wrong-type", json!({"transport": "http", "url": 3})),
        ("not-an-object", json!("stdio")),
        ("acme_", json!({"transport": "stdio", "command": "x"})),
        ("_acme", json!({"transport": "stdio", "command": "x"})),
        ("acme.", json!({"transport": "stdio", "command": "x"})),
        ("a__b", json!({"transport": "stdio", "command": "x"})),
        (
            "bad-secret",
            json!({"transport": "stdio", "command": "x",
                "secrets": [{"env": "lower", "label": "L"}]}),
        ),
        (
            "env-twice",
            json!({"transport": "stdio", "command": "x", "env": {"A_KEY": "1"},
                "secrets": [{"env": "A_KEY", "label": "L"}]}),
        ),
        (
            "good-secret",
            json!({"transport": "stdio", "command": "x",
                "secrets": [{"env": "A_KEY", "label": "L"}]}),
        ),
    ];
    let servers: serde_json::Map<String, serde_json::Value> = entries
        .iter()
        .map(|(id, entry)| ((*id).to_owned(), entry.clone()))
        .collect();
    let cfg: config::Config = serde_yaml::from_str(
        &json!({"capabilities": {"mcp": {"configurations": {"servers": servers}}}}).to_string(),
    )
    .unwrap();
    let parsed = parse_server_configs(&cfg);
    for (id, entry) in &entries {
        let runs = parsed
            .get(*id)
            .is_some_and(|server| server.refusal().is_none());
        assert_eq!(
            runs,
            capabilities_core::mcp_user_server_usable(id, entry),
            "{id}: {entry}"
        );
    }
}
