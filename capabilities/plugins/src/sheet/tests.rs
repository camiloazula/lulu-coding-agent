//! The Plugins sheet's tests: its pills, its parts and the registry rows.

use super::*;
use crate::registry::Index;

fn entry(name: &str, state: PluginState) -> Entry {
    Entry {
        name: name.to_owned(),
        description: String::new(),
        scope: Scope::Global,
        state,
        dir: PathBuf::from(name),
        folder: name.to_owned(),
        detail: String::new(),
        on: state == PluginState::On,
        actions: EntryActions {
            can_switch: true,
            can_trust: false,
            removable: true,
        },
        pinned: false,
        capability_on: true,
        hooks: Vec::new(),
        refused: Vec::new(),
        skills: Parts::default(),
        servers: Parts::default(),
        server_rows: Vec::new(),
        secrets: Vec::new(),
        other_clients: 0,
        notes: Vec::new(),
        origin: None,
    }
}

#[test]
fn the_from_line_says_the_source_the_commit_and_a_change() {
    let mut entry = entry("lulu-chrome", PluginState::On);
    assert_eq!(entry.from_words(), "not recorded");
    entry.origin = Some(OriginRow {
        from: "camiloazula/lulu-coding-agents-plugins#lulu-chrome".to_owned(),
        version: Some("0.4.0".to_owned()),
        commit: Some("98b9d7a3c991".to_owned()),
        changed: false,
    });
    let words = "camiloazula/lulu-coding-agents-plugins#lulu-chrome · 0.4.0 · commit 98b9d7a3c991";
    assert_eq!(entry.from_words(), words);
    if let Some(origin) = &mut entry.origin {
        origin.changed = true;
    }
    assert_eq!(
        entry.from_words(),
        format!("{words} · changed since it was installed")
    );
}

#[test]
fn a_pill_names_the_one_state_the_switch_cannot_say() {
    let pill = |state, needs_key| {
        entry("a", state)
            .pill(needs_key)
            .map(|pill| (pill.text, pill.tone))
    };
    // On and off are the switch's to say.
    assert_eq!(pill(PluginState::On, false), None);
    assert_eq!(pill(PluginState::Off, false), None);
    assert_eq!(
        pill(PluginState::Untrusted, false),
        Some(("Asks before it loads", PillTone::Attention))
    );
    assert_eq!(
        pill(PluginState::Shadowed, false),
        Some(("Shadowed", PillTone::Quiet))
    );
    // A missing key waits quietly while the plugin is off, and behind
    // the question of trust: a key is of no use to a plugin that does not
    // load. A plugin with no switch has no key to miss.
    assert_eq!(
        pill(PluginState::On, true),
        Some((NEEDS_KEY, PillTone::Attention))
    );
    assert_eq!(
        pill(PluginState::Untrusted, true),
        Some(("Asks before it loads", PillTone::Attention))
    );
    assert_eq!(
        pill(PluginState::Off, true),
        Some((NEEDS_KEY, PillTone::Quiet))
    );
    assert_eq!(
        pill(PluginState::Shadowed, true),
        Some(("Shadowed", PillTone::Quiet))
    );
    let mut failing = entry("a", PluginState::On);
    failing.hooks.push(HookRow {
        point: "before_tool".to_owned(),
        matcher: None,
        is_async: false,
        timeout: Duration::from_secs(1),
        runs: true,
        status_message: None,
        check: CheckState::Failed {
            step: "Spawn".to_owned(),
            message: "no".to_owned(),
        },
        notes: Vec::new(),
    });
    // A failed check is said before a missing key.
    for needs_key in [false, true] {
        assert_eq!(
            failing.pill(needs_key),
            Some(Pill {
                text: "Check failed",
                tone: PillTone::Failed
            })
        );
    }
}

/// Which of a plugin's parts the agent loaded.
struct Loaded {
    skills: bool,
    servers: bool,
}

#[test]
fn parts_say_once_what_would_load_them_and_promise_nothing_they_cannot_keep() {
    let parts = |state, capability_on, loaded: Loaded| {
        let mut entry = entry("a", state);
        entry.capability_on = capability_on;
        entry.skills = Parts {
            count: 2,
            loaded: loaded.skills,
        };
        entry.servers = Parts {
            count: 1,
            loaded: loaded.servers,
        };
        entry.parts_words()
    };
    assert_eq!(
        parts(
            PluginState::On,
            true,
            Loaded {
                skills: true,
                servers: true
            }
        ),
        "2 skills · 1 server"
    );
    // The agent reads some: the part it does not read is marked alone.
    assert_eq!(
        parts(
            PluginState::On,
            true,
            Loaded {
                skills: true,
                servers: false
            }
        ),
        "2 skills · 1 server (not loaded)"
    );
    assert_eq!(
        parts(
            PluginState::On,
            true,
            Loaded {
                skills: false,
                servers: true
            }
        ),
        "2 skills (not loaded) · 1 server"
    );
    // It reads none: said once, with what would load them.
    assert_eq!(
        parts(
            PluginState::Off,
            true,
            Loaded {
                skills: false,
                servers: false
            }
        ),
        "2 skills · 1 server · loads when switched on"
    );
    assert_eq!(
        parts(
            PluginState::Untrusted,
            true,
            Loaded {
                skills: false,
                servers: false
            }
        ),
        "2 skills · 1 server · loads once trusted"
    );
    assert_eq!(
        parts(
            PluginState::On,
            true,
            Loaded {
                skills: false,
                servers: false
            }
        ),
        "2 skills · 1 server · not loaded"
    );
    // With the plugins capability off, neither the switch nor trust
    // would load them.
    for state in [PluginState::Off, PluginState::Untrusted, PluginState::On] {
        assert_eq!(
            parts(
                state,
                false,
                Loaded {
                    skills: false,
                    servers: false
                }
            ),
            "2 skills · 1 server · not loaded",
            "{state:?}"
        );
    }
    // Other clients' namespaces are counted last, and alone when the
    // plugin has nothing else.
    let mut other = entry("a", PluginState::Off);
    other.other_clients = 1;
    assert_eq!(other.parts_words(), "1 other client");
    other.skills = Parts {
        count: 1,
        loaded: false,
    };
    assert_eq!(
        other.parts_words(),
        "1 skill · loads when switched on · 1 other client"
    );
    assert_eq!(entry("a", PluginState::On).parts_words(), "");
}

#[test]
fn the_registry_rows_leave_out_what_is_installed_in_any_state() {
    let index = Index::parse(
        r#"{"version":1,"plugins":{
                "alpha":{"description":"A","versions":["0.1.0","0.2.0"]},
                "beta":{"description":"B"},
                "gamma":{"description":"C"}}}"#,
    )
    .unwrap();
    let installed = [
        entry("beta", PluginState::Off),
        entry("other", PluginState::On),
    ];
    let rows = available(&installed, &index);
    let names: Vec<&str> = rows.iter().map(|row| row.name.as_str()).collect();
    assert_eq!(names, ["alpha", "gamma"]);
    assert_eq!(rows[0].version.as_deref(), Some("0.2.0"));
    assert_eq!(rows[1].version, None);
    assert_eq!(available(&[], &Index::default()), Vec::new());
}

#[test]
fn a_registry_description_is_one_bounded_line_with_no_controls() {
    let long = "x".repeat(10_000);
    let index = Index::parse(&format!(
        r#"{{"version":1,"plugins":{{
                "evil":{{"description":"line one\nline two\u001b]0;title\u0007\u202eend"}},
                "huge":{{"description":"{long}"}}}}}}"#
    ))
    .unwrap();
    let rows = available(&[], &index);
    assert_eq!(rows[0].description, "line one line two]0;titleend");
    assert_eq!(rows[1].description.chars().count(), LINE_CHARS + 1);
    assert!(rows[1].description.ends_with('…'));
    let failed = registry_failed("git said\r\nno\u{1b}[31m");
    assert!(!failed.chars().any(char::is_control), "{failed:?}");
}

#[test]
fn an_odd_version_is_quoted_in_the_from_line() {
    let record = crate::install::InstallRecord {
        plugin: "key".to_owned(),
        installed_at: 0,
        origin: crate::install::Origin::Repository,
        url: Some("https://github.com/me/x.git".to_owned()),
        subdir: None,
        requested: None,
        commit: Some("a".repeat(40)),
        content_hash: "hash".to_owned(),
        version: Some("1.0.0 · changed".to_owned()),
    };
    let row = entries::origin_row(&record, Some("hash"));
    assert_eq!(row.version.as_deref(), Some("\"1.0.0 . changed\""));
}
