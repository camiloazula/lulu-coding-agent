//! Trust: modes, session grants bound to a hash, stale pins and the caller's decision.

use super::*;

#[tokio::test]
async fn project_skill_never_mode_denies() {
    let workspace = tempfile::tempdir().unwrap();
    let capability = SkillsCapability::default();
    capability.set_test_skills(vec![skill(
        SkillRoot::Project,
        workspace.path(),
        "project",
        "Project desc",
        "p",
    )]);
    *capability.state.trust_mode.write().recover_poisoned() = TrustMode::Never;

    let error = capability
        .use_skill(
            CapabilityContext::detached(),
            UseSkillArgs {
                name: "project".to_string(),
                file: None,
            },
        )
        .await
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("is not trusted by the user") && error.contains("trust it in /skills"),
        "{error}"
    );
}

#[tokio::test]
async fn session_grant_short_circuits_second_approval() {
    let workspace = tempfile::tempdir().unwrap();
    let capability = SkillsCapability::default();
    capability.set_test_skills(vec![skill(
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
        capability
            .use_skill(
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
    let project = capability.lookup_skill(&ctx, "project").unwrap();
    assert_eq!(
        capability.trust_state(&ctx, &project),
        crate::SkillTrustState::Session
    );
}

/// `Allow once` trusts the one call: the next use asks again, and the skill
/// is not trusted for the session.
#[tokio::test]
async fn allowing_a_skill_once_asks_again_on_its_next_use() {
    let workspace = tempfile::tempdir().unwrap();
    let capability = SkillsCapability::default();
    capability.set_test_skills(vec![skill(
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
        capability
            .use_skill(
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
    let project = capability.lookup_skill(&ctx, "project").unwrap();
    assert_eq!(
        capability.trust_state(&ctx, &project),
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
    let capability = SkillsCapability::default();
    capability.set_test_skills(vec![skill(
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

    capability
        .use_skill(
            ctx.clone(),
            UseSkillArgs {
                name: "project".to_string(),
                file: None,
            },
        )
        .await
        .unwrap();

    capability.set_test_skills(vec![skill(
        SkillRoot::Project,
        workspace.path(),
        "project",
        "Project desc",
        "new-hash",
    )]);
    let error = capability
        .use_skill(
            ctx,
            UseSkillArgs {
                name: "project".to_string(),
                file: None,
            },
        )
        .await
        .unwrap_err()
        .to_string();

    assert_eq!(error, "changed");
    assert_eq!(calls.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn stale_pin_re_prompts_and_denies() {
    // The core trust-renewal promise: a project skill whose SKILL.md was
    // edited after pinning (current hash != pinned hash) must re-prompt,
    // not ride the old pin. With a Deny provider, use_skill is refused.
    let workspace = tempfile::tempdir().unwrap();
    let capability = SkillsCapability::default();
    capability.set_test_skills(vec![skill(
        SkillRoot::Project,
        workspace.path(),
        "project",
        "Project desc",
        "current-hash",
    )]);
    let key = trust_key(workspace.path(), "project");
    *capability.state.trusted_pins.write().recover_poisoned() =
        HashMap::from([(key, "stale-hash".to_string())]);
    let calls = Arc::new(AtomicUsize::new(0));
    let ctx = ctx_with_approval(Arc::new(CountingApproval {
        calls: calls.clone(),
        decision: ApprovalDecision::Deny("nope".to_string()),
    }));

    let error = capability
        .use_skill(
            ctx,
            UseSkillArgs {
                name: "project".to_string(),
                file: None,
            },
        )
        .await
        .unwrap_err()
        .to_string();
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
    let capability = SkillsCapability::default();
    capability.set_test_skills(vec![skill(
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

    let error = capability
        .use_skill(
            ctx,
            UseSkillArgs {
                name: "project".to_string(),
                file: None,
            },
        )
        .await
        .unwrap_err()
        .to_string();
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
    let capability = SkillsCapability::default();
    capability.set_test_skills(vec![skill(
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
    let ctx_deciding = |decision: ResumeDecision| {
        let mut ctx = ctx_with_approval(Arc::new(CountingApproval {
            calls: calls.clone(),
            decision: ApprovalDecision::Defer,
        }));
        ctx.call.decision = Some(decision);
        ctx
    };

    let error = capability
        .use_skill(
            ctx_deciding(ResumeDecision::Deny {
                reason: "not this skill".to_string(),
            }),
            args(),
        )
        .await
        .unwrap_err()
        .to_string();
    assert_eq!(error, "not this skill");

    capability
        .use_skill(
            ctx_deciding(ResumeDecision::ApproveWith {
                args: serde_json::json!({"name": "project"}),
            }),
            args(),
        )
        .await
        .expect("an approval answers the trust check");
    capability
        .use_skill(ctx_deciding(ResumeDecision::Approve), args())
        .await
        .expect("an approval answers the trust check");

    assert_eq!(calls.load(Ordering::SeqCst), 0, "no channel is asked");
}
