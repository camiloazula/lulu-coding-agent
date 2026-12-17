//! The failure ladder: one fixture a rung, the valid siblings loaded, the gates denied.

use super::*;

mod cases;
use cases::{cases, Case, Expect};

// ---------------------------------------------------------------------------
// The failure ladder: one fixture per rung, the valid siblings loaded.
// ---------------------------------------------------------------------------

#[test]
fn every_rung_of_the_failure_ladder_loads_the_valid_siblings() {
    for case in cases() {
        let fixture = Fx::new();
        fixture.full_plugin(Scope::Global, "sibling");
        let dir = fixture.full_plugin(Scope::Global, "subject");
        (case.mutate)(&dir);
        let found = fixture.discover();

        // The sibling plugin is untouched by whatever the subject did.
        let sibling = loaded(&found, Scope::Global, "sibling");
        assert!(
            sibling.findings.is_empty(),
            "{}: {:?}",
            case.label,
            sibling.findings
        );
        assert!(
            sibling.skills_dir.is_some() && sibling.mcp_file.is_some() && sibling.hook_count() == 2,
            "{}: the sibling plugin did not load whole",
            case.label
        );

        match case.expect {
            Expect::Rejected(text) => {
                let reason = rejection(&found, Scope::Global, "subject");
                assert!(reason.contains(text), "{}: {reason}", case.label);
            }
            Expect::Finding(rung, component, text) => {
                let plugin = loaded(&found, Scope::Global, "subject");
                let hits: Vec<_> = plugin
                    .findings
                    .iter()
                    .filter(|finding| {
                        finding.rung == rung
                            && finding.component == component
                            && finding.message.contains(text)
                    })
                    .collect();
                assert_eq!(hits.len(), 1, "{}: {:?}", case.label, plugin.findings);
                assert_siblings(&case, plugin);
            }
            Expect::Clean => {
                let plugin = loaded(&found, Scope::Global, "subject");
                assert!(
                    plugin.findings.is_empty(),
                    "{}: {:?}",
                    case.label,
                    plugin.findings
                );
                assert_siblings(&case, plugin);
            }
        }
    }
}

/// Every part of the plugin the case does not break is still there.
fn assert_siblings(case: &Case, plugin: &Plugin) {
    let label = case.label;
    assert_eq!(
        plugin.skills_dir.is_some(),
        case.keeps.skills,
        "{label}: skills"
    );
    assert_eq!(plugin.mcp_file.is_some(), case.keeps.mcp, "{label}: mcp");
    assert_eq!(
        plugin.hooks.entries.contains_key(&HookPoint::BeforeTool),
        case.keeps.gate,
        "{label}: before_tool"
    );
    assert_eq!(
        plugin.hooks.entries.contains_key(&HookPoint::AfterTurn),
        case.keeps.log,
        "{label}: after_turn"
    );
}

#[test]
fn a_refused_gate_denies_its_phase_and_no_other() {
    let fixture = Fx::new();
    let dir = fixture.full_plugin(Scope::Global, "subject");
    write(
        &dir,
        "dev.lulu/hooks.json",
        &format!(
            r#"{{"protocol":1,"hooks":{{"before_tool":{{"command":["./g"],"matcher":"(x"}},"before_tool_egress":{GATE},"after_turn":{LOG}}}}}"#
        ),
    );
    let found = fixture.discover();
    let plugin = loaded(&found, Scope::Global, "subject");
    let reason = plugin
        .gate_refusal(HookPoint::BeforeTool)
        .expect("before_tool is refused");
    assert!(
        reason.contains("subject") && reason.contains("matcher"),
        "{reason}"
    );
    assert!(reason.contains("denies every call"), "{reason}");
    assert_eq!(plugin.gate_refusal(HookPoint::BeforeToolEgress), None);
    assert_eq!(plugin.gate_refusal(HookPoint::AfterTool), None);
    assert!(plugin
        .hooks
        .entries
        .contains_key(&HookPoint::BeforeToolEgress));
    assert!(plugin.hooks.entries.contains_key(&HookPoint::AfterTurn));
    assert!(!plugin.hooks.entries.contains_key(&HookPoint::BeforeTool));
}

#[test]
fn a_refused_hooks_file_denies_both_gate_phases() {
    let fixture = Fx::new();
    let dir = fixture.full_plugin(Scope::Global, "subject");
    write(&dir, "dev.lulu/hooks.json", "garbage");
    let found = fixture.discover();
    let plugin = loaded(&found, Scope::Global, "subject");
    for phase in [HookPoint::BeforeTool, HookPoint::BeforeToolEgress] {
        let reason = plugin.gate_refusal(phase).expect("both phases are refused");
        assert!(
            reason.contains("subject") && reason.contains("hooks declaration"),
            "{reason}"
        );
    }
    assert_eq!(plugin.hook_count(), 0);
}

#[test]
fn a_refused_inline_declaration_denies_both_gate_phases() {
    let fixture = Fx::new();
    let dir = fixture.dir(Scope::Global, "subject");
    write(
        &dir,
        "plugin.json",
        &json!({"$schema": SCHEMA_ID, "name": "subject", "extensions": {
            "dev.lulu": {"hooks": {"protocol": 9, "hooks": {}}}}})
        .to_string(),
    );
    let found = fixture.discover();
    let plugin = loaded(&found, Scope::Global, "subject");
    assert!(
        plugin.gate_refusals.before_tool.is_some()
            && plugin.gate_refusals.before_tool_egress.is_some()
    );
    assert_eq!(plugin.findings_on(Rung::TypeInvalid).count(), 1);
}
