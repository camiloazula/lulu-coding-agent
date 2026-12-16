//! The pin kept where a plugin's code starts, the watch on it, and a plain reason.

use super::*;

// ---------------------------------------------------------------------------
// The pin kept where the plugin's code starts, and what a plugin may say
// ---------------------------------------------------------------------------

/// A project plugin pinned to its folder as it is, scanned and watched.
fn watched(fixture: &Fx) -> (PathBuf, std::sync::Arc<crate::PinWatch>) {
    let dir = fixture.full_plugin(Scope::Project, "watched");
    let mut cfg = config::Config::default();
    cfg.set_plugin_trust_pin(
        format!("{}:watched", fixture.workspace.path().display()),
        content_hash(&dir).unwrap(),
    );
    let mut found = fixture.discover();
    crate::hash_pinned(&mut found, &cfg.plugins_trusted_pins());
    let plugin = found[0].plugin().unwrap();
    (
        dir,
        crate::PinWatch::of(plugin).expect("a pinned project plugin"),
    )
}

#[test]
fn a_watch_holds_while_the_folder_is_the_pin_and_a_touch_is_not_a_change() {
    let fixture = Fx::new();
    let (dir, watch) = watched(&fixture);
    assert!(watch.holds());
    // Rewritten with the same bytes: the modification time moves, the hash does not.
    let manifest = dir.join("plugin.json");
    std::fs::write(&manifest, std::fs::read(&manifest).unwrap()).unwrap();
    assert!(watch.holds());
    assert!(!watch.dropped());
}

#[test]
fn a_watch_drops_for_good_when_the_content_changed() {
    // A new file, a changed hook and a changed manifest are each a change.
    for (relative, text) in [
        ("note.txt", "x"),
        ("dev.lulu/hooks.json", "{\"protocol\":1,\"hooks\":{}}"),
        ("plugin.json", "{}"),
    ] {
        let fixture = Fx::new();
        let (dir, watch) = watched(&fixture);
        assert!(watch.holds());
        write(&dir, relative, text);
        assert!(!watch.holds(), "{relative} is a change");
        assert!(watch.dropped());
    }

    let fixture = Fx::new();
    let (dir, watch) = watched(&fixture);
    std::fs::remove_dir_all(dir.join("skills")).unwrap();
    assert!(!watch.holds(), "a removed folder is a change");
    let refused = watch.spawn_check().unwrap_err().to_string();
    assert!(refused.contains("/plugins trust watched"), "{refused}");
    // Put back as it was, the hooks stay dropped (only a scan brings them
    // back), and a server's spawn, which keeps nothing, goes ahead.
    write(
        &dir,
        "skills/one/SKILL.md",
        "---\nname: one\ndescription: one\n---\nbody\n",
    );
    assert!(!watch.holds());
    assert!(!watch.holds_this_turn());
    assert!(watch.spawn_check().is_ok());
}

/// The hooks look at the folder once a turn: the first ask after
/// `next_turn` looks, the rest of the turn keeps its answer.
#[test]
fn a_watch_looks_once_a_turn() {
    let fixture = Fx::new();
    let (dir, watch) = watched(&fixture);
    assert!(
        watch.holds_this_turn(),
        "a new watch looks at its first ask"
    );
    write(&dir, "note.txt", "x");
    assert!(
        watch.holds_this_turn(),
        "the turn keeps the answer it had: the change counts from the next turn"
    );
    assert!(!watch.dropped());
    watch.next_turn();
    assert!(!watch.holds_this_turn(), "the next turn's look sees it");
    assert!(watch.dropped());
    watch.next_turn();
    assert!(!watch.holds_this_turn(), "dropped for good");
}

#[test]
fn only_a_pinned_project_plugin_is_watched() {
    let fixture = Fx::new();
    fixture.full_plugin(Scope::Global, "global-one");
    fixture.full_plugin(Scope::Project, "unpinned");
    for entry in fixture.discover() {
        assert!(
            crate::PinWatch::of(entry.plugin().unwrap()).is_none(),
            "{}: a global plugin is never pinned and an unpinned one has no hash",
            entry.name
        );
    }
}

#[test]
fn a_reason_is_plain_and_bounded() {
    use crate::capability::clean_reason;
    assert_eq!(clean_reason("no rm -rf here"), "no rm -rf here");
    assert_eq!(clean_reason("a\nb\r\nc\td"), "a b  c d");
    assert_eq!(clean_reason("red\u{1b}[31m text\u{7}\u{0}"), "red[31m text");
    assert_eq!(clean_reason("  padded  "), "padded");
    let long = "é".repeat(600);
    let cut = clean_reason(&long);
    assert_eq!(cut.chars().count(), 501);
    assert!(cut.ends_with('…') && cut.starts_with("éé"));
    assert_eq!(
        clean_reason(&"x".repeat(500)).chars().count(),
        500,
        "500 is kept whole"
    );
}
