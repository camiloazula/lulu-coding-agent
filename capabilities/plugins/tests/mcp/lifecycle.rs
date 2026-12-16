//! When a plugin's server spawns and closes: switches, trust, pins and rescans.

use super::*;

/// Turning the plugin off closes its server inside the two-second close
/// timeout; turning it on starts it again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn turning_the_plugin_off_closes_its_server_within_two_seconds() {
    let fixture = Fx::new();
    let dir = fixture.plugin(false, "notes", &good());
    let mut cfg = config();
    let _bundle = fixture.build(&cfg);
    fixture.settled();
    let pid = pid_in(&fixture.data_dir("notes"));
    assert!(alive(pid));
    assert_eq!(fixture.tool_names().len(), 4);

    cfg.set_plugin_on(&dir.display().to_string(), false);
    let _bundle = fixture.build(&cfg);
    let started = Instant::now();
    assert!(
        fixture.tool_names().is_empty(),
        "the tools go in the same rebuild"
    );
    fixture.settled();
    while alive(pid) && started.elapsed() < Duration::from_secs(2) {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(!alive(pid), "the server outlived its close timeout");
    assert!(fixture.mcp.server_statuses().is_empty());

    std::fs::remove_file(fixture.data_dir("notes").join("pid")).unwrap();
    cfg.set_plugin_on(&dir.display().to_string(), true);
    let _bundle = fixture.build(&cfg);
    fixture.settled();
    assert_eq!(fixture.tool_names().len(), 4);
    assert!(alive(pid_in(&fixture.data_dir("notes"))));
    fixture
        .mcp
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
}

/// A project plugin's server does not spawn until the plugin is trusted, and
/// stops when a change to the plugin drops the pin.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_project_plugins_server_does_not_spawn_until_it_is_trusted() {
    let fixture = Fx::new();
    let dir = fixture.plugin(true, "proj", &good());
    let mut cfg = config();
    let _bundle = fixture.build(&cfg);
    fixture.settled();
    assert!(fixture.mcp.server_statuses().is_empty());
    assert!(fixture.tool_names().is_empty());
    assert!(
        !fixture.data_dir("proj").join("pid").exists(),
        "nothing of an untrusted plugin ran"
    );

    cfg.set_plugin_trust_pin(
        format!("{}:proj", fixture.workspace.path().display()),
        content_hash(&dir).unwrap(),
    );
    let _bundle = fixture.build(&cfg);
    fixture.settled();
    assert_eq!(fixture.tool_names().len(), 4);
    let pid = pid_in(&fixture.data_dir("proj"));

    std::fs::write(dir.join("changed.txt"), "x").unwrap();
    let _bundle = fixture.build(&cfg);
    fixture.settled();
    assert!(fixture.tool_names().is_empty());
    let started = Instant::now();
    while alive(pid) && started.elapsed() < Duration::from_secs(2) {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(!alive(pid));
}

/// An `mcp.json` naming one `sse`, one `stdio` with a `../` command, one
/// `stdio` that exits at once and one good `stdio` loads exactly the good one
/// and reports the three: the first two on the plugin's row when it loads, the
/// third on the server's status row (it is found out when the server starts).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_the_good_server_loads_and_the_three_others_are_reported() {
    let fixture = Fx::new();
    fixture.plugin(
        false,
        "mixed",
        &json!({
            "events": {"type": "sse", "url": "https://legacy.example.com/sse"},
            "outside": {"type": "stdio", "command": "./../server"},
            "quits": {"type": "stdio", "command": "./bin/server", "args": ["exit"]},
            "fine": {"type": "stdio", "command": "./bin/server", "args": ["serve"]}
        }),
    );
    let _bundle = fixture.build(&config());
    fixture.settled();

    let names = fixture.tool_names();
    assert_eq!(
        names,
        [
            "mcp__mixed__fine__getenv",
            "mcp__mixed__fine__lookup",
            "mcp__mixed__fine__search_fixture",
            "mcp__mixed__fine__where"
        ],
        "only the good server's tools"
    );

    // On the plugin's row: the sse entry and the `../` command.
    let found = fixture.plugins.found();
    let plugin = found[0].plugin().unwrap();
    let skipped: Vec<&str> = plugin
        .findings_on(Rung::Skipped)
        .filter(|finding| finding.component == Component::Mcp)
        .map(|finding| finding.message.as_str())
        .collect();
    assert_eq!(skipped.len(), 2, "{skipped:?}");
    assert!(skipped
        .iter()
        .any(|message| message.contains("events") && message.contains("sse")));
    assert!(skipped
        .iter()
        .any(|message| message.contains("outside") && message.contains("outside the plugin")));

    // On the server's own row, with the plugin as source: the one that quit.
    let statuses = fixture.mcp.server_statuses();
    let by_id = |id: &str| statuses.iter().find(|server| server.id == id).unwrap();
    assert_eq!(statuses.len(), 2, "{statuses:?}");
    assert_eq!(by_id("mixed/fine").status, "ok");
    assert!(
        by_id("mixed/quits").status.starts_with("error:"),
        "{statuses:?}"
    );
    assert!(!by_id("mixed/quits").connected);
    assert_eq!(by_id("mixed/quits").source.as_deref(), Some("mixed"));
    let rows = fixture.mcp.status_rows(&CapabilityContext::detached());
    assert!(
        rows.iter()
            .any(|row| row.field == "mcp mixed/quits" && row.value.contains("error:")),
        "{rows:?}"
    );
    fixture
        .mcp
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
}

/// A trusted project plugin's server asks, each time it is about to spawn,
/// whether the plugin is still what its pin says: a file changed after the
/// scan (a checkout, an edit) stops the spawn with the words the server's
/// status shows. A global plugin's server asks nothing.
#[test]
fn a_changed_project_plugin_does_not_spawn_its_server() {
    let fixture = Fx::new();
    let project = fixture.plugin(true, "proj", &good());
    fixture.plugin(false, "notes", &good());
    let mut cfg = config();
    cfg.set_plugin_trust_pin(
        format!("{}:proj", fixture.workspace.path().display()),
        content_hash(&project).unwrap(),
    );
    fixture.plugins.bind_resources(
        &capabilities_core::CapabilityResources::new(None)
            .with_workspace_dirs(vec![fixture.workspace.path().to_path_buf()]),
    );
    let servers = capabilities_core::PluginMcpServers::mcp_servers(&*fixture.plugins, &cfg);
    let guard_of = |plugin: &str| {
        let server = servers
            .iter()
            .find(|server| server.plugin == plugin)
            .unwrap();
        let capabilities_core::PluginMcpTransport::Stdio { guard, .. } = &server.transport else {
            panic!("stdio");
        };
        guard.clone()
    };

    assert!(guard_of("notes").is_none(), "a global plugin is not pinned");
    let guard = guard_of("proj").expect("a pinned plugin's server is guarded");
    assert_eq!(guard.check(), Ok(()));
    // A touch is not a change.
    let manifest = project.join("plugin.json");
    std::fs::write(&manifest, std::fs::read(&manifest).unwrap()).unwrap();
    assert_eq!(guard.check(), Ok(()));

    std::fs::write(project.join("bin/extra"), "changed after the scan").unwrap();
    let refused = guard.check().unwrap_err();
    assert!(
        refused.contains("proj plugin changed since it was trusted")
            && refused.contains("/plugins trust proj"),
        "{refused}"
    );
    assert!(
        guard.check().is_err(),
        "each spawn looks again, and is refused while the folder differs"
    );
}

/// A rescan with the same pin hands the MCP capability servers equal to the
/// ones it runs (their guards compare by the pin), so it restarts nothing; a
/// plugin trusted to new content has a new pin, and its server is restarted
/// with the new guard.
#[test]
fn a_rescan_keeps_a_guarded_server_and_a_new_pin_replaces_it() {
    let fixture = Fx::new();
    let project = fixture.plugin(true, "proj", &good());
    let key = format!("{}:proj", fixture.workspace.path().display());
    let mut cfg = config();
    cfg.set_plugin_trust_pin(key.clone(), content_hash(&project).unwrap());
    fixture.plugins.bind_resources(
        &capabilities_core::CapabilityResources::new(None)
            .with_workspace_dirs(vec![fixture.workspace.path().to_path_buf()]),
    );
    let servers =
        |cfg: &Config| capabilities_core::PluginMcpServers::mcp_servers(&*fixture.plugins, cfg);
    let first = servers(&cfg);
    assert_eq!(first.len(), 1);
    assert_eq!(first, servers(&cfg), "the same pin: the same server");

    std::fs::write(project.join("bin/extra"), "new content").unwrap();
    cfg.set_plugin_trust_pin(key, content_hash(&project).unwrap());
    let retrusted = servers(&cfg);
    assert_eq!(retrusted.len(), 1);
    assert_ne!(first, retrusted, "a new pin: a new server");
    let capabilities_core::PluginMcpTransport::Stdio {
        guard: Some(guard), ..
    } = &retrusted[0].transport
    else {
        panic!("a guarded stdio server");
    };
    assert_eq!(guard.check(), Ok(()), "the new guard holds the new pin");
}
