//! The capability: `PLUGIN_DATA` and reload, configure, and gates that fail closed.

use super::*;

// ---------------------------------------------------------------------------
// PLUGIN_DATA and reload
// ---------------------------------------------------------------------------

#[test]
fn a_reload_with_a_changed_manifest_leaves_plugin_data_untouched() {
    let fixture = Fx::new();
    let dir = fixture.plugin(Scope::Global, "keeper");
    let capability = fixture.capability();
    let cfg = config::Config::default();
    capability.configure(&cfg);
    let data = fixture.dirs().plugins_data_dir("keeper");
    assert!(data.is_dir(), "PLUGIN_DATA exists once the plugin is on");
    write(&data, "state/notes.txt", "kept");

    replace_manifest(
        &dir,
        &json!({"$schema": SCHEMA_ID, "name": "keeper", "version": "2.0.0"}),
    );
    capability.configure(&cfg);
    let found = capability.found();
    assert_eq!(
        loaded(&found, Scope::Global, "keeper")
            .manifest
            .version
            .as_deref(),
        Some("2.0.0")
    );
    assert_eq!(
        std::fs::read_to_string(data.join("state/notes.txt")).unwrap(),
        "kept"
    );

    // Turning it off, and a manifest that now rejects it, empty nothing either.
    let mut off = config::Config::default();
    off.set_plugin_on(&crate::trust::switch_key(&dir), false);
    capability.configure(&off);
    write(&dir, "plugin.json", "{");
    capability.configure(&off);
    assert!(matches!(
        get(&capability.found(), Scope::Global, "keeper").discovered,
        Discovered::Rejected(_)
    ));
    assert_eq!(
        std::fs::read_to_string(data.join("state/notes.txt")).unwrap(),
        "kept"
    );
}

#[test]
fn plugin_data_is_made_for_a_plugin_that_runs_and_for_no_other() {
    let fixture = Fx::new();
    fixture.plugin(Scope::Global, "runs");
    fixture.plugin(Scope::Global, "off");
    fixture.plugin(Scope::Project, "untrusted");
    write(&fixture.dir(Scope::Global, "bad"), "plugin.json", "{");
    let capability = fixture.capability();
    let mut cfg = config::Config::default();
    cfg.set_plugin_on(
        &crate::trust::switch_key(&fixture.dir(Scope::Global, "off")),
        false,
    );
    capability.configure(&cfg);
    let data = fixture.home.path().join("plugins/data");
    let made: BTreeSet<String> = std::fs::read_dir(&data)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    assert_eq!(made, BTreeSet::from(["runs".to_owned()]));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = std::fs::metadata(data.join("runs"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o700, "the data folder is the user's alone");
    }
}

#[test]
fn configure_only_reads_the_file_system() {
    // A hook command that does not exist, an mcp.json naming a server that
    // cannot start and a foreign program: configure still returns, because it
    // starts nothing. (A process spawn or a connection would fail or hang
    // here.)
    let fixture = Fx::new();
    let dir = fixture.full_plugin(Scope::Global, "inert");
    write(
        &dir,
        "mcp.json",
        &json!({"$schema": MCP_SCHEMA_ID, "mcpServers": {"s": {"type": "stdio", "command": "definitely-not-a-program"}}})
            .to_string(),
    );
    let capability = fixture.capability();
    capability.configure(&config::Config::default());
    let found = capability.found();
    assert!(loaded(&found, Scope::Global, "inert").mcp_file.is_some());
    assert_eq!(
        status_rows(&found, &HashSet::new(), &HashMap::new(), &BTreeSet::new()).len(),
        1
    );
}

#[test]
fn the_capability_registers_under_its_name_and_is_open() {
    let capability = crate::register();
    assert_eq!(capability.name(), "plugins");
    assert!(matches!(
        capability.kind(),
        capabilities_core::CapabilityKind::Open
    ));
    assert!(capability.tools().is_empty());
    assert!(capability.default_config().is_empty());
}

#[test]
fn an_unconfigured_capability_has_no_rows() {
    let capability = PluginsCapability::default();
    assert!(capability.found().is_empty());
    assert!(capability
        .status_rows(&CapabilityContext::detached())
        .is_empty());
}

#[tokio::test]
async fn shutdown_without_hooks_changes_nothing() {
    let fixture = Fx::new();
    fixture.plugin(Scope::Global, "p");
    let capability = fixture.capability();
    capability.configure(&config::Config::default());
    capability
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
    assert_eq!(capability.found().len(), 1);
}

// ---------------------------------------------------------------------------
// Every way a gate could go quiet fails closed.
// ---------------------------------------------------------------------------

#[test]
fn a_gate_in_mode_server_denies_its_phase_and_its_row_says_so() {
    let fixture = Fx::new();
    let dir = fixture.full_plugin(Scope::Global, "subject");
    write_hooks(
        &dir,
        r#"{"command":["./dev.lulu/gate"],"mode":"server"}"#,
        LOG,
    );
    let capability = fixture.capability();
    capability.configure(&config::Config::default());
    let found = capability.found();
    let plugin = loaded(&found, Scope::Global, "subject");
    let reason = plugin
        .gate_refusal(HookPoint::BeforeTool)
        .expect("a gate that does not run denies");
    assert!(
        reason.contains("subject") && reason.contains("mode server"),
        "{reason}"
    );
    assert_eq!(plugin.gate_refusal(HookPoint::BeforeToolEgress), None);
    assert!(!plugin.hooks.entries[&HookPoint::BeforeTool].runs());
    let rows = capability.status_rows(&CapabilityContext::detached());
    assert_eq!(
        rows[0].value,
        "on · 2 hooks · 1 not supported yet · its gate denies every call"
    );
}

#[test]
fn an_ignored_extensions_holding_dev_lulu_denies_both_gates() {
    let fixture = Fx::new();
    let dir = fixture.dir(Scope::Global, "subject");
    // The gate is declared inline, and a sibling namespace that is not an
    // object makes `extensions` ignored whole: the gate must not go quiet.
    write(
        &dir,
        "plugin.json",
        &json!({"$schema": SCHEMA_ID, "name": "subject", "extensions": {
            "dev.lulu": {"hooks": {"protocol": 1, "hooks": {
                "before_tool": {"command": ["./dev.lulu/gate"]}}}},
            "com.other": 7}})
        .to_string(),
    );
    let found = fixture.discover();
    let plugin = loaded(&found, Scope::Global, "subject");
    assert!(plugin.manifest.extensions_ignored && plugin.manifest.lulu_extension_ignored);
    for phase in [HookPoint::BeforeTool, HookPoint::BeforeToolEgress] {
        let reason = plugin.gate_refusal(phase).expect("both phases deny");
        assert!(reason.contains("dev.lulu"), "{reason}");
    }
    assert_eq!(plugin.hook_count(), 0);
    // An `extensions` that is not an object cannot hold lulu's namespace.
    let other = Manifest::parse(
        json!({"$schema": SCHEMA_ID, "name": "p", "extensions": ["dev.lulu"]})
            .to_string()
            .as_bytes(),
        Path::new("/plugins/p"),
        PathBuf::new(),
    )
    .unwrap();
    assert!(other.extensions_ignored && !other.lulu_extension_ignored);
}

#[test]
fn a_command_rooted_after_its_dot_slash_counts_as_outside() {
    let value = json!({"protocol": 1, "hooks": {
        "before_turn": {"command": [".//etc/gate"]},
        "after_turn": {"command": ["././gate"]}
    }});
    let hooks = parse_hooks(&value).unwrap();
    assert!(hooks.refused.is_empty(), "{:?}", hooks.refused);
    assert!(hooks.entries[&HookPoint::BeforeTurn].command_outside_root);
    assert!(!hooks.entries[&HookPoint::AfterTurn].command_outside_root);
}

#[test]
fn only_a_pinned_project_plugin_is_hashed() {
    let fixture = Fx::new();
    fixture.plugin(Scope::Global, "global");
    let pinned = fixture.plugin(Scope::Project, "pinned");
    fixture.plugin(Scope::Project, "unpinned");
    let mut cfg = config::Config::default();
    cfg.set_plugin_trust_pin(
        crate::trust::trust_key(Scope::Project, &pinned, "pinned").unwrap(),
        "not-the-hash",
    );
    let capability = fixture.capability();
    capability.configure(&cfg);
    let found = capability.found();
    assert!(loaded(&found, Scope::Global, "global")
        .content_hash
        .is_none());
    assert!(loaded(&found, Scope::Project, "unpinned")
        .content_hash
        .is_none());
    assert_eq!(
        loaded(&found, Scope::Project, "pinned")
            .content_hash
            .as_deref(),
        content_hash(&pinned).as_deref()
    );
    // A pin that does not match is no trust.
    assert_eq!(
        capability.state_of(get(&found, Scope::Project, "pinned")),
        PluginState::Untrusted
    );
}

#[test]
fn the_keys_are_the_ones_skills_use() {
    let fixture = Fx::new();
    let global = fixture.plugin(Scope::Global, "same");
    let project = fixture.dir(Scope::Project, "same");
    // Switched by folder, as a skill is: a global and a project plugin of one
    // name never share a switch.
    assert_eq!(
        crate::trust::switch_key(&global),
        global.display().to_string()
    );
    assert_ne!(
        crate::trust::switch_key(&global),
        crate::trust::switch_key(&project)
    );
    // Pinned by `<workspace>:<name>`, as a project skill is; a global plugin
    // is never pinned.
    assert_eq!(
        crate::trust::trust_key(Scope::Project, &project, "same"),
        Some(format!("{}:same", fixture.workspace.path().display()))
    );
    assert_eq!(
        crate::trust::trust_key(Scope::Global, &global, "same"),
        None
    );
    // The bare name is not a switch key.
    let mut cfg = config::Config::default();
    cfg.set_plugin_on("same", false);
    let capability = fixture.capability();
    capability.configure(&cfg);
    assert_eq!(
        capability.state_of(get(&capability.found(), Scope::Global, "same")),
        PluginState::On
    );
}

#[test]
fn a_hook_is_labelled_by_its_status_message_or_by_plugin_and_hook() {
    let fixture = Fx::new();
    let dir = fixture.plugin(Scope::Global, "subject");
    write(
        &dir,
        "dev.lulu/hooks.json",
        r#"{"protocol":1,"hooks":{
            "before_tool":{"command":["./dev.lulu/gate"],"status_message":"Checking the call"},
            "after_turn":{"command":["./dev.lulu/log"]}}}"#,
    );
    let found = fixture.discover();
    let plugin = found[0].plugin().unwrap();
    assert_eq!(
        plugin.hook_label(HookPoint::BeforeTool),
        "Checking the call"
    );
    assert_eq!(
        plugin.hook_label(HookPoint::AfterTurn),
        "subject · after_turn"
    );
}
