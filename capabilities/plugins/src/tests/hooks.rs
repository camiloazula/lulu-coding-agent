//! Hooks: inline and in their file, commands outside the folder, timeouts, the spec.

use super::*;

// ---------------------------------------------------------------------------
// Hooks
// ---------------------------------------------------------------------------

#[test]
fn hooks_declared_inline_load_as_hooks_declared_in_the_file() {
    let fixture = Fx::new();
    let dir = fixture.dir(Scope::Global, "inline");
    write(
        &dir,
        "plugin.json",
        &json!({"$schema": SCHEMA_ID, "name": "inline", "extensions": {"dev.lulu": {"hooks": {
        "protocol": 1,
        "hooks": {
            "before_tool": {"command": ["./dev.lulu/gate", "--strict"], "matcher": "mcp__jira__.*",
                           "timeout_ms": 250, "status_message": "Checking the call"},
            "session_end": {"command": ["cleanup"], "async": true},
            "before_finish": {"command": ["./f"], "mode": "server"}
        }}}}})
        .to_string(),
    );
    let found = fixture.discover();
    let plugin = loaded(&found, Scope::Global, "inline");
    // The one finding: the `mode: server` hook is listed as not supported.
    assert_eq!(plugin.findings.len(), 1, "{:?}", plugin.findings);
    assert_eq!(plugin.findings[0].rung, Rung::Skipped);
    assert!(plugin.findings[0].message.contains("not supported yet"));
    assert!(!plugin.gate_refusals.any());
    let gate = &plugin.hooks.entries[&HookPoint::BeforeTool];
    assert_eq!(gate.command, ["./dev.lulu/gate", "--strict"]);
    assert_eq!(gate.timeout, std::time::Duration::from_millis(250));
    assert!(gate.timeout_given);
    assert!(gate.asks_about("mcp__jira__search") && !gate.asks_about("bash"));
    assert_eq!(gate.status_message.as_deref(), Some("Checking the call"));
    let end = &plugin.hooks.entries[&HookPoint::SessionEnd];
    assert!(end.is_async && end.runs() && end.asks_about("anything"));
    // The default timeout is the hook point's.
    assert_eq!(end.timeout, HookPoint::SessionEnd.default_timeout());
    assert!(!end.timeout_given);
    // A `mode: server` hook loads and does not run.
    let server = &plugin.hooks.entries[&HookPoint::BeforeFinish];
    assert_eq!(server.mode, HookMode::Server);
    assert!(!server.runs());
    assert_eq!(plugin.hook_count(), 3);
}

#[test]
fn a_command_that_climbs_out_of_the_folder_loads_and_is_marked() {
    let value = json!({"protocol": 1, "hooks": {
        "before_turn": {"command": ["./../outside"]},
        "before_request": {"command": ["./a/../b"]},
        "after_turn": {"command": ["./a/../../c"]}
    }});
    let hooks = parse_hooks(&value).unwrap();
    assert!(hooks.refused.is_empty(), "{:?}", hooks.refused);
    assert!(hooks.entries[&HookPoint::BeforeTurn].command_outside_root);
    assert!(!hooks.entries[&HookPoint::BeforeRequest].command_outside_root);
    assert!(hooks.entries[&HookPoint::AfterTurn].command_outside_root);
    // Each one that climbs is noted for the row, and only those.
    let noted: Vec<HookPoint> = hooks.noted.iter().map(|note| note.point).collect();
    assert_eq!(noted, [HookPoint::BeforeTurn, HookPoint::AfterTurn]);
    assert!(hooks.noted[0].message.contains("leaves the plugin folder"));
}

#[test]
fn a_timeout_above_thirty_seconds_loads_as_thirty_and_the_row_says_so() {
    let fixture = Fx::new();
    let dir = fixture.dir(Scope::Global, "slow");
    write(&dir, "plugin.json", &manifest_text("slow"));
    write(
        &dir,
        "dev.lulu/hooks.json",
        &json!({"protocol": 1, "hooks": {
            "before_tool": {"command": ["./dev.lulu/gate"], "timeout_ms": 600_000},
            "after_turn": {"command": ["./dev.lulu/log"], "timeout_ms": 30_000},
            "before_turn": {"command": ["./../outside"]}
        }})
        .to_string(),
    );
    let found = fixture.discover();
    let plugin = loaded(&found, Scope::Global, "slow");
    let gate = &plugin.hooks.entries[&HookPoint::BeforeTool];
    assert_eq!(gate.timeout, MAX_TIMEOUT);
    assert!(gate.timeout_given);
    // Exactly the limit is not clamped, and not reported.
    assert_eq!(
        plugin.hooks.entries[&HookPoint::AfterTurn].timeout,
        MAX_TIMEOUT
    );
    // The gate still loads and runs: a clamp is not a refusal.
    assert!(!plugin.gate_refusals.any());
    let reported: Vec<&str> = plugin
        .findings_on(Rung::Reported)
        .filter(|finding| finding.component == Component::Hooks)
        .map(|finding| finding.message.as_str())
        .collect();
    assert_eq!(reported.len(), 2, "{reported:?}");
    assert!(reported
        .iter()
        .any(|message| message.starts_with("before_tool: ")
            && message.contains("600000")
            && message.contains("30000")));
    assert!(reported
        .iter()
        .any(|message| message.starts_with("before_turn: ")
            && message.contains("leaves the plugin folder")));
}

#[test]
fn the_hooks_declaration_is_judged_by_the_spec_page() {
    // (declaration, is it invalid whole?)
    let table = [
        (json!({"protocol": 1}), false),
        (json!({"protocol": 1, "hooks": {}}), false),
        (json!({"hooks": {}}), true),
        (json!({"protocol": "1", "hooks": {}}), true),
        (json!({"protocol": 1, "hooks": [], }), true),
        (json!({"protocol": 1, "hooks": {}, "extra": 1}), true),
        (
            json!({"protocol": 1, "hooks": {"before_tool_interactive": {"command": ["x"]}}}),
            true,
        ),
        (json!([1]), true),
    ];
    for (declaration, invalid) in table {
        assert_eq!(parse_hooks(&declaration).is_err(), invalid, "{declaration}");
    }
    // An entry that is not an object is refused, and does not stop its siblings.
    let hooks = parse_hooks(
        &json!({"protocol": 1, "hooks": {"before_turn": 3, "after_turn": {"command": ["x"]}}}),
    )
    .unwrap();
    assert_eq!(hooks.refused.len(), 1);
    assert!(hooks.entries.contains_key(&HookPoint::AfterTurn));
    // Every command shape the loader refuses, and the ones it takes.
    for (command, ok) in [
        (json!(["gate"]), true),
        (json!(["./dev.lulu/gate", "a b", "--x"]), true),
        (json!(["python3", "./dev.lulu/gate.py"]), true),
        (json!([]), false),
        (json!([""]), false),
        (json!(["./"]), false),
        (json!(["/usr/bin/gate"]), false),
        (json!(["dev.lulu/gate"]), false),
        (json!(["../gate"]), false),
        (json!([".."]), false),
        (json!(["a\\b"]), false),
        (json!(["gate\n"]), false),
        (json!([1]), false),
        (json!("gate"), false),
        (json!(null), false),
    ] {
        let hooks =
            parse_hooks(&json!({"protocol": 1, "hooks": {"after_turn": {"command": command}}}))
                .unwrap();
        assert_eq!(
            hooks.entries.contains_key(&HookPoint::AfterTurn),
            ok,
            "{command}"
        );
        assert_eq!(hooks.refused.is_empty(), ok, "{command}");
    }
    // Timeout zero is not a timeout; async on every point.
    let hooks = parse_hooks(
        &json!({"protocol": 1, "hooks": {"after_turn": {"command": ["x"], "timeout_ms": 0}}}),
    )
    .unwrap();
    assert_eq!(hooks.refused.len(), 1);
    for point in HookPoint::ALL {
        let hooks = parse_hooks(
            &json!({"protocol": 1, "hooks": {point.as_str(): {"command": ["x"], "async": true}}}),
        )
        .unwrap();
        assert_eq!(
            hooks.entries.contains_key(&point),
            point.allows_async(),
            "{point:?}"
        );
        let hooks = parse_hooks(
            &json!({"protocol": 1, "hooks": {point.as_str(): {"command": ["x"], "matcher": "a"}}}),
        )
        .unwrap();
        assert_eq!(
            hooks.entries.contains_key(&point),
            point.is_tool_hook(),
            "{point:?}"
        );
    }
}
