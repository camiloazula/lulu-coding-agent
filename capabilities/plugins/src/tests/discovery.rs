//! Discovery: the order of plugins, shadowing, links, folders and namespaces.

use capabilities_core::workspace_fs::slash_spelled;

use super::*;

// ---------------------------------------------------------------------------
// Discovery
// ---------------------------------------------------------------------------

#[test]
fn plugins_are_listed_global_before_project_and_by_name() {
    let fixture = Fx::new();
    fixture.plugin(Scope::Global, "zeta");
    fixture.plugin(Scope::Global, "alpha");
    fixture.plugin(Scope::Project, "beta");
    // Not plugins: hidden, a file, and the data folder.
    std::fs::create_dir_all(fixture.dir(Scope::Global, ".hidden")).unwrap();
    write(&fixture.home.path().join("plugins"), "stray.txt", "x");
    std::fs::create_dir_all(fixture.home.path().join("plugins/data/alpha")).unwrap();
    let found = fixture.discover();
    assert_eq!(
        names(&found),
        [
            (Scope::Global, "alpha"),
            (Scope::Global, "zeta"),
            (Scope::Project, "beta")
        ]
    );
}

#[test]
fn a_global_plugin_wins_a_name_clash_and_the_project_one_is_shadowed() {
    let fixture = Fx::new();
    fixture.plugin(Scope::Global, "same");
    // The project's folder is not even read: it holds nothing valid.
    write(
        &fixture.dir(Scope::Project, "same"),
        "plugin.json",
        "garbage",
    );
    let found = fixture.discover();
    assert!(matches!(
        get(&found, Scope::Global, "same").discovered,
        Discovered::Loaded(_)
    ));
    let shadow = get(&found, Scope::Project, "same");
    assert!(matches!(shadow.discovered, Discovered::Shadowed));
    assert_eq!(plugin_state(shadow), PluginState::Shadowed);
}

#[test]
fn a_directory_with_no_manifest_is_listed_as_unsupported() {
    let fixture = Fx::new();
    std::fs::create_dir_all(fixture.dir(Scope::Global, "empty")).unwrap();
    let found = fixture.discover();
    assert_eq!(rejection(&found, Scope::Global, "empty"), "no plugin.json");
    assert_eq!(
        plugin_state(get(&found, Scope::Global, "empty")),
        PluginState::Unsupported
    );
}

#[test]
fn symlinked_plugin_dir_is_skipped() {
    let fixture = Fx::new();
    let real = fixture.plugin(Scope::Global, "real");
    std::fs::create_dir_all(fixture.workspace.path().join(".lulu/plugins")).unwrap();
    symlink(&real, &fixture.dir(Scope::Global, "linked"));
    let outside = TempDir::new().unwrap();
    write(outside.path(), "plugin.json", &manifest_text("hijack"));
    symlink(outside.path(), &fixture.dir(Scope::Project, "hijack"));
    // The project root exists and holds only a link.
    assert!(fixture.dir(Scope::Project, "hijack").is_symlink());
    let found = fixture.discover();
    assert_eq!(names(&found), [(Scope::Global, "real")]);
}

#[test]
fn symlinked_plugins_root_is_rejected() {
    let fixture = Fx::new();
    let elsewhere = TempDir::new().unwrap();
    write(
        &elsewhere.path().join("plugins/p"),
        "plugin.json",
        &manifest_text("p"),
    );
    symlink(
        &elsewhere.path().join("plugins"),
        &fixture.home.path().join("plugins"),
    );
    assert!(
        fixture.discover().is_empty(),
        "a symlinked global root is rejected"
    );

    // A symlinked `.lulu` above the project root is rejected too.
    let linked_workspace = TempDir::new().unwrap();
    write(
        &elsewhere.path().join("dot-lulu/plugins/q"),
        "plugin.json",
        &manifest_text("q"),
    );
    symlink(
        &elsewhere.path().join("dot-lulu"),
        &linked_workspace.path().join(".lulu"),
    );
    let roots = Roots::in_storage(
        &StorageDirs::at(TempDir::new().unwrap().path()),
        &[linked_workspace.path().to_path_buf()],
    );
    assert!(discover(&roots).is_empty());
}

#[cfg(unix)]
#[test]
fn a_symlinked_manifest_rejects_its_plugin_and_not_its_sibling() {
    let fixture = Fx::new();
    fixture.plugin(Scope::Global, "sibling");
    let dir = fixture.dir(Scope::Global, "linked-manifest");
    std::fs::create_dir_all(&dir).unwrap();
    let outside = TempDir::new().unwrap();
    write(outside.path(), "m.json", &manifest_text("linked-manifest"));
    symlink(&outside.path().join("m.json"), &dir.join("plugin.json"));
    let found = fixture.discover();
    assert!(rejection(&found, Scope::Global, "linked-manifest").contains("plugin.json"));
    loaded(&found, Scope::Global, "sibling");
}

#[test]
fn a_plugin_with_skills_and_mcp_and_no_dev_lulu_is_a_hook_less_plugin() {
    let fixture = Fx::new();
    let dir = fixture.plugin(Scope::Global, "notes");
    write(
        &dir,
        "skills/a/SKILL.md",
        "---\nname: a\ndescription: a\n---\nb\n",
    );
    write(&dir, "mcp.json", &mcp_text());
    let found = fixture.discover();
    let plugin = loaded(&found, Scope::Global, "notes");
    assert_eq!(plugin.hook_count(), 0);
    assert!(plugin
        .skills_dir
        .as_deref()
        .is_some_and(|skills| skills.ends_with("skills")));
    assert!(plugin
        .mcp_file
        .as_deref()
        .is_some_and(|mcp| mcp.ends_with("mcp.json")));
    assert!(!plugin.gate_refusals.any());
    assert!(plugin.findings.is_empty(), "{:?}", plugin.findings);
}

#[test]
fn a_plugin_with_only_another_clients_folder_loads_with_nothing_and_says_so() {
    let fixture = Fx::new();
    let dir = fixture.plugin(Scope::Global, "foreign");
    write(&dir, "com.example.other/run.sh", "x");
    let capability = fixture.capability();
    capability.configure(&config::Config::default());
    let found = fixture.discover();
    let plugin = loaded(&found, Scope::Global, "foreign");
    assert_eq!(plugin.hook_count(), 0);
    assert!(plugin.skills_dir.is_none() && plugin.mcp_file.is_none());
    assert_eq!(plugin.other_namespaces, ["com.example.other"]);
    assert_eq!(plugin.findings.len(), 1);
    assert_eq!(plugin.findings[0].rung, Rung::Reported);
    let rows = capability.status_rows(&CapabilityContext::detached());
    assert_eq!(rows.len(), 1);
    assert!(
        rows[0].value.contains("0 hooks") && rows[0].value.contains("1 other client"),
        "{:?}",
        rows[0]
    );
}

#[test]
fn the_extension_namespace_is_lulus_and_each_foreign_one_is_counted_once() {
    let fixture = Fx::new();
    let dir = fixture.dir(Scope::Global, "multi");
    write(
        &dir,
        "plugin.json",
        &json!({"$schema": SCHEMA_ID, "name": "multi", "extensions": {
            "com.a": {}, "com.b": {}, "dev.lulu": {}}})
        .to_string(),
    );
    write(&dir, "com.a/x", "x");
    write(&dir, "dev.lulu/other-file", "x");
    let found = fx_found(&fixture);
    let plugin = loaded(&found, Scope::Global, "multi");
    assert_eq!(plugin.other_namespaces, ["com.a", "com.b"]);
    assert_eq!(LULU_NAMESPACE, "dev.lulu");
    assert!(!plugin
        .other_namespaces
        .iter()
        .any(|namespace| namespace == "dev.lulu"));
}

fn fx_found(fixture: &Fx) -> Vec<Found> {
    fixture.discover()
}

#[test]
fn plugin_root_and_plugin_data_come_from_the_manifest() {
    let fixture = Fx::new();
    fixture.plugin(Scope::Global, "paths");
    let found = fixture.discover();
    let plugin = loaded(&found, Scope::Global, "paths");
    assert_eq!(plugin.plugin_root(), fixture.dir(Scope::Global, "paths"));
    assert_eq!(
        plugin.plugin_data(),
        fixture.dirs().plugins_data_dir("paths")
    );
    assert_eq!(plugin.manifest.plugin_data(), plugin.plugin_data());
}

/// A folder with everything a plugin may hold loads as this plugin, with
/// these findings in this order: what stage E's cut of `load` stands on.
#[test]
fn a_folder_with_everything_loads_whole_with_its_findings_in_order() {
    let fixture = Fx::new();
    let dir = fixture.full_plugin(Scope::Global, "all");
    write(
        &dir,
        "plugin.json",
        &json!({"$schema": SCHEMA_ID, "name": "all", "version": "1.2.0",
            "colour": "blue", "extensions": {"com.b": {}}})
        .to_string(),
    );
    write(
        &dir,
        "mcp.json",
        &json!({"$schema": MCP_SCHEMA_ID, "mcpServers": {
            "all": {"type": "stdio", "command": "./serve", "args": ["--stdio"]}}})
        .to_string(),
    );
    write(&dir, "com.a/run.sh", "x");
    let found = fixture.discover();
    let plugin = loaded(&found, Scope::Global, "all");
    let mut shown = format!("{plugin:#?}");
    // Debug escapes a Windows `\`; the expected text spells paths with `/`.
    if cfg!(windows) {
        shown = shown.replace("\\\\", "/");
    }
    let shown = shown.replace(&slash_spelled(fixture.home.path()), "<home>");
    assert_eq!(
        plugin
            .findings
            .iter()
            .map(|finding| format!(
                "{:?} {:?}: {}",
                finding.rung, finding.component, finding.message
            ))
            .collect::<Vec<_>>(),
        [
            "Reported Manifest: unknown field \"colour\" ignored",
            "Reported Namespace: namespace com.a belongs to another client: ignored",
            "Reported Namespace: namespace com.b belongs to another client: ignored",
        ]
    );
    assert_eq!(shown, PLUGIN_WITH_EVERYTHING);
}

/// The plugin of `a_folder_with_everything_loads_whole_with_its_findings_in_order`.
const PLUGIN_WITH_EVERYTHING: &str = r#"Plugin {
    name: "all",
    dir: "<home>/plugins/all",
    scope: Global,
    manifest: Manifest {
        name: "all",
        version: Some(
            "1.2.0",
        ),
        description: None,
        author: None,
        homepage: None,
        repository: None,
        license: None,
        keywords: [],
        extensions: {
            "com.b": Object {},
        },
        unknown_fields: [
            "colour",
        ],
        extensions_ignored: false,
        lulu_extension_ignored: false,
        root: "<home>/plugins/all",
        data_dir: "<home>/plugins/data/all",
    },
    hooks: PluginHooks {
        entries: {
            BeforeTool: HookSpec {
                command: [
                    "./dev.lulu/gate",
                ],
                timeout: 1s,
                timeout_given: false,
                matcher: Some(
                    Matcher {
                        source: "bash|write",
                        kind: Names(
                            [
                                "bash",
                                "write",
                            ],
                        ),
                    },
                ),
                is_async: false,
                status_message: None,
                mode: Command,
                command_outside_root: false,
            },
            AfterTurn: HookSpec {
                command: [
                    "./dev.lulu/log",
                ],
                timeout: 5s,
                timeout_given: false,
                matcher: None,
                is_async: true,
                status_message: None,
                mode: Command,
                command_outside_root: false,
            },
        },
        refused: [],
        noted: [],
        egress_proxy: None,
        secrets: [],
        tools: [],
        refused_tools: [],
        outside_sandbox: [],
    },
    gate_refusals: GateRefusals {
        before_tool: None,
        before_tool_egress: None,
    },
    skills_dir: Some(
        "<home>/plugins/all/skills",
    ),
    skills: [
        "one",
    ],
    mcp_file: Some(
        "<home>/plugins/all/mcp.json",
    ),
    mcp_servers: [
        PluginMcpServer {
            plugin: "all",
            name: "all",
            transport: Stdio {
                command: "<home>/plugins/all/serve",
                args: [
                    "--stdio",
                ],
                env: {
                    "PLUGIN_DATA": "<home>/plugins/data/all",
                    "PLUGIN_ROOT": "<home>/plugins/all",
                },
                cwd: "<home>/plugins/all",
                root: "<home>/plugins/all",
                data: "<home>/plugins/data/all",
                guard: None,
                egress: None,
                secrets: [],
                sandbox: None,
            },
            aliases: [],
            withheld_tools: [],
        },
    ],
    findings: [
        Finding {
            rung: Reported,
            component: Manifest,
            message: "unknown field \"colour\" ignored",
        },
        Finding {
            rung: Reported,
            component: Namespace,
            message: "namespace com.a belongs to another client: ignored",
        },
        Finding {
            rung: Reported,
            component: Namespace,
            message: "namespace com.b belongs to another client: ignored",
        },
    ],
    other_namespaces: [
        "com.a",
        "com.b",
    ],
    content_hash: None,
    pin_seen: None,
}"#;
