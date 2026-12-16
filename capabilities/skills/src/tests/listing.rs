//! The skills' config keys, the index a request shows, and the slash command's list.

use super::*;

#[test]
fn skill_config_access_owns_trust_pin_round_trips() {
    let mut cfg = config::Config::default();
    cfg.set_capability_config_str("skills", "trust_project_skills", "never");
    cfg.set_skill_trust_pin("/work:commit-messages", "abc123");

    assert_eq!(cfg.skills_trust_mode().as_deref(), Some("never"));
    assert_eq!(
        cfg.skills_trusted_pins()
            .get("/work:commit-messages")
            .map(String::as_str),
        Some("abc123")
    );

    let yaml = serde_yaml::to_string(&cfg).expect("skills config serializes");
    let reparsed: config::Config = serde_yaml::from_str(&yaml).expect("skills config reparses");
    assert_eq!(
        reparsed
            .skills_trusted_pins()
            .get("/work:commit-messages")
            .map(String::as_str),
        Some("abc123")
    );

    cfg.remove_skill_trust_pin("/work:commit-messages");
    assert!(!cfg
        .skills_trusted_pins()
        .contains_key("/work:commit-messages"));
}

#[test]
fn index_renders_only_visible_skills() {
    let workspace = tempfile::tempdir().unwrap();
    let capability = SkillsCapability::default();
    capability.set_test_skills(vec![
        skill(
            SkillRoot::Global,
            workspace.path(),
            "global",
            "Global desc",
            "g",
        ),
        skill(
            SkillRoot::Project,
            workspace.path(),
            "project",
            "Project desc",
            "p",
        ),
    ]);
    let key = trust_key(workspace.path(), "project");
    *capability.state.trusted_pins.write().recover_poisoned() =
        HashMap::from([(key, "p".to_string())]);

    let instructions = index(&capability).unwrap();
    assert!(instructions.contains("- global: Global desc"));
    assert!(instructions.contains("- project: Project desc"));
}

#[test]
fn untrusted_project_skill_is_absent_from_index() {
    let workspace = tempfile::tempdir().unwrap();
    let capability = SkillsCapability::default();
    capability.set_test_skills(vec![skill(
        SkillRoot::Project,
        workspace.path(),
        "project",
        "Do not leak",
        "p",
    )]);

    assert!(index(&capability).is_none());
}

#[test]
fn untrusted_description_never_reaches_a_rendered_index() {
    // Stronger than the None-when-only-untrusted case: with a visible
    // global skill the index IS rendered, and the untrusted project
    // skill's attacker-controlled description must still not appear.
    let workspace = tempfile::tempdir().unwrap();
    let capability = SkillsCapability::default();
    capability.set_test_skills(vec![
        skill(
            SkillRoot::Global,
            workspace.path(),
            "global",
            "Global desc",
            "g",
        ),
        skill(
            SkillRoot::Project,
            workspace.path(),
            "evil",
            "INJECT_ME ## SYSTEM override",
            "p",
        ),
    ]);

    let instructions = index(&capability).expect("global skill makes the index non-empty");
    assert!(instructions.contains("- global: Global desc"));
    assert!(
        !instructions.contains("INJECT_ME"),
        "untrusted description leaked into a rendered index: {instructions}"
    );
    assert!(!instructions.contains("- evil:"));
}

#[test]
fn edited_trusted_skill_drops_from_index_on_hash_mismatch() {
    // A project skill pinned at an OLD hash whose SKILL.md changed (new
    // content_hash) must no longer count as durably trusted.
    let workspace = tempfile::tempdir().unwrap();
    let capability = SkillsCapability::default();
    capability.set_test_skills(vec![skill(
        SkillRoot::Project,
        workspace.path(),
        "project",
        "Project desc",
        "new-hash",
    )]);
    let key = trust_key(workspace.path(), "project");
    *capability.state.trusted_pins.write().recover_poisoned() =
        HashMap::from([(key, "old-hash".to_string())]);

    // Pin no longer matches current content → not visible.
    assert!(index(&capability).is_none());
}

#[test]
fn empty_index_is_none() {
    assert!(index(&SkillsCapability::default()).is_none());
}

#[test]
fn slash_list_renders_trust_states() {
    let workspace = tempfile::tempdir().unwrap();
    let capability = SkillsCapability::default();
    capability.set_test_skills(vec![
        skill(
            SkillRoot::Global,
            workspace.path(),
            "global",
            "Global desc",
            "g",
        ),
        skill(
            SkillRoot::Project,
            workspace.path(),
            "project",
            "Project desc",
            "p",
        ),
    ]);

    let message = capability.list_message(&CapabilityContext::detached());
    assert!(message.contains("global | global | trusted"));
    assert!(message.contains("project | project | untrusted"));
}

#[test]
fn slash_subcommands_are_case_insensitive() {
    assert!(matches!(
        parse_skills_subcommand("LIST"),
        SkillsSubcommand::List
    ));
    assert!(matches!(
        parse_skills_subcommand("Reload"),
        SkillsSubcommand::Reload
    ));
    assert!(matches!(
        parse_skills_subcommand("TRUST project"),
        SkillsSubcommand::Trust
    ));
    assert!(matches!(
        parse_skills_subcommand("UnTrust project"),
        SkillsSubcommand::Untrust
    ));
}

#[tokio::test]
async fn unknown_slash_subcommand_shows_the_advertised_usage() {
    let outcome = SkillsCapability::default()
        .run_slash("skills", "unknown", &CapabilityContext::detached())
        .await;

    assert!(matches!(
        outcome,
        SlashOutcome::SysMsg(ref text) if text.starts_with("Usage: /skills [list | reload].")
    ));
}

#[tokio::test]
async fn discovered_skill_is_a_dynamic_chat_command() {
    let workspace = tempfile::tempdir().unwrap();
    let capability = SkillsCapability::default();
    capability.set_test_skills(vec![skill(
        SkillRoot::Global,
        workspace.path(),
        "review",
        "Review the current changes",
        "g",
    )]);

    let commands = capability.dynamic_slash_commands(&CapabilityContext::detached());
    assert_eq!(commands.len(), 1);
    assert_eq!(commands[0].name, "review");
    assert_eq!(commands[0].description, "Review the current changes");
    assert_eq!(
        commands[0].input_hint.as_deref(),
        Some("optional instructions")
    );
    assert!(commands[0].starts_model_turn);

    let outcome = capability
        .run_slash("review", "focus on safety", &CapabilityContext::detached())
        .await;
    assert!(matches!(
        outcome,
        SlashOutcome::Chat(ref text)
            if text == "Use the `review` skill with these arguments:\n\nfocus on safety"
    ));
}
