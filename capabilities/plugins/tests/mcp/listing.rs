//! A bundled server's tools, listed under the plugin's name and the server's.

use super::*;

/// A fixture plugin bundling a stdio server lists its tools under the
/// sanitized `mcp__<plugin>__<server>__<tool>` names, runs in the plugin's
/// folder, has its data folder before it spawns, shows the plugin as its
/// source, and is never trusted to say a tool is read-only.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_bundled_server_lists_its_tools_under_the_plugins_name() {
    let fixture = Fx::new();
    let dir = fixture.plugin(false, "notes", &good());
    let _bundle = fixture.build(&config());
    fixture.settled();

    assert_eq!(
        fixture.tool_names(),
        [
            "mcp__notes__local__getenv",
            "mcp__notes__local__lookup",
            "mcp__notes__local__search_fixture",
            "mcp__notes__local__where"
        ]
    );
    let statuses = fixture.mcp.server_statuses();
    assert_eq!(statuses.len(), 1, "{statuses:?}");
    assert_eq!(statuses[0].id, "notes/local");
    assert_eq!(statuses[0].source.as_deref(), Some("notes"));
    assert_eq!(statuses[0].status, "ok", "{statuses:?}");
    assert!(!statuses[0].trusted);

    // The server says `lookup` is read-only; a plugin's server is not
    // believed, so the call still goes through the permission gate.
    let lookup = fixture
        .mcp
        .tools()
        .into_iter()
        .find(|tool| tool.def.name == "mcp__notes__local__lookup")
        .unwrap();
    assert!(!lookup.read_only);

    // It started in the plugin's folder, with its data folder made.
    let said = fixture.call("mcp__notes__local__where", json!({})).await;
    let root = dunce::canonicalize(&dir).unwrap();
    // The answer is JSON, where a Windows `\` is escaped.
    let root = json!(root.display().to_string()).to_string();
    assert!(said.contains(root.trim_matches('"')), "{said}");
    // Its environment is lulu's safe few plus the plugin's folders: none of
    // the rest of lulu's (where the provider keys are). Cargo sets
    // `CARGO_MANIFEST_DIR` for this test process, so it stands for the rest.
    assert!(std::env::var_os("CARGO_MANIFEST_DIR").is_some());
    assert!(said.contains("env=["), "{said}");
    assert!(said.contains("[PLUGIN_ROOT]"), "{said}");
    assert!(said.contains("[PLUGIN_DATA]"), "{said}");
    assert!(!said.contains("[CARGO_MANIFEST_DIR]"), "{said}");
    let data = fixture.data_dir("notes");
    assert!(data.is_dir());
    assert!(pid_in(&data) > 0, "the server wrote into its data folder");

    // `${PLUGIN_DATA}` in `args` is that existing, writable folder.
    let servers = capabilities_core::PluginMcpServers::mcp_servers(&*fixture.plugins, &config());
    let capabilities_core::PluginMcpTransport::Stdio { args, .. } = &servers[0].transport else {
        panic!("stdio");
    };
    assert_eq!(Path::new(&args[1]), data);
    std::fs::write(Path::new(&args[1]).join("probe"), "x").unwrap();

    // `/status` and the `mcp_list_servers` tool name the plugin.
    let rows = fixture.mcp.status_rows(&CapabilityContext::detached());
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].field, "mcp notes/local");
    assert_eq!(rows[0].value, "plugin notes · stdio · ok");
    let listed = fixture.call("mcp_list_servers", json!({})).await;
    let listed: Value = serde_json::from_str(&listed).unwrap();
    assert_eq!(listed["data"]["servers"][0]["source"], "notes", "{listed}");

    fixture
        .mcp
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
}

/// A server named like its plugin is the plugin's main one: its tools carry no
/// middle part, and the model passes its name or its id, and is answered with
/// the name. A second server keeps `<plugin>/<server>`, both in its tools'
/// names and in what the model reads.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_main_server_goes_by_its_plugins_name_and_a_second_by_both() {
    let fixture = Fx::new();
    let server =
        json!({"type": "stdio", "command": "./bin/server", "args": ["serve", "${PLUGIN_DATA}"]});
    fixture.plugin(
        false,
        "notes",
        &json!({"notes": server.clone(), "local": server}),
    );
    let _bundle = fixture.build(&config());
    fixture.settled();

    every_tool_goes_by_both_names(&fixture);
    the_servers_listing_shows_both_names(&fixture).await;
    statuses_and_rows_show_both_names(&fixture);
    the_name_and_the_id_reach_the_main_server(&fixture).await;
    a_wrong_server_is_told_the_name(&fixture).await;
    resources_and_prompts_answer_by_name(&fixture).await;
    labels_show_the_server_name(&fixture);

    fixture
        .mcp
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
}

/// Each server's tools are named for it: the main one's with no middle part.
fn every_tool_goes_by_both_names(fixture: &Fx) {
    let names = fixture.tool_names();
    for tool in ["getenv", "lookup", "search_fixture", "where"] {
        assert!(names.contains(&format!("mcp__notes__{tool}")), "{names:?}");
        assert!(
            names.contains(&format!("mcp__notes__local__{tool}")),
            "{names:?}"
        );
    }
}

/// `mcp_list_servers` shows the main server by its plugin's name.
async fn the_servers_listing_shows_both_names(fixture: &Fx) {
    let listed: Value =
        serde_json::from_str(&fixture.call("mcp_list_servers", json!({})).await).unwrap();
    let mut shown: Vec<&str> = listed["data"]["servers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["name"].as_str().unwrap())
        .collect();
    shown.sort_unstable();
    assert_eq!(shown, ["notes", "notes/local"], "{listed}");
}

/// What a person reads names the servers as the model does.
fn statuses_and_rows_show_both_names(fixture: &Fx) {
    // A person reads the same names: the statuses carry the name beside the
    // id they are keyed by, and `/status` rows say the name.
    let statuses: Vec<(String, String)> = fixture
        .mcp
        .server_statuses()
        .into_iter()
        .map(|status| (status.id, status.name))
        .collect();
    assert_eq!(
        statuses,
        [
            ("notes/local".to_owned(), "notes/local".to_owned()),
            ("notes/notes".to_owned(), "notes".to_owned()),
        ]
    );
    let rows: Vec<String> = fixture
        .mcp
        .status_rows(&CapabilityContext::detached())
        .into_iter()
        .map(|row| row.field)
        .collect();
    assert_eq!(rows, ["mcp notes/local", "mcp notes"]);
}

/// The main server answers to its name and to its id.
async fn the_name_and_the_id_reach_the_main_server(fixture: &Fx) {
    // The short name and the full id reach the same server, and the answer
    // says the name.
    for given in ["notes", "notes/notes"] {
        let tools: Value = serde_json::from_str(
            &fixture
                .call("mcp_list_tools", json!({"server": given}))
                .await,
        )
        .unwrap();
        let listing = tools["data"]["servers"].as_object().unwrap();
        assert_eq!(
            listing.keys().collect::<Vec<_>>(),
            ["notes"],
            "{given}: {tools}"
        );
        assert!(
            listing["notes"]["tools"]
                .as_str()
                .unwrap()
                .starts_with("mcp__notes__"),
            "{tools}"
        );
        let called: Value = serde_json::from_str(
            &fixture
                .call(
                    "mcp_call_tool",
                    json!({"server": given, "tool": "where", "arguments": {}}),
                )
                .await,
        )
        .unwrap();
        assert_eq!(called["data"]["server"], "notes", "{given}: {called}");
    }
    let second: Value = serde_json::from_str(
        &fixture
            .call("mcp_list_tools", json!({"server": "notes/local"}))
            .await,
    )
    .unwrap();
    assert!(
        second["data"]["servers"].get("notes/local").is_some(),
        "{second}"
    );
}

/// A server named wrong is told the name to pass.
async fn a_wrong_server_is_told_the_name(fixture: &Fx) {
    // A wrong guess is told the name to pass.
    let error = fixture
        .try_call("mcp_call_tool", json!({"server": "local", "tool": "where"}))
        .await
        .unwrap_err();
    assert_eq!(
        error,
        "No MCP server \"local\". Pass server \"notes/local\"."
    );

    // A pasted tool name points at the server it belongs to.
    let error = fixture
        .try_call(
            "mcp_call_tool",
            json!({"server": "mcp__notes__local__where", "tool": "where"}),
        )
        .await
        .unwrap_err();
    assert_eq!(
        error,
        "No MCP server \"mcp__notes__local__where\". Pass server \"notes/local\"."
    );
}

/// Resources and prompts are answered under the server's name.
async fn resources_and_prompts_answer_by_name(fixture: &Fx) {
    // Resources and prompts answer under the name too, whichever is given.
    for given in ["notes", "notes/notes"] {
        for tool in ["mcp_list_resources", "mcp_list_prompts"] {
            let listed: Value =
                serde_json::from_str(&fixture.call(tool, json!({"server": given})).await).unwrap();
            let keys: Vec<&String> = listed["data"]["servers"]
                .as_object()
                .unwrap()
                .keys()
                .collect();
            assert_eq!(keys, ["notes"], "{tool} {given}: {listed}");
        }
        let read: Value = serde_json::from_str(
            &fixture
                .call(
                    "mcp_read_resource",
                    json!({"server": given, "uri": "note://one"}),
                )
                .await,
        )
        .unwrap();
        assert_eq!(read["data"]["server"], "notes", "{given}: {read}");
        let prompt: Value = serde_json::from_str(
            &fixture
                .call(
                    "mcp_get_prompt",
                    json!({"server": given, "prompt": "greet"}),
                )
                .await,
        )
        .unwrap();
        assert_eq!(prompt["data"]["server"], "notes", "{given}: {prompt}");
    }
    let second: Value = serde_json::from_str(
        &fixture
            .call("mcp_list_prompts", json!({"server": "notes/local"}))
            .await,
    )
    .unwrap();
    assert!(
        second["data"]["servers"].get("notes/local").is_some(),
        "{second}"
    );
}

/// A tool's label names its server.
fn labels_show_the_server_name(fixture: &Fx) {
    // A person reads a tool on its server by name; the key never shows.
    let label = |tool: &str| {
        let tool = fixture
            .mcp
            .tools()
            .into_iter()
            .find(|candidate| candidate.def.name == tool)
            .unwrap_or_else(|| panic!("no tool {tool}"));
        tool.def.label(&json!({})).text()
    };
    assert!(
        label("mcp__notes__lookup").ends_with(" notes"),
        "{}",
        label("mcp__notes__lookup")
    );
    assert!(
        label("mcp__notes__local__lookup").ends_with(" notes/local"),
        "{}",
        label("mcp__notes__local__lookup")
    );
}
