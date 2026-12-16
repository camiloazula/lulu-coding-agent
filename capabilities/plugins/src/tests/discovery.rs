//! Discovery: the order of plugins, shadowing, links, folders and namespaces.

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

#[cfg(unix)]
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

#[cfg(unix)]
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
