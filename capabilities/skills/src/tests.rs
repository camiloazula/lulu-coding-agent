use std::path::Path;
use std::sync::Arc;

use async_trait::async_trait;
use capabilities_core::RecoverPoisonedLock;
use capabilities_core::{
    Capability, CapabilityContext, RequestHooks, SlashCommands, SlashOutcome, TurnHooks,
};
use model::{ApprovalDecision, ApprovalProvider, Decision, RiskFinding};
use serde_json::Value;

use crate::policy::TrustMode;
use crate::presentation::{parse_skills_subcommand, SkillsSubcommand};
use crate::use_skill::UseSkillArgs;
use crate::{trust_key, Skill, SkillRoot, SkillsCapability, SkillsConfigExt, MAX_SKILL_BODY_BYTES};
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};

/// The Skills index a session that chose no profile gets.
fn index(cap: &SkillsCapability) -> Option<String> {
    crate::presentation::index(cap, &CapabilityContext::detached())
}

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

fn skill(root: SkillRoot, workspace: &Path, name: &str, description: &str, hash: &str) -> Skill {
    let dir = match root {
        SkillRoot::Global => workspace.join(name),
        SkillRoot::Project => workspace.join(".agents/skills").join(name),
    };
    Skill {
        name: name.to_string(),
        description: description.to_string(),
        body: "Body".to_string(),
        body_truncated: false,
        dir,
        root,
        folder: crate::skill::Folder::Convention,
        workspace: (root == SkillRoot::Project).then(|| workspace.to_path_buf()),
        content_hash: hash.to_string(),
    }
}

#[test]
fn index_renders_only_visible_skills() {
    let workspace = tempfile::tempdir().unwrap();
    let cap = SkillsCapability::default();
    cap.set_test_skills(vec![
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
    *cap.state.trusted_pins.write().recover_poisoned() = HashMap::from([(key, "p".to_string())]);

    let instructions = index(&cap).unwrap();
    assert!(instructions.contains("- global: Global desc"));
    assert!(instructions.contains("- project: Project desc"));
}

#[test]
fn untrusted_project_skill_is_absent_from_index() {
    let workspace = tempfile::tempdir().unwrap();
    let cap = SkillsCapability::default();
    cap.set_test_skills(vec![skill(
        SkillRoot::Project,
        workspace.path(),
        "project",
        "Do not leak",
        "p",
    )]);

    assert!(index(&cap).is_none());
}

#[test]
fn untrusted_description_never_reaches_a_rendered_index() {
    // Stronger than the None-when-only-untrusted case: with a visible
    // global skill the index IS rendered, and the untrusted project
    // skill's attacker-controlled description must still not appear.
    let workspace = tempfile::tempdir().unwrap();
    let cap = SkillsCapability::default();
    cap.set_test_skills(vec![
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

    let instructions = index(&cap).expect("global skill makes the index non-empty");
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
    let cap = SkillsCapability::default();
    cap.set_test_skills(vec![skill(
        SkillRoot::Project,
        workspace.path(),
        "project",
        "Project desc",
        "new-hash",
    )]);
    let key = trust_key(workspace.path(), "project");
    *cap.state.trusted_pins.write().recover_poisoned() =
        HashMap::from([(key, "old-hash".to_string())]);

    // Pin no longer matches current content → not visible.
    assert!(index(&cap).is_none());
}

#[test]
fn empty_index_is_none() {
    assert!(index(&SkillsCapability::default()).is_none());
}

#[test]
fn slash_list_renders_trust_states() {
    let workspace = tempfile::tempdir().unwrap();
    let cap = SkillsCapability::default();
    cap.set_test_skills(vec![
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

    let msg = cap.list_message(&CapabilityContext::detached());
    assert!(msg.contains("global | global | trusted"));
    assert!(msg.contains("project | project | untrusted"));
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
        .handle_slash("skills", "unknown", &CapabilityContext::detached())
        .await;

    assert!(matches!(
        outcome,
        SlashOutcome::SysMsg(ref text) if text.starts_with("Usage: /skills [list | reload].")
    ));
}

#[tokio::test]
async fn discovered_skill_is_a_dynamic_chat_command() {
    let workspace = tempfile::tempdir().unwrap();
    let cap = SkillsCapability::default();
    cap.set_test_skills(vec![skill(
        SkillRoot::Global,
        workspace.path(),
        "review",
        "Review the current changes",
        "g",
    )]);

    let commands = cap.dynamic_slash_commands(&CapabilityContext::detached());
    assert_eq!(commands.len(), 1);
    assert_eq!(commands[0].name, "review");
    assert_eq!(commands[0].description, "Review the current changes");
    assert_eq!(
        commands[0].input_hint.as_deref(),
        Some("optional instructions")
    );
    assert!(commands[0].starts_model_turn);

    let outcome = cap
        .handle_slash("review", "focus on safety", &CapabilityContext::detached())
        .await;
    assert!(matches!(
        outcome,
        SlashOutcome::Chat(ref text)
            if text == "Use the `review` skill with these arguments:\n\nfocus on safety"
    ));
}

struct CountingApproval {
    calls: Arc<AtomicUsize>,
    decision: ApprovalDecision,
}

#[async_trait]
impl ApprovalProvider for CountingApproval {
    async fn approve(
        &self,
        _tool_name: &str,
        _args: &Value,
        _call_id: &str,
        _risks: &[RiskFinding],
    ) -> ApprovalDecision {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.decision.clone()
    }
}

fn ctx_with_approval(approval: Arc<dyn ApprovalProvider>) -> CapabilityContext {
    let mut ctx = CapabilityContext::detached();
    ctx.run.approval = approval;
    ctx
}

#[tokio::test]
async fn use_skill_loads_body() {
    let workspace = tempfile::tempdir().unwrap();
    let cap = SkillsCapability::default();
    cap.set_test_skills(vec![skill(
        SkillRoot::Global,
        workspace.path(),
        "global",
        "Global desc",
        "g",
    )]);

    let response = cap
        .use_skill(
            CapabilityContext::detached(),
            UseSkillArgs {
                name: "global".to_string(),
                file: None,
            },
        )
        .await
        .unwrap();
    assert!(response.data.unwrap().content.contains("Skill: global"));
}

#[tokio::test]
async fn published_tool_observes_reloaded_skill_inventory() {
    let workspace = tempfile::tempdir().unwrap();
    let cap = SkillsCapability::default();
    cap.set_test_skills(vec![skill(
        SkillRoot::Global,
        workspace.path(),
        "old",
        "Old skill",
        "old-hash",
    )]);
    let tool = cap.tools().into_iter().next().expect("use_skill tool");

    // The macro-generated handler captures a clone of the capability. That
    // clone must share live state with the registered capability so a reload
    // is visible without rebuilding the complete agent tool table.
    cap.set_test_skills(vec![skill(
        SkillRoot::Global,
        workspace.path(),
        "new",
        "New skill",
        "new-hash",
    )]);

    let result = (tool.handler)(
        CapabilityContext::detached(),
        serde_json::json!({ "name": "new", "file": null }),
    )
    .await
    .expect("reloaded skill should be available through the existing tool");
    assert!(result.contains("Skill: new"), "result={result}");

    let error = (tool.handler)(
        CapabilityContext::detached(),
        serde_json::json!({ "name": "old", "file": null }),
    )
    .await
    .expect_err("removed skill must no longer be visible");
    assert_eq!(error, "There is no skill named `old`. The skills are: new.");
}

#[tokio::test]
async fn unknown_skill_lists_valid_names() {
    let workspace = tempfile::tempdir().unwrap();
    let cap = SkillsCapability::default();
    cap.set_test_skills(vec![skill(
        SkillRoot::Global,
        workspace.path(),
        "global",
        "Global desc",
        "g",
    )]);

    let error = cap
        .use_skill(
            CapabilityContext::detached(),
            UseSkillArgs {
                name: "missing".to_string(),
                file: None,
            },
        )
        .await
        .unwrap_err();
    assert_eq!(
        error,
        "There is no skill named `missing`. The skills are: global."
    );
}

/// Each refusal the model reads is one text, and fits what a result may say
/// for the longest name a skill can have.
#[tokio::test]
async fn the_refusals_the_model_reads_are_pinned_and_bounded() {
    let workspace = tempfile::tempdir().unwrap();
    let name = "n".repeat(64);
    let unknown = "u".repeat(64);
    let cap = SkillsCapability::default();
    cap.set_test_skills(vec![
        skill(SkillRoot::Global, workspace.path(), "a", "A desc", "a"),
        skill(SkillRoot::Global, workspace.path(), "b", "B desc", "b"),
    ]);
    let ask = |cap: &SkillsCapability, ctx: CapabilityContext, name: &str| {
        let cap = cap.clone();
        let args = UseSkillArgs {
            name: name.to_string(),
            file: None,
        };
        async move { cap.use_skill(ctx, args).await.unwrap_err() }
    };
    let bounded = |text: &str| {
        assert!(
            text.len() <= capabilities_core::MAX_ERROR_BYTES,
            "{} bytes: {text}",
            text.len()
        );
    };

    let said = ask(&cap, CapabilityContext::detached(), &unknown).await;
    assert_eq!(
        said,
        format!("There is no skill named `{unknown}`. The skills are: a, b.")
    );
    bounded(&said);

    let none = SkillsCapability::default();
    let said = ask(&none, CapabilityContext::detached(), &unknown).await;
    assert_eq!(
        said,
        format!(
            "There is no skill named `{unknown}`, and no other skill either. Do the task without one."
        )
    );
    bounded(&said);

    // A skill that is off: the model is told what to do, the person typing
    // `/name` keeps `off_words`.
    cap.set_test_skills(vec![skill(
        SkillRoot::Global,
        workspace.path(),
        &name,
        "Off desc",
        "o",
    )]);
    let mut cfg = config::Config::default();
    cfg.set_skill_on(
        &crate::switch_key(&cap.state.skills_of(config::DEFAULT_PROFILE)[0]),
        false,
    );
    *cap.state.off.write().recover_poisoned() = cfg.skills_off();
    let said = ask(&cap, CapabilityContext::detached(), &name).await;
    assert_eq!(
        said,
        format!(
            "The `{name}` skill is switched off, so it did not load. Do the task without it, and say in your answer that the skill is off."
        )
    );
    bounded(&said);
    let SlashOutcome::SysMsg(person) = cap
        .handle_slash(&name, "", &CapabilityContext::detached())
        .await
    else {
        panic!("an off skill's command is answered, not run");
    };
    assert_eq!(
        person,
        format!("Skill {name} is off; turn it on in /skills.")
    );

    // A project skill the user has not trusted.
    cap.set_test_skills(vec![skill(
        SkillRoot::Project,
        workspace.path(),
        &name,
        "Project desc",
        "p",
    )]);
    *cap.state.off.write().recover_poisoned() = std::collections::HashSet::default();
    *cap.state.trust_mode.write().recover_poisoned() = TrustMode::Never;
    let said = ask(&cap, CapabilityContext::detached(), &name).await;
    assert_eq!(
        said,
        format!(
            "The project skill `{name}` is not trusted by the user, so it did not load. Do the task without it, and say in your answer that the user can trust it in /skills."
        )
    );
    bounded(&said);

    // A channel that can only defer.
    *cap.state.trust_mode.write().recover_poisoned() = TrustMode::Prompt;
    let ctx = ctx_with_approval(Arc::new(CountingApproval {
        calls: Arc::new(AtomicUsize::new(0)),
        decision: ApprovalDecision::Defer,
    }));
    let said = ask(&cap, ctx, &name).await;
    assert_eq!(
        said,
        format!(
            "The project skill `{name}` needs the user's approval and this run has nobody to ask, so it did not load. Do the task without it, and say in your answer what you could not do."
        )
    );
    bounded(&said);
}

#[tokio::test]
async fn use_skill_loads_support_file() {
    let workspace = tempfile::tempdir().unwrap();
    let skill_dir = workspace.path().join("global");
    std::fs::create_dir_all(skill_dir.join("scripts")).unwrap();
    std::fs::write(skill_dir.join("scripts/x.py"), "print('ok')\n").unwrap();
    let cap = SkillsCapability::default();
    cap.set_test_skills(vec![Skill {
        name: "global".to_string(),
        description: "Global desc".to_string(),
        body: "Body".to_string(),
        body_truncated: false,
        dir: skill_dir,
        root: SkillRoot::Global,
        folder: crate::skill::Folder::Convention,
        workspace: None,
        content_hash: "g".to_string(),
    }]);

    let response = cap
        .use_skill(
            CapabilityContext::detached(),
            UseSkillArgs {
                name: "global".to_string(),
                file: Some("scripts/x.py".to_string()),
            },
        )
        .await
        .unwrap();
    assert_eq!(response.data.unwrap().content, "print('ok')\n");
}

#[tokio::test]
async fn support_file_escape_is_rejected() {
    let workspace = tempfile::tempdir().unwrap();
    let skill_dir = workspace.path().join("global");
    std::fs::create_dir_all(&skill_dir).unwrap();
    let cap = SkillsCapability::default();
    cap.set_test_skills(vec![Skill {
        name: "global".to_string(),
        description: "Global desc".to_string(),
        body: "Body".to_string(),
        body_truncated: false,
        dir: skill_dir,
        root: SkillRoot::Global,
        folder: crate::skill::Folder::Convention,
        workspace: None,
        content_hash: "g".to_string(),
    }]);

    let error = cap
        .use_skill(
            CapabilityContext::detached(),
            UseSkillArgs {
                name: "global".to_string(),
                file: Some("../../secret".to_string()),
            },
        )
        .await
        .unwrap_err();
    assert!(error.contains("workspace path must use normal relative components"));
}

#[tokio::test]
async fn project_skill_never_mode_denies() {
    let workspace = tempfile::tempdir().unwrap();
    let cap = SkillsCapability::default();
    cap.set_test_skills(vec![skill(
        SkillRoot::Project,
        workspace.path(),
        "project",
        "Project desc",
        "p",
    )]);
    *cap.state.trust_mode.write().recover_poisoned() = TrustMode::Never;

    let error = cap
        .use_skill(
            CapabilityContext::detached(),
            UseSkillArgs {
                name: "project".to_string(),
                file: None,
            },
        )
        .await
        .unwrap_err();
    assert!(
        error.contains("is not trusted by the user") && error.contains("trust it in /skills"),
        "{error}"
    );
}

#[tokio::test]
async fn session_grant_short_circuits_second_approval() {
    let workspace = tempfile::tempdir().unwrap();
    let cap = SkillsCapability::default();
    cap.set_test_skills(vec![skill(
        SkillRoot::Project,
        workspace.path(),
        "project",
        "Project desc",
        "p",
    )]);
    let calls = Arc::new(AtomicUsize::new(0));
    let ctx = ctx_with_approval(Arc::new(CountingApproval {
        calls: calls.clone(),
        decision: ApprovalDecision::AllowForSession,
    }));

    for _ in 0..2 {
        cap.use_skill(
            ctx.clone(),
            UseSkillArgs {
                name: "project".to_string(),
                file: None,
            },
        )
        .await
        .unwrap();
    }
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    let project = cap.lookup_skill(&ctx, "project").unwrap();
    assert_eq!(
        cap.trust_state(&ctx, &project),
        crate::SkillTrustState::Session
    );
}

/// `Allow once` trusts the one call: the next use asks again, and the skill
/// is not trusted for the session.
#[tokio::test]
async fn allowing_a_skill_once_asks_again_on_its_next_use() {
    let workspace = tempfile::tempdir().unwrap();
    let cap = SkillsCapability::default();
    cap.set_test_skills(vec![skill(
        SkillRoot::Project,
        workspace.path(),
        "project",
        "Project desc",
        "p",
    )]);
    let calls = Arc::new(AtomicUsize::new(0));
    let ctx = ctx_with_approval(Arc::new(CountingApproval {
        calls: calls.clone(),
        decision: ApprovalDecision::Allow,
    }));

    for _ in 0..2 {
        cap.use_skill(
            ctx.clone(),
            UseSkillArgs {
                name: "project".to_string(),
                file: None,
            },
        )
        .await
        .unwrap();
    }
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    let project = cap.lookup_skill(&ctx, "project").unwrap();
    assert_eq!(
        cap.trust_state(&ctx, &project),
        crate::SkillTrustState::Untrusted
    );
}

#[tokio::test]
async fn session_grant_is_bound_to_current_hash() {
    struct AllowOnceThenDeny {
        calls: Arc<AtomicUsize>,
    }

    #[async_trait]
    impl ApprovalProvider for AllowOnceThenDeny {
        async fn approve(
            &self,
            _tool_name: &str,
            _args: &Value,
            _call_id: &str,
            _risks: &[RiskFinding],
        ) -> ApprovalDecision {
            if self.calls.fetch_add(1, Ordering::SeqCst) == 0 {
                ApprovalDecision::AllowForSession
            } else {
                ApprovalDecision::Deny("changed".to_string())
            }
        }
    }

    let workspace = tempfile::tempdir().unwrap();
    let cap = SkillsCapability::default();
    cap.set_test_skills(vec![skill(
        SkillRoot::Project,
        workspace.path(),
        "project",
        "Project desc",
        "old-hash",
    )]);
    let calls = Arc::new(AtomicUsize::new(0));
    let ctx = ctx_with_approval(Arc::new(AllowOnceThenDeny {
        calls: calls.clone(),
    }));

    cap.use_skill(
        ctx.clone(),
        UseSkillArgs {
            name: "project".to_string(),
            file: None,
        },
    )
    .await
    .unwrap();

    cap.set_test_skills(vec![skill(
        SkillRoot::Project,
        workspace.path(),
        "project",
        "Project desc",
        "new-hash",
    )]);
    let error = cap
        .use_skill(
            ctx,
            UseSkillArgs {
                name: "project".to_string(),
                file: None,
            },
        )
        .await
        .unwrap_err();

    assert_eq!(error, "changed");
    assert_eq!(calls.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn stale_pin_re_prompts_and_denies() {
    // The core trust-renewal promise: a project skill whose SKILL.md was
    // edited after pinning (current hash != pinned hash) must re-prompt,
    // not ride the old pin. With a Deny provider, use_skill is refused.
    let workspace = tempfile::tempdir().unwrap();
    let cap = SkillsCapability::default();
    cap.set_test_skills(vec![skill(
        SkillRoot::Project,
        workspace.path(),
        "project",
        "Project desc",
        "current-hash",
    )]);
    let key = trust_key(workspace.path(), "project");
    *cap.state.trusted_pins.write().recover_poisoned() =
        HashMap::from([(key, "stale-hash".to_string())]);
    let calls = Arc::new(AtomicUsize::new(0));
    let ctx = ctx_with_approval(Arc::new(CountingApproval {
        calls: calls.clone(),
        decision: ApprovalDecision::Deny("nope".to_string()),
    }));

    let error = cap
        .use_skill(
            ctx,
            UseSkillArgs {
                name: "project".to_string(),
                file: None,
            },
        )
        .await
        .unwrap_err();
    assert_eq!(error, "nope");
    assert_eq!(
        calls.load(Ordering::SeqCst),
        1,
        "a stale pin must trigger a fresh approval prompt"
    );
}

#[tokio::test]
async fn an_untrusted_skill_is_refused_when_the_channel_can_only_defer() {
    // A tool handler cannot end the run to wait for a decision: a deferring
    // channel (the default with no interactive frontend) is a refusal.
    let workspace = tempfile::tempdir().unwrap();
    let cap = SkillsCapability::default();
    cap.set_test_skills(vec![skill(
        SkillRoot::Project,
        workspace.path(),
        "project",
        "Project desc",
        "current-hash",
    )]);
    let calls = Arc::new(AtomicUsize::new(0));
    let ctx = ctx_with_approval(Arc::new(CountingApproval {
        calls: calls.clone(),
        decision: ApprovalDecision::Defer,
    }));

    let error = cap
        .use_skill(
            ctx,
            UseSkillArgs {
                name: "project".to_string(),
                file: None,
            },
        )
        .await
        .unwrap_err();
    assert!(
        error.contains("needs the user's approval") && error.contains("nobody to ask"),
        "{error}"
    );
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn a_caller_decision_for_the_call_answers_the_trust_check() {
    // In a resumed run the caller has already answered this `use_skill`
    // call: an approval satisfies the trust check and a deny refuses it,
    // without asking a channel that could only defer.
    let workspace = tempfile::tempdir().unwrap();
    let cap = SkillsCapability::default();
    cap.set_test_skills(vec![skill(
        SkillRoot::Project,
        workspace.path(),
        "project",
        "Project desc",
        "current-hash",
    )]);
    let calls = Arc::new(AtomicUsize::new(0));
    let args = || UseSkillArgs {
        name: "project".to_string(),
        file: None,
    };
    let ctx_deciding = |decision: Decision| {
        let mut ctx = ctx_with_approval(Arc::new(CountingApproval {
            calls: calls.clone(),
            decision: ApprovalDecision::Defer,
        }));
        ctx.call.decision = Some(decision);
        ctx
    };

    let error = cap
        .use_skill(
            ctx_deciding(Decision::Deny {
                reason: "not this skill".to_string(),
            }),
            args(),
        )
        .await
        .unwrap_err();
    assert_eq!(error, "not this skill");

    cap.use_skill(
        ctx_deciding(Decision::ApproveWith {
            args: serde_json::json!({"name": "project"}),
        }),
        args(),
    )
    .await
    .expect("an approval answers the trust check");
    cap.use_skill(ctx_deciding(Decision::Approve), args())
        .await
        .expect("an approval answers the trust check");

    assert_eq!(calls.load(Ordering::SeqCst), 0, "no channel is asked");
}

#[tokio::test]
async fn oversized_non_utf8_support_file_is_rejected_not_mangled() {
    // A >64KiB file whose bytes are invalid UTF-8 throughout must be
    // rejected, not silently reduced to a tiny valid prefix.
    let workspace = tempfile::tempdir().unwrap();
    let skill_dir = workspace.path().join("global");
    std::fs::create_dir_all(&skill_dir).unwrap();
    std::fs::write(
        skill_dir.join("blob.bin"),
        vec![0xffu8; MAX_SKILL_BODY_BYTES + 4096],
    )
    .unwrap();
    let cap = SkillsCapability::default();
    cap.set_test_skills(vec![Skill {
        name: "global".to_string(),
        description: "Global desc".to_string(),
        body: "Body".to_string(),
        body_truncated: false,
        dir: skill_dir,
        root: SkillRoot::Global,
        folder: crate::skill::Folder::Convention,
        workspace: None,
        content_hash: "g".to_string(),
    }]);

    let error = cap
        .use_skill(
            CapabilityContext::detached(),
            UseSkillArgs {
                name: "global".to_string(),
                file: Some("blob.bin".to_string()),
            },
        )
        .await
        .unwrap_err();
    assert!(
        error.contains("not valid UTF-8"),
        "expected UTF-8 rejection, got: {error}"
    );
}

/// A context for a session that chose `profile`.
fn session_with_profile(profile: config::Profile) -> CapabilityContext {
    let ctx = CapabilityContext::detached();
    capabilities_core::profile_setting(config::DEFAULT_PROFILE)
        .set(&ctx.session.state, profile.as_str())
        .expect("every profile is a value of the setting");
    ctx
}

/// Two sessions with different profiles each get their own profile's skills:
/// the index, the chat commands, the listing and `use_skill` all follow the
/// session, and a session that chose none reads the configured default.
#[tokio::test]
async fn each_session_reads_its_own_profiles_skills() {
    let workspace = tempfile::tempdir().unwrap();
    let cap = SkillsCapability::default();
    let global = |name: &str| skill(SkillRoot::Global, workspace.path(), name, name, name);
    cap.set_test_skills_for(config::Profile::Agents, vec![global("agents-only")]);
    cap.set_test_skills_for(config::Profile::Claude, vec![global("claude-only")]);
    let agents = session_with_profile(config::Profile::Agents);
    let claude = session_with_profile(config::Profile::Claude);

    for (ctx, own, other) in [
        (&agents, "agents-only", "claude-only"),
        (&claude, "claude-only", "agents-only"),
    ] {
        let index = crate::presentation::index(&cap, ctx).expect("a visible skill");
        assert!(index.contains(&format!("- {own}:")), "{index}");
        assert!(!index.contains(other), "{index}");
        let commands: Vec<String> = cap
            .dynamic_slash_commands(ctx)
            .into_iter()
            .map(|command| command.name)
            .collect();
        assert_eq!(commands, [own]);
        assert!(cap.list_message(ctx).contains(own));
        let args = |name: &str| UseSkillArgs {
            name: name.to_string(),
            file: None,
        };
        assert!(cap.use_skill(ctx.clone(), args(own)).await.is_ok());
        let error = cap.use_skill(ctx.clone(), args(other)).await.unwrap_err();
        assert!(
            error.contains(&format!("The skills are: {own}.")),
            "{error}"
        );
        assert!(matches!(
            cap.handle_slash(other, "", ctx).await,
            SlashOutcome::Unhandled
        ));
    }
    assert_eq!(index(&cap), crate::presentation::index(&cap, &agents));

    // The index reaches each session's own requests, at the end of the
    // system prompt.
    let mut messages = Vec::new();
    let mut tool_defs = Vec::new();
    let mut suffix = "earlier".to_string();
    let mut edit = capabilities_core::RequestEdit {
        messages: &mut messages,
        system_suffix: &mut suffix,
        tool_defs: &mut tool_defs,
    };
    cap.before_request(&claude, &mut edit).await;
    assert!(suffix.starts_with("earlier\n\n## Skills\n"), "{suffix}");
    assert!(suffix.contains("- claude-only:") && !suffix.contains("agents-only"));
}

/// Configuring discovers every profile's folders, and the configured profile
/// is the default a session that chose none reads.
#[test]
fn configure_discovers_every_profile_and_keeps_the_configured_default() {
    scratch_home();
    let workspace = tempfile::tempdir().unwrap();
    for (folder, name) in [
        (".agents/skills", "from-agents"),
        (".claude/skills", "from-claude"),
    ] {
        let dir = workspace.path().join(folder).join(name);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("SKILL.md"),
            format!("---\nname: {name}\ndescription: {name}\n---\nBody"),
        )
        .unwrap();
    }
    let cap = SkillsCapability::default();
    cap.bind_resources(
        &capabilities_core::CapabilityResources::new(None)
            .with_workspace_dirs(vec![workspace.path().to_path_buf()]),
    );
    let mut cfg = config::Config::default();
    cfg.set_profile(config::Profile::Claude);
    cap.configure(&cfg);

    let names = |ctx: &CapabilityContext| cap.skill_names(ctx);
    let default = names(&CapabilityContext::detached());
    assert!(default.contains(&"from-claude".to_string()), "{default:?}");
    assert!(!default.contains(&"from-agents".to_string()), "{default:?}");
    let agents = names(&session_with_profile(config::Profile::Agents));
    assert!(agents.contains(&"from-agents".to_string()), "{agents:?}");
    assert!(!agents.contains(&"from-claude".to_string()), "{agents:?}");
}

/// The system text a request would carry from this capability, in a session.
async fn index_in_request(cap: &SkillsCapability, ctx: &CapabilityContext) -> String {
    let mut messages = Vec::new();
    let mut suffix = String::new();
    let mut tools = Vec::new();
    let mut edit = capabilities_core::RequestEdit {
        messages: &mut messages,
        system_suffix: &mut suffix,
        tool_defs: &mut tools,
    };
    cap.before_request(ctx, &mut edit).await;
    suffix
}

/// A skill found while a turn runs (discovery finishing, a reload) must not
/// change the system text mid-turn: an engine caches its start. The turn's
/// requests carry the index the turn began with, and the next turn the new one.
#[tokio::test]
async fn the_index_does_not_change_inside_a_turn() {
    let workspace = tempfile::tempdir().unwrap();
    let cap = SkillsCapability::default();
    let ctx = CapabilityContext::detached();
    cap.set_test_skills(vec![skill(
        SkillRoot::Global,
        workspace.path(),
        "one",
        "First",
        "1",
    )]);

    let first = index_in_request(&cap, &ctx).await;
    assert!(first.contains("- one: First"), "{first}");

    cap.set_test_skills(vec![
        skill(SkillRoot::Global, workspace.path(), "one", "First", "1"),
        skill(SkillRoot::Global, workspace.path(), "two", "Second", "2"),
    ]);
    assert_eq!(index_in_request(&cap, &ctx).await, first, "same turn");

    cap.after_turn(&ctx).await;
    let next = index_in_request(&cap, &ctx).await;
    assert!(next.contains("- two: Second"), "next turn: {next}");
}

/// A turn that starts with no skills keeps its system text empty of them even
/// when one turns up, and a preview between turns shows the live index.
#[tokio::test]
async fn a_turn_without_skills_stays_without_them_and_a_preview_is_live() {
    let workspace = tempfile::tempdir().unwrap();
    let cap = SkillsCapability::default();
    let ctx = CapabilityContext::detached();
    assert_eq!(index_in_request(&cap, &ctx).await, "");
    cap.set_test_skills(vec![skill(
        SkillRoot::Global,
        workspace.path(),
        "new",
        "New",
        "n",
    )]);
    assert_eq!(index_in_request(&cap, &ctx).await, "", "same turn");

    cap.after_turn(&ctx).await;
    let mut preview = ctx.clone();
    preview.run.dry_run = true;
    assert!(index_in_request(&cap, &preview)
        .await
        .contains("- new: New"));
    assert!(index_in_request(&cap, &ctx).await.contains("- new: New"));
}

#[tokio::test]
async fn a_skill_body_cut_at_the_size_limit_is_truncated() {
    // The body is capped when the skill loads; the load says so in its code,
    // like every other capped payload.
    let workspace = tempfile::tempdir().unwrap();
    let skill_dir = workspace.path().join("global");
    std::fs::create_dir_all(&skill_dir).unwrap();
    let cap = SkillsCapability::default();
    cap.set_test_skills(vec![Skill {
        name: "global".to_string(),
        description: "Global desc".to_string(),
        body: "Body".to_string(),
        body_truncated: true,
        dir: skill_dir,
        root: SkillRoot::Global,
        folder: crate::skill::Folder::Convention,
        workspace: None,
        content_hash: "g".to_string(),
    }]);

    let response = cap
        .use_skill(
            CapabilityContext::detached(),
            UseSkillArgs {
                name: "global".to_string(),
                file: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(response.code, capabilities_core::ToolCode::Truncated);
    // The rest is on disk, and the remedy names the file to `read`.
    let next = response
        .next
        .clone()
        .expect("a cut skill says what to do next");
    assert!(
        next.contains("`read`") && next.contains("SKILL.md"),
        "{next}"
    );
    assert!(response.data.unwrap().content.ends_with("Body"));
}

/// An off skill is listed in the sheet and nowhere else: not in the index, no
/// `/name` command, and `use_skill` and `/name` both say it is off; a global
/// skill switches the same way.
#[tokio::test]
async fn an_off_skill_is_in_no_index_command_or_tool() {
    let workspace = tempfile::tempdir().unwrap();
    let cap = SkillsCapability::default();
    cap.set_test_skills(vec![
        skill(
            SkillRoot::Global,
            workspace.path(),
            "kept",
            "Kept desc",
            "k",
        ),
        skill(
            SkillRoot::Global,
            workspace.path(),
            "quiet",
            "Quiet desc",
            "q",
        ),
    ]);
    let mut cfg = config::Config::default();
    cfg.set_skill_on(
        &crate::switch_key(&cap.state.skills_of(config::DEFAULT_PROFILE)[1]),
        false,
    );
    *cap.state.off.write().recover_poisoned() = cfg.skills_off();

    let instructions = index(&cap).unwrap();
    assert!(instructions.contains("- kept: Kept desc"));
    assert!(!instructions.contains("quiet"), "{instructions}");
    let commands: Vec<String> = cap
        .dynamic_slash_commands(&CapabilityContext::detached())
        .into_iter()
        .map(|command| command.name)
        .collect();
    assert_eq!(commands, ["kept"]);
    let SlashOutcome::SysMsg(said) = cap
        .handle_slash("quiet", "", &CapabilityContext::detached())
        .await
    else {
        panic!("an off skill's command is answered, not run");
    };
    assert_eq!(said, crate::off_words("quiet"));
    let refused = cap
        .use_skill(
            CapabilityContext::detached(),
            UseSkillArgs {
                name: "quiet".to_string(),
                file: None,
            },
        )
        .await
        .unwrap_err();
    assert_eq!(
        refused,
        "The `quiet` skill is switched off, so it did not load. Do the task without it, and say in your answer that the skill is off."
    );
}

/// A switch a client writes reaches the agent: `/skills off` saved to the
/// config and the capability configured from it (as a reload does) takes the
/// skill out of the index and the commands; `on` brings it back.
#[tokio::test]
async fn a_switch_written_to_the_config_reaches_the_agent() {
    use crate::ops::{run, Command, Place, Step};

    scratch_home();
    let workspace = tempfile::tempdir().unwrap();
    let dirs = vec![workspace.path().to_path_buf()];
    let cap = SkillsCapability::default();
    cap.bind_resources(
        &capabilities_core::CapabilityResources::new(None).with_workspace_dirs(dirs.clone()),
    );
    let mut cfg = config::Config::default();
    cfg.set_profile(config::Profile::Off);
    let apply = |command: Command, cfg: &mut config::Config| {
        let place = Place {
            config: &cfg.clone(),
            profile: config::Profile::Off,
            workspace_dirs: &dirs,
            plugin_roots: &[],
        };
        let Step::Save(saved) = run(command, &place) else {
            panic!("the form saves");
        };
        for change in &saved.changes {
            change.apply(cfg);
        }
        cap.configure(cfg);
    };
    for name in ["kept", "quiet"] {
        apply(
            Command::New {
                name: name.to_string(),
                project: true,
            },
            &mut cfg,
        );
    }
    let commands = |cap: &SkillsCapability| -> Vec<String> {
        cap.dynamic_slash_commands(&CapabilityContext::detached())
            .into_iter()
            .map(|command| command.name)
            .collect()
    };
    assert_eq!(commands(&cap), ["kept", "quiet"]);

    let switch = |on| Command::Switch {
        name: "quiet".to_string(),
        on,
    };
    apply(switch(false), &mut cfg);
    assert_eq!(commands(&cap), ["kept"]);
    let instructions = index(&cap).unwrap();
    assert!(instructions.contains("- kept:"), "{instructions}");
    assert!(!instructions.contains("quiet"), "{instructions}");

    apply(switch(true), &mut cfg);
    assert_eq!(commands(&cap), ["kept", "quiet"]);
}

/// The `folders` list: entries are set in place, appended when new, read back
/// in order with the unreadable ones skipped, matched by the folder they
/// spell, and an emptied list takes the key away.
#[test]
fn the_folders_setting_round_trips_in_the_config() {
    use crate::config_access::FolderSetting;
    let setting = |path: &str, on| FolderSetting {
        path: path.to_string(),
        on,
    };
    let mut cfg = config::Config::default();
    assert!(cfg.skills_folders().is_empty());
    cfg.remove_skill_folder("~/x");
    assert!(cfg.skills_folders().is_empty(), "nothing to remove");

    cfg.set_skill_folder("~/.claude/skills", true);
    cfg.set_skill_folder("tools/skills", true);
    cfg.set_skill_folder("~/.claude/skills", false);
    assert_eq!(
        cfg.skills_folders(),
        [
            setting("~/.claude/skills", false),
            setting("tools/skills", true)
        ],
        "the entry of a path changes in place"
    );
    cfg.set_skill_folder("~/.claude/skills/", true);
    assert_eq!(
        cfg.skills_folders(),
        [
            setting("~/.claude/skills/", true),
            setting("tools/skills", true)
        ],
        "a spelling of the same folder is the same entry"
    );

    let yaml = serde_yaml::to_string(&cfg).unwrap();
    let reparsed: config::Config = serde_yaml::from_str(&yaml).unwrap();
    assert_eq!(reparsed.skills_folders(), cfg.skills_folders());

    cfg.set_capability_config_value(
        "skills",
        "folders",
        serde_json::json!([{"path": "a", "on": true}, "text", {"path": "b"}, {"on": true}]),
    );
    assert_eq!(cfg.skills_folders(), [setting("a", true)]);

    cfg.remove_skill_folder("./a/");
    assert!(
        cfg.skills_folders().is_empty(),
        "an entry is matched by the folder it spells"
    );
    let mut cfg = config::Config::default();
    cfg.set_skill_folder("a", true);
    cfg.set_skill_folder("b", false);
    cfg.remove_skill_folder("a");
    assert_eq!(cfg.skills_folders(), [setting("b", false)]);
    cfg.remove_skill_folder("b");
    assert_eq!(cfg.capability_config_value("skills", "folders"), None);
}

/// Folder forms written to the config reach the agent: switching a
/// convention's folder on finds its skills, adding a folder reads it (a
/// reload too, from the config the agent last applied), switching off and
/// removing take them out again.
#[tokio::test]
async fn a_folder_form_written_to_the_config_reaches_the_agent() {
    use crate::ops::{run, Command, Place, Step};

    scratch_home();
    let workspace = tempfile::tempdir().unwrap();
    let dirs = vec![workspace.path().to_path_buf()];
    for (folder, name) in [
        (".claude/skills", "from-claude"),
        ("tools/skills", "from-tools"),
    ] {
        let dir = workspace.path().join(folder).join(name);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("SKILL.md"),
            format!("---\nname: {name}\ndescription: {name}\n---\nBody"),
        )
        .unwrap();
    }
    let cap = SkillsCapability::default();
    cap.bind_resources(
        &capabilities_core::CapabilityResources::new(None).with_workspace_dirs(dirs.clone()),
    );
    let mut cfg = config::Config::default();
    cap.configure(&cfg);
    let ctx = CapabilityContext::detached();
    let has = |name: &str| cap.skill_names(&ctx).contains(&name.to_string());
    assert!(!has("from-claude") && !has("from-tools"));

    let apply = |command: Command, cfg: &mut config::Config| {
        let place = Place {
            config: &cfg.clone(),
            profile: config::DEFAULT_PROFILE,
            workspace_dirs: &dirs,
            plugin_roots: &[],
        };
        let Step::Save(saved) = run(command, &place) else {
            panic!("the form saves");
        };
        for change in &saved.changes {
            change.apply(cfg);
        }
        cap.configure(cfg);
    };
    let switch = |path: &str, on| Command::FolderSwitch {
        path: path.to_string(),
        on,
    };
    apply(switch(".claude/skills/", true), &mut cfg);
    assert!(has("from-claude") && !has("from-tools"));
    apply(Command::FolderAdd("./tools/skills".to_string()), &mut cfg);
    assert!(has("from-claude") && has("from-tools"));

    let dir = workspace.path().join("tools/skills/later");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("SKILL.md"),
        "---\nname: later\ndescription: later\n---\nBody",
    )
    .unwrap();
    assert!(!has("later"));
    assert!(
        cap.reload_message(&ctx).contains("1 added"),
        "a reload reads the folders of the config last applied"
    );
    assert!(has("later"));

    apply(switch(".claude/skills", false), &mut cfg);
    assert!(!has("from-claude") && has("from-tools"));
    apply(Command::FolderRemove("tools/skills".to_string()), &mut cfg);
    assert!(!has("from-tools") && !has("later"));
    assert_eq!(cfg.skills_folders().len(), 1, "only the switch is left");
}

/// A Lulu home of the test process's own, so no test reads or writes the
/// developer's `~/.lulu/skills`. Every test that discovers skills calls it
/// first; the first call picks the folder for the whole process.
pub(crate) fn scratch_home() -> &'static Path {
    static HOME: std::sync::OnceLock<tempfile::TempDir> = std::sync::OnceLock::new();
    let home = HOME.get_or_init(|| tempfile::tempdir().unwrap());
    let _ = config::StorageDirs::set_lulu_home_override(home.path());
    home.path()
}
