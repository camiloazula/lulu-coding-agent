//! The config keys, trust, pins, the content hash and the status rows.

use super::*;

// ---------------------------------------------------------------------------
// Config, trust and the rows
// ---------------------------------------------------------------------------

#[test]
fn the_config_keys_read_and_write_what_skills_do() {
    let mut cfg = config::Config::default();
    assert!(cfg.plugins_off().is_empty() && cfg.plugins_trusted_pins().is_empty());
    cfg.set_plugin_on("a", false);
    cfg.set_plugin_on("b", false);
    cfg.set_plugin_on("a", false);
    assert_eq!(
        cfg.plugins_off(),
        HashSet::from(["a".to_owned(), "b".to_owned()])
    );
    cfg.set_plugin_on("a", true);
    cfg.set_plugin_on("zz", true);
    assert_eq!(cfg.plugins_off(), HashSet::from(["b".to_owned()]));
    cfg.set_plugin_on("b", true);
    assert!(cfg.plugins_off().is_empty());
    assert!(
        cfg.capabilities
            .get("plugins")
            .is_none_or(|entry| !entry.configurations.contains_key("off")),
        "an empty off list is removed"
    );

    cfg.set_plugin_trust_pin("/work:p", "abc");
    cfg.set_plugin_trust_pin("/work:q", "def");
    assert_eq!(cfg.plugins_trusted_pins()["/work:p"], "abc");
    cfg.set_plugin_trust_pin("/work:p", "new");
    assert_eq!(cfg.plugins_trusted_pins()["/work:p"], "new");
    cfg.remove_plugin_trust_pin("/work:p");
    assert_eq!(cfg.plugins_trusted_pins().len(), 1);
}

#[test]
fn a_fixture_home_and_a_shadowing_workspace_show_three_rows_in_status() {
    let fixture = Fx::new();
    fixture.full_plugin(Scope::Global, "redact");
    fixture.plugin(Scope::Global, "notes");
    // The project's `redact` is shadowed by the global one.
    fixture.plugin(Scope::Project, "redact");
    let capability = fixture.capability();
    capability.configure(&config::Config::default());
    let rows = capability.status_rows(&CapabilityContext::detached());
    let rows: Vec<(&str, &str)> = rows
        .iter()
        .map(|row| (row.field.as_str(), row.value.as_str()))
        .collect();
    assert_eq!(
        rows,
        [
            ("plugin notes", "on · 0 hooks"),
            ("plugin redact", "on · 2 hooks"),
            (
                "plugin redact (project)",
                "shadowed · a global plugin has this name"
            ),
        ]
    );
}

#[test]
fn every_state_has_its_row() {
    let fixture = Fx::new();
    fixture.plugin(Scope::Global, "running");
    fixture.plugin(Scope::Global, "switched-off");
    write(&fixture.dir(Scope::Global, "broken"), "plugin.json", "{");
    let trusted = fixture.plugin(Scope::Project, "trusted");
    fixture.plugin(Scope::Project, "asks");
    fixture.plugin(Scope::Project, "running");
    let capability = fixture.capability();
    let mut cfg = config::Config::default();
    cfg.set_plugin_on(
        &crate::trust::switch_key(&fixture.dir(Scope::Global, "switched-off")),
        false,
    );
    cfg.set_plugin_trust_pin(
        crate::trust::trust_key(Scope::Project, &trusted, "trusted").unwrap(),
        content_hash(&trusted).unwrap(),
    );
    capability.configure(&cfg);
    let states: Vec<(String, &str)> = capability
        .found()
        .iter()
        .map(|found| (found.name.clone(), capability.state_of(found).as_str()))
        .collect();
    assert_eq!(
        states,
        [
            ("broken".to_owned(), "unsupported"),
            ("running".to_owned(), "on"),
            ("switched-off".to_owned(), "off"),
            ("asks".to_owned(), "untrusted"),
            ("running".to_owned(), "shadowed"),
            ("trusted".to_owned(), "on"),
        ]
    );
    let rows = capability.status_rows(&CapabilityContext::detached());
    let value = |field: &str| {
        rows.iter()
            .find(|row| row.field == field)
            .unwrap()
            .value
            .clone()
    };
    assert!(value("plugin broken").starts_with("unsupported · plugin.json is not valid JSON"));
    assert_eq!(
        value("plugin asks (project)"),
        "untrusted · 0 hooks · asks before it loads"
    );
    assert_eq!(value("plugin switched-off"), "off · 0 hooks");
}

#[test]
fn changing_a_project_plugins_file_drops_its_pin() {
    let fixture = Fx::new();
    let dir = fixture.full_plugin(Scope::Project, "proj");
    let key = crate::trust::trust_key(Scope::Project, &dir, "proj").unwrap();
    let mut cfg = config::Config::default();
    cfg.set_plugin_trust_pin(key, content_hash(&dir).unwrap());
    let capability = fixture.capability();
    capability.configure(&cfg);
    assert_eq!(
        capability.state_of(get(&capability.found(), Scope::Project, "proj")),
        PluginState::On
    );
    // A hook program changes: the pin no longer holds.
    write(&dir, "dev.lulu/gate", "changed");
    capability.configure(&cfg);
    assert_eq!(
        capability.state_of(get(&capability.found(), Scope::Project, "proj")),
        PluginState::Untrusted
    );
}

#[test]
fn a_global_plugin_is_trusted_and_has_no_pin() {
    let fixture = Fx::new();
    fixture.plugin(Scope::Global, "mine");
    let found = fixture.discover();
    assert!(loaded(&found, Scope::Global, "mine").content_hash.is_none());
    assert_eq!(
        plugin_state(get(&found, Scope::Global, "mine")),
        PluginState::On
    );
}

#[test]
fn the_content_hash_covers_every_entry_and_never_follows_a_link() {
    let dir = TempDir::new().unwrap();
    write(dir.path(), "plugin.json", "{}");
    write(dir.path(), "skills/a/SKILL.md", "one");
    let first = content_hash(dir.path()).unwrap();
    assert_eq!(content_hash(dir.path()).unwrap(), first, "stable");
    // A new file, a changed file and a new empty folder each change it.
    write(dir.path(), "new", "x");
    let second = content_hash(dir.path()).unwrap();
    assert_ne!(second, first);
    write(dir.path(), "skills/a/SKILL.md", "two");
    let third = content_hash(dir.path()).unwrap();
    assert_ne!(third, second);
    std::fs::create_dir(dir.path().join("empty")).unwrap();
    assert_ne!(content_hash(dir.path()).unwrap(), third);
    // A path that moves is a different plugin, though its bytes are the same.
    let moved = TempDir::new().unwrap();
    write(moved.path(), "plugin.json", "{}");
    write(moved.path(), "elsewhere/SKILL.md", "one");
    assert_ne!(content_hash(moved.path()).unwrap(), first);
    #[cfg(unix)]
    {
        let outside = TempDir::new().unwrap();
        write(outside.path(), "target", "first");
        let linked = TempDir::new().unwrap();
        symlink(&outside.path().join("target"), &linked.path().join("link"));
        let before = content_hash(linked.path()).unwrap();
        // The target's content is not hashed: the link is its path text.
        write(outside.path(), "target", "second");
        assert_eq!(content_hash(linked.path()).unwrap(), before);
        std::fs::remove_file(linked.path().join("link")).unwrap();
        symlink(&outside.path().join("other"), &linked.path().join("link"));
        assert_ne!(content_hash(linked.path()).unwrap(), before);
    }
    assert!(content_hash(&dir.path().join("missing")).is_none());
}
