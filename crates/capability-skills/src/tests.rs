use super::*;
use model::ApprovalProvider;
use std::sync::atomic::{AtomicUsize, Ordering};

fn skill(root: SkillRoot, workspace: &Path, name: &str, description: &str, hash: &str) -> Skill {
    let dir = match root {
        SkillRoot::Global => workspace.join(name),
        SkillRoot::Project => workspace.join(".lulu/skills").join(name),
    };
    Skill {
        name: name.to_string(),
        description: description.to_string(),
        body: "Body".to_string(),
        dir,
        root,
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
    *cap.trusted_pins
        .write()
        .unwrap_or_else(PoisonError::into_inner) = HashMap::from([(key, "p".to_string())]);

    let instructions = cap.instructions().unwrap();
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

    assert!(cap.instructions().is_none());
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

    let instructions = cap
        .instructions()
        .expect("global skill makes the index non-empty");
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
    *cap.trusted_pins
        .write()
        .unwrap_or_else(PoisonError::into_inner) = HashMap::from([(key, "old-hash".to_string())]);

    // Pin no longer matches current content → not visible.
    assert!(cap.instructions().is_none());
}

#[test]
fn empty_index_is_none() {
    assert!(SkillsCapability::default().instructions().is_none());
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

struct CountingApproval {
    calls: Arc<AtomicUsize>,
    decision: ApprovalDecision,
}

#[async_trait]
impl ApprovalProvider for CountingApproval {
    async fn approve(&self, _tool_name: &str, _args: &Value) -> ApprovalDecision {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.decision.clone()
    }
}

fn ctx_with_approval(approval: Arc<dyn ApprovalProvider>) -> CapabilityContext {
    let mut ctx = CapabilityContext::detached();
    ctx.approval = approval;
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
    assert!(error.contains("global"));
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
        dir: skill_dir,
        root: SkillRoot::Global,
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
        dir: skill_dir,
        root: SkillRoot::Global,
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
    *cap.trust_mode
        .write()
        .unwrap_or_else(PoisonError::into_inner) = TrustMode::Never;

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
    assert!(error.contains("Open `/skills`"));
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
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn session_grant_is_bound_to_current_hash() {
    struct AllowOnceThenDeny {
        calls: Arc<AtomicUsize>,
    }

    #[async_trait]
    impl ApprovalProvider for AllowOnceThenDeny {
        async fn approve(&self, _tool_name: &str, _args: &Value) -> ApprovalDecision {
            if self.calls.fetch_add(1, Ordering::SeqCst) == 0 {
                ApprovalDecision::Allow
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
    *cap.trusted_pins
        .write()
        .unwrap_or_else(PoisonError::into_inner) = HashMap::from([(key, "stale-hash".to_string())]);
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
        dir: skill_dir,
        root: SkillRoot::Global,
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
