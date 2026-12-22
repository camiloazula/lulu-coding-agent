//! A plugin's servers: withheld tools, names beside the user's, folders and guard.

use super::*;

/// A withheld tool is refused under every spelling a server that normalises
/// names could read as it: padded, with an invisible character, in another
/// case, with an inner space. Only an empty or all-symbol name matches nothing.
#[test]
fn a_withheld_tool_is_refused_under_every_spelling_of_its_name() {
    let mut server = plugin_http("acme", "search");
    server.withheld_tools = ["Search_Fixture", "a-b.c/d", "lookup"]
        .map(withheld)
        .to_vec();
    let cfg = ServerConfig::from_plugin(server);
    for spelling in [
        "Search_Fixture",
        "search_fixture",
        "SEARCH_FIXTURE",
        " search_fixture",
        "search_fixture \n",
        "\u{feff}search_fixture",
        "search_fixture\u{feff}",
        "\u{200b}search_fixture",
        "search_fixture\u{200b}",
        "look up",
        "look\u{200b}up",
        "search\u{200b}_fixture",
        "search_\tfixture",
        "A-B.C/D",
    ] {
        assert!(cfg.withheld(spelling).is_some(), "{spelling:?} is withheld");
    }
    for other in [
        "search_fixtures",
        "search-fixture",
        "search fixture",
        "lookups",
        "a-b.c",
        "séarch_fixture",
    ] {
        assert!(cfg.withheld(other).is_none(), "{other:?} is another tool");
    }
    // An empty key matches nothing, whatever the withheld names are.
    for empty in ["", "  ", "\u{200b}", "$%*", "\u{feff}\n"] {
        assert!(cfg.withheld(empty).is_none(), "{empty:?} names nothing");
    }
    let mut blank = plugin_http("acme", "search");
    blank.withheld_tools = ["", "\u{200b}"].map(withheld).to_vec();
    assert!(ServerConfig::from_plugin(blank).withheld("").is_none());
}

/// A plugin's servers join the user's under `<plugin>/<server>`, are never
/// trusted, and never replace a server the user configured: one named like the
/// plugin keeps the short name, and the plugin's main server runs beside it
/// under the long one.
#[test]
fn a_plugins_server_joins_the_configured_ones_and_never_shadows_one() {
    let manager = McpServers::new();
    manager.set_plugin_servers(Some(Arc::new(StubPlugins(vec![
        plugin_http("acme", "acme"),
        plugin_http("acme", "other"),
    ]))));
    let cfg: config::Config = serde_yaml::from_str(
        r"
capabilities:
  mcp:
    configurations:
      servers:
        acme:
          transport: http
          url: https://user.example.test/mcp
          trusted: true
        mine:
          transport: stdio
          command: mine
",
    )
    .unwrap();
    let servers = manager.server_configs(&cfg, &cfg);
    assert_eq!(
        servers.keys().map(String::as_str).collect::<Vec<_>>(),
        ["acme", "acme/acme", "acme/other", "mine"]
    );
    let ServerConfig::Http { url, .. } = &servers["acme"] else {
        panic!("http");
    };
    assert_eq!(url, "https://user.example.test/mcp", "the user's runs");
    assert_eq!(servers["acme"].plugin(), None);
    assert!(servers["acme"].trusted());
    assert_eq!(servers["acme/acme"].plugin(), Some("acme"));
    assert!(
        !servers["acme/acme"].trusted(),
        "a plugin's server is never trusted"
    );
    assert_eq!(servers["acme/other"].plugin(), Some("acme"));
    assert_eq!(servers["mine"].plugin(), None);

    // With MCP switched off there are no servers at all, a plugin's included.
    let mut off = cfg;
    off.capabilities.get_mut("mcp").unwrap().enabled = false;
    assert!(manager.server_configs(&off, &off).is_empty());
}

/// What a person reads for a server, in its status and its `/status` row, is
/// the name the model is shown: a plugin's main server goes by the plugin's
/// name, another by its id, and a user's server of the plugin's name keeps it
/// while the plugin's main server reads as `plugin/plugin`. The id is the
/// key all the same.
#[test]
fn a_servers_status_and_row_say_the_name_the_model_is_shown() {
    let read = |user: &str| {
        let capability = McpCapability::default();
        capability
            .manager
            .set_plugin_servers(Some(Arc::new(StubPlugins(vec![
                plugin_http("acme", "acme"),
                plugin_http("acme", "other"),
            ]))));
        let cfg: config::Config = serde_yaml::from_str(user).unwrap();
        capability
            .published
            .state
            .write()
            .recover_poisoned()
            .servers = capability.manager.server_configs(&cfg, &cfg);
        let pairs: Vec<(String, String)> = capability
            .server_statuses()
            .into_iter()
            .map(|status| (status.id, status.name))
            .collect();
        let rows: Vec<String> = capability
            .status_rows(&CapabilityContext::detached())
            .into_iter()
            .map(|row| row.field)
            .collect();
        (pairs, rows)
    };
    let pair = |id: &str, name: &str| (id.to_owned(), name.to_owned());

    let (statuses, rows) = read("{}");
    assert_eq!(
        statuses,
        [pair("acme/acme", "acme"), pair("acme/other", "acme/other")]
    );
    assert_eq!(rows, ["mcp acme", "mcp acme/other"]);

    let (statuses, rows) = read(
        r"
capabilities:
  mcp:
    configurations:
      servers:
        acme:
          transport: stdio
          command: mine
",
    );
    assert_eq!(
        statuses,
        [
            pair("acme", "acme"),
            pair("acme/acme", "acme/acme"),
            pair("acme/other", "acme/other")
        ]
    );
    assert_eq!(rows, ["mcp acme/acme", "mcp acme/other"]);
}

/// The discovery of the tools: a user's server gets a contested name before a
/// plugin's does, whichever finishes first. Names only meet through the
/// 64-byte clamp or the tool's own sanitizing now.
#[test]
fn a_plugin_server_cannot_take_a_tool_name_a_user_server_has() {
    let tool = |server: &str, name: &str| DiscoveredTool {
        server: server.to_owned(),
        server_name: server.to_owned(),
        original_name: name.to_owned(),
        exposed_name: "mcp__a__x".to_owned(),
        clamped: false,
        home_name: None,
        home_clamped: false,
        description: String::new(),
        parameters: json!({}),
        read_only: false,
    };
    let mut tools = vec![tool("a/b", "x"), tool("a", "x")];
    let plugin_ids: HashSet<String> = HashSet::from(["a/b".to_owned()]);
    crate::transport::order_for_dedupe(&mut tools, &plugin_ids);
    let tools = dedupe_exposed_tool_names(tools);
    assert_eq!(tools[0].server, "a");
    assert_eq!(tools[0].exposed_name, "mcp__a__x");
    assert_eq!(tools[1].exposed_name, "mcp__a__x_2");
}

/// A stdio server's own `cwd` is the folder it starts in, ahead of the
/// workspace's; one that is gone fails the start and says so.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stdio_server_starts_in_its_own_cwd_when_it_names_one() {
    let workspace = scratch_folder("cwd-workspace");
    let own = scratch_folder("cwd-own");
    let mut cfg = serde_json::to_value(fixture_config()).unwrap();
    cfg["capabilities"]["mcp"]["configurations"]["servers"]["fixture"]["cwd"] = json!(own);
    let cfg: config::Config = serde_json::from_value(cfg).unwrap();

    let capability = McpCapability::default();
    capability
        .manager
        .set_workspace_dirs(Arc::from([workspace.clone()]));
    configure_mcp_state(
        &cfg,
        capability.manager.clone(),
        capability.published.state.clone(),
        false,
    );
    wait_for_refresh(&capability.published.state).await;
    assert_eq!(capability.server_statuses()[0].status, "ok");
    let tools = capability.tools();
    let call_tool = tools
        .iter()
        .find(|tool| tool.def.name == "mcp_call_tool")
        .unwrap();
    let called = (call_tool.handler)(
        CapabilityContext::detached(),
        json!({"server": "fixture", "tool": FIXTURE_TOOL, "arguments": {"message": "cwd"}}),
    )
    .await
    .unwrap();
    assert_eq!(said(&called), format!("cwd={}", own.display()), "{called}");
    capability
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;

    // Gone: the start fails, saying the server's folder is gone.
    std::fs::remove_dir_all(&own).unwrap();
    let capability = McpCapability::default();
    configure_mcp_state(
        &cfg,
        capability.manager.clone(),
        capability.published.state.clone(),
        false,
    );
    wait_for_refresh(&capability.published.state).await;
    let status = &capability.server_statuses()[0].status;
    assert!(
        status.starts_with("error: the working folder of MCP stdio server"),
        "{status}"
    );
}

/// A plugin's stdio server is checked as it spawns, links resolved: its
/// program stays in the plugin's folder, its working folder there or in the
/// data folder, and the data folder exists. The loader refused the links it
/// saw; these are made after it looked.
#[tokio::test]
async fn a_plugin_server_is_kept_in_its_folders_each_time_it_spawns() {
    use crate::server_config::PluginFolders;

    let base = scratch_folder("confine");
    let (root, data, outside) = (base.join("root"), base.join("data"), base.join("outside"));
    for folder in [&root, &data, &outside, &data.join("work")] {
        std::fs::create_dir_all(folder).unwrap();
    }
    std::fs::write(root.join("server"), "x").unwrap();
    std::fs::write(outside.join("server"), "x").unwrap();
    // Windows gives a file link only to the privileged.
    #[cfg(unix)]
    std::os::unix::fs::symlink(outside.join("server"), root.join("linked")).unwrap();
    link_folder(&outside, &root.join("away"));
    let folders = PluginFolders::new(root.clone(), data.clone(), None);
    let program = |name: &str| root.join(name).display().to_string();

    assert_eq!(
        folders
            .check(&program("server"), Some(&root))
            .await
            .map_err(|error| error.to_string()),
        Ok(())
    );
    assert_eq!(
        folders
            .check("node", Some(&data.join("work")))
            .await
            .map_err(|error| error.to_string()),
        Ok(())
    );
    let through = root.join("away").join("server").display().to_string();
    let linked = if cfg!(unix) {
        vec![program("linked"), through]
    } else {
        vec![through]
    };
    for linked in linked {
        let escaped = folders
            .check(&linked, Some(&root))
            .await
            .map_err(|error| error.to_string());
        assert!(
            escaped
                .as_ref()
                .is_err_and(|error| error.contains("resolves outside its plugin")),
            "{escaped:?}"
        );
    }
    let escaped = folders
        .check("node", Some(&root.join("away")))
        .await
        .map_err(|error| error.to_string());
    assert!(
        escaped
            .as_ref()
            .is_err_and(|error| error.contains("working folder")
                && error.contains("resolves outside its plugin")),
        "{escaped:?}"
    );

    // The start refuses it before anything spawns: here the data folder is
    // gone, and the program is the fixture server, which would answer.
    std::fs::remove_dir_all(&data).unwrap();
    let missing = folders
        .check(&program("server"), Some(&root))
        .await
        .map_err(|error| error.to_string());
    assert!(
        missing
            .as_ref()
            .is_err_and(|error| error.contains("data folder")),
        "{missing:?}"
    );
    let fixture = parse_server_configs(&fixture_config())
        .remove("fixture")
        .unwrap();
    let ServerConfig::Stdio {
        command, args, env, ..
    } = fixture
    else {
        panic!("the fixture is stdio");
    };
    let server = ServerConfig::Stdio {
        command,
        args,
        env,
        env_from: BTreeMap::new(),
        secrets: Vec::new(),
        secret_env: capabilities_core::ServerEnv::unmapped("p/s"),
        cwd: Some(root.clone()),
        trusted: false,
        startup_timeout_secs: 5,
        tool_timeout_secs: 5,
        plugin: Some("p".to_owned()),
        confine: Some(folders),
        egress: None,
        aliases: Vec::new(),
        withheld_tools: Vec::new(),
        sandbox: None,
    };
    let started = crate::transport::connect_client(
        "p/s",
        &server,
        McpServers::new().client_handler(),
        &crate::secrets::ServerKeys::default(),
        false,
    )
    .await;
    let error = started.err().expect("the start is refused").to_string();
    assert!(error.contains("data folder"), "{error}");
    std::fs::remove_dir_all(&base).unwrap();
}

/// A link to the folder `target` at `link`: a symlink on Unix, a junction on
/// Windows, which needs no privilege there.
fn link_folder(target: &Path, link: &Path) {
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, link).unwrap();
    #[cfg(windows)]
    {
        // `mklink` reads a `/` as the start of a switch.
        let spelled = |path: &Path| path.components().collect::<std::path::PathBuf>();
        let made = std::process::Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .args([spelled(link), spelled(target)])
            .output()
            .unwrap();
        assert!(made.status.success(), "{made:?}");
    }
}

/// A plugin folder swapped for a link after the server was configured
/// resolves elsewhere: the check refuses it instead of taking the link's
/// target as the new boundary, though the program is "inside" that target.
#[tokio::test]
async fn a_plugin_folder_swapped_for_a_link_is_not_the_boundary() {
    use crate::server_config::PluginFolders;

    let base = scratch_folder("swapped");
    let (root, data, elsewhere) = (base.join("root"), base.join("data"), base.join("elsewhere"));
    for folder in [&root, &data, &elsewhere] {
        std::fs::create_dir_all(folder).unwrap();
    }
    std::fs::write(root.join("server"), "x").unwrap();
    std::fs::write(elsewhere.join("server"), "x").unwrap();
    let folders = PluginFolders::new(root.clone(), data.clone(), None);
    let program = root.join("server").display().to_string();
    assert_eq!(
        folders
            .check(&program, Some(&root))
            .await
            .map_err(|error| error.to_string()),
        Ok(())
    );

    std::fs::rename(&root, base.join("loaded")).unwrap();
    link_folder(&elsewhere, &root);
    let swapped = folders
        .check(&program, Some(&root))
        .await
        .map_err(|error| error.to_string());
    assert!(
        swapped
            .as_ref()
            .is_err_and(|error| error.contains("no longer the folder that was loaded")),
        "{swapped:?}"
    );
    std::fs::remove_dir_all(&base).unwrap();
}

/// A plugin's guard is asked each time its server is about to spawn, and a
/// refusal is the server's status: the plugin changed since it was trusted.
#[tokio::test]
async fn a_plugin_servers_guard_is_asked_before_each_spawn() {
    use crate::server_config::PluginFolders;
    use capabilities_core::SpawnGuard;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    let base = scratch_folder("guard");
    let (root, data) = (base.join("root"), base.join("data"));
    for folder in [&root, &data] {
        std::fs::create_dir_all(folder).unwrap();
    }
    let changed = Arc::new(AtomicBool::new(false));
    let seen = Arc::clone(&changed);
    let folders = PluginFolders::new(
        root.clone(),
        data,
        Some(SpawnGuard::new("pin", move || {
            if seen.load(Ordering::SeqCst) {
                Err(capabilities_core::SpawnError::new(
                    "the p plugin changed since it was trusted",
                ))
            } else {
                Ok(())
            }
        })),
    );
    assert_eq!(
        folders
            .check("node", Some(&root))
            .await
            .map_err(|error| error.to_string()),
        Ok(())
    );
    changed.store(true, Ordering::SeqCst);
    let refused = folders
        .check("node", Some(&root))
        .await
        .map_err(|error| error.to_string());
    assert_eq!(
        refused,
        Err("the p plugin changed since it was trusted".to_owned())
    );
    std::fs::remove_dir_all(&base).unwrap();
}
