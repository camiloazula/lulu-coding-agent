//! The sheet's entries, each whole: what stage E's cut of `sheet.rs` and
//! `Entry`'s parts stand on.

use capabilities_core::workspace_fs::slash_spelled;

use super::*;

/// An entry as text, with the fixture's folders named for what they are.
fn shown(fixture: &Fx, entry: &Entry) -> String {
    let mut text = format!("{entry:#?}");
    // Debug escapes a Windows `\`; the expected text spells paths with `/`.
    if cfg!(windows) {
        text = text.replace("\\\\", "/");
    }
    // The global label first: it starts with `~` when the home holds it.
    text.replace(&global_label(), "<home>/plugins")
        .replace(&slash_spelled(fixture.workspace.path()), "<workspace>")
        .replace(&slash_spelled(lulu_home()), "<home>")
}

/// `entries_in` reads the plugins of the home it is given, and none of the
/// Lulu home the process has.
#[test]
fn entries_in_reads_the_home_it_is_given() {
    let fixture = Fx::new();
    full(&fixture, false, "alpha");
    let elsewhere = TempDir::new().unwrap();
    let home = StorageDirs::at(elsewhere.path());
    manifest(&home.plugins_dir().join("beta"), "beta", "Lives elsewhere");
    let roots = capability_plugins::Roots::in_storage(&home, &fixture.dirs);
    let entries = sheet::entries_in(&Fx::config(), &roots);
    let names: Vec<&str> = entries.iter().map(|entry| entry.name.as_str()).collect();
    assert_eq!(names, ["beta"]);
    assert_eq!(entries[0].scope, Scope::Global);
}

/// The three plugins of `three_plugins_in_three_states_read_in_the_skills_sheets_words`,
/// each entry whole.
#[test]
fn the_entries_of_three_plugins_in_three_states_are_whole() {
    let fixture = Fx::new();
    full(&fixture, false, "alpha");
    full(&fixture, true, "beta");
    full(&fixture, true, "gamma");
    let mut cfg = Fx::config();
    fixture.run(
        ops::Command::Trust {
            name: "gamma".into(),
            trust: true,
        },
        &mut cfg,
    );
    fixture.run(
        ops::Command::Switch {
            name: "gamma".into(),
            on: false,
        },
        &mut cfg,
    );
    assert_eq!(shown(&fixture, &fixture.entry(&cfg, "alpha")), ALPHA);
    assert_eq!(shown(&fixture, &fixture.entry(&cfg, "beta")), BETA);
    assert_eq!(shown(&fixture, &fixture.entry(&cfg, "gamma")), GAMMA);
}

/// `alpha`: global, trusted and on.
const ALPHA: &str = r#"Entry {
    name: "alpha",
    description: "Keeps paths out of answers",
    scope: Global,
    state: On,
    dir: "<home>/plugins/alpha",
    folder: "<home>/plugins/alpha",
    detail: "Always trusted · <home>/plugins",
    on: true,
    actions: EntryActions {
        can_switch: true,
        can_trust: false,
        removable: true,
    },
    pinned: false,
    capability_on: true,
    hooks: [
        HookRow {
            point: "before_request",
            matcher: None,
            is_async: false,
            timeout: 2s,
            runs: true,
            status_message: Some(
                "Trimming the request",
            ),
            check: NotChecked,
            notes: [],
        },
        HookRow {
            point: "before_tool",
            matcher: Some(
                "bash|write",
            ),
            is_async: false,
            timeout: 250ms,
            runs: true,
            status_message: None,
            check: NotChecked,
            notes: [],
        },
        HookRow {
            point: "after_turn",
            matcher: None,
            is_async: true,
            timeout: 5s,
            runs: true,
            status_message: None,
            check: NotChecked,
            notes: [],
        },
    ],
    refused: [],
    skills: Parts {
        count: 2,
        loaded: true,
    },
    servers: Parts {
        count: 1,
        loaded: true,
    },
    server_rows: [
        ServerRow {
            name: "local",
            starts: "${PLUGIN_ROOT}/bin/server",
            guarded: false,
            outside: None,
        },
    ],
    secrets: [],
    other_clients: 0,
    notes: [],
    origin: None,
}"#;

/// `beta`: a project plugin that asks.
const BETA: &str = r#"Entry {
    name: "beta",
    description: "Keeps paths out of answers",
    scope: Project,
    state: Untrusted,
    dir: "<workspace>/.lulu/plugins/beta",
    folder: ".lulu/plugins/beta",
    detail: "Asks before it loads · .lulu/plugins",
    on: true,
    actions: EntryActions {
        can_switch: true,
        can_trust: true,
        removable: true,
    },
    pinned: false,
    capability_on: true,
    hooks: [
        HookRow {
            point: "before_request",
            matcher: None,
            is_async: false,
            timeout: 2s,
            runs: true,
            status_message: Some(
                "Trimming the request",
            ),
            check: NotChecked,
            notes: [],
        },
        HookRow {
            point: "before_tool",
            matcher: Some(
                "bash|write",
            ),
            is_async: false,
            timeout: 250ms,
            runs: true,
            status_message: None,
            check: NotChecked,
            notes: [],
        },
        HookRow {
            point: "after_turn",
            matcher: None,
            is_async: true,
            timeout: 5s,
            runs: true,
            status_message: None,
            check: NotChecked,
            notes: [],
        },
    ],
    refused: [],
    skills: Parts {
        count: 2,
        loaded: false,
    },
    servers: Parts {
        count: 1,
        loaded: false,
    },
    server_rows: [
        ServerRow {
            name: "local",
            starts: "${PLUGIN_ROOT}/bin/server",
            guarded: false,
            outside: None,
        },
    ],
    secrets: [],
    other_clients: 0,
    notes: [],
    origin: None,
}"#;

/// `gamma`: a project plugin trusted and turned off.
const GAMMA: &str = r#"Entry {
    name: "gamma",
    description: "Keeps paths out of answers",
    scope: Project,
    state: Off,
    dir: "<workspace>/.lulu/plugins/gamma",
    folder: ".lulu/plugins/gamma",
    detail: "Off · .lulu/plugins",
    on: false,
    actions: EntryActions {
        can_switch: true,
        can_trust: true,
        removable: true,
    },
    pinned: true,
    capability_on: true,
    hooks: [
        HookRow {
            point: "before_request",
            matcher: None,
            is_async: false,
            timeout: 2s,
            runs: true,
            status_message: Some(
                "Trimming the request",
            ),
            check: NotChecked,
            notes: [],
        },
        HookRow {
            point: "before_tool",
            matcher: Some(
                "bash|write",
            ),
            is_async: false,
            timeout: 250ms,
            runs: true,
            status_message: None,
            check: NotChecked,
            notes: [],
        },
        HookRow {
            point: "after_turn",
            matcher: None,
            is_async: true,
            timeout: 5s,
            runs: true,
            status_message: None,
            check: NotChecked,
            notes: [],
        },
    ],
    refused: [],
    skills: Parts {
        count: 2,
        loaded: false,
    },
    servers: Parts {
        count: 1,
        loaded: false,
    },
    server_rows: [
        ServerRow {
            name: "local",
            starts: "${PLUGIN_ROOT}/bin/server",
            guarded: false,
            outside: None,
        },
    ],
    secrets: [],
    other_clients: 0,
    notes: [],
    origin: None,
}"#;

/// What draws nothing in a plugin's words is marked in its row, so that one
/// command, matcher or key label cannot read as another.
#[test]
fn a_plugins_words_on_its_row_hide_nothing() {
    let fixture = Fx::new();
    let dir = fixture.dir(false, "alpha");
    manifest(&dir, "alpha", "Keeps\u{e0041} paths\u{ad} out");
    write(
        &dir,
        "mcp.json",
        &json!({
            "$schema": MCP_SCHEMA,
            "mcpServers": { "local": {
                "type": "stdio", "command": "./bin/server", "args": ["--to=a\u{2060}b"],
            } }
        }),
    );
    write(
        &dir,
        "dev.lulu/hooks.json",
        &json!({
            "protocol": 1,
            "hooks": {
                "before_tool": {
                    "command": ["./dev.lulu/gate"],
                    "matcher": "ba\u{3164}sh",
                    "status_message": "Checking\u{2800}paths",
                },
            },
            "outside_sandbox": [{"server": "local", "why": "it needs\u{e0042} to"}],
            "secrets": [{"server": "local", "env": "KEY", "label": "A\u{61c} key"}],
        }),
    );
    let entry = fixture.entry(&Fx::config(), "alpha");
    assert_eq!(entry.description, "Keeps paths out");
    let server = &entry.server_rows[0];
    assert_eq!(server.starts, "${PLUGIN_ROOT}/bin/server --to=a\u{fffd}b");
    assert_eq!(server.outside.as_deref(), Some("it needs\u{fffd} to"));
    let hook = &entry.hooks[0];
    assert_eq!(hook.matcher.as_deref(), Some("ba\u{fffd}sh"));
    assert_eq!(
        hook.status_message.as_deref(),
        Some("Checking\u{fffd}paths")
    );
    assert_eq!(entry.secrets[0].secrets[0].label, "A\u{fffd} key");
}
