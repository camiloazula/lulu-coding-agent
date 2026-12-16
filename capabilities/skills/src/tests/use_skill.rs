//! `use_skill`: the body and support files it loads, and the refusals it gives.

use super::*;

#[tokio::test]
async fn use_skill_loads_body() {
    let workspace = tempfile::tempdir().unwrap();
    let capability = SkillsCapability::default();
    capability.set_test_skills(vec![skill(
        SkillRoot::Global,
        workspace.path(),
        "global",
        "Global desc",
        "g",
    )]);

    let response = capability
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
    let capability = SkillsCapability::default();
    capability.set_test_skills(vec![skill(
        SkillRoot::Global,
        workspace.path(),
        "old",
        "Old skill",
        "old-hash",
    )]);
    let tool = capability
        .tools()
        .into_iter()
        .next()
        .expect("use_skill tool");

    // The macro-generated handler captures a clone of the capability. That
    // clone must share live state with the registered capability so a reload
    // is visible without rebuilding the complete agent tool table.
    capability.set_test_skills(vec![skill(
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
    .expect_err("removed skill must no longer be visible")
    .to_string();
    assert_eq!(error, "There is no skill named `old`. The skills are: new.");
}

#[tokio::test]
async fn unknown_skill_lists_valid_names() {
    let workspace = tempfile::tempdir().unwrap();
    let capability = SkillsCapability::default();
    capability.set_test_skills(vec![skill(
        SkillRoot::Global,
        workspace.path(),
        "global",
        "Global desc",
        "g",
    )]);

    let error = capability
        .use_skill(
            CapabilityContext::detached(),
            UseSkillArgs {
                name: "missing".to_string(),
                file: None,
            },
        )
        .await
        .unwrap_err()
        .to_string();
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
    let capability = SkillsCapability::default();
    capability.set_test_skills(vec![
        skill(SkillRoot::Global, workspace.path(), "a", "A desc", "a"),
        skill(SkillRoot::Global, workspace.path(), "b", "B desc", "b"),
    ]);
    let ask = |capability: &SkillsCapability, ctx: CapabilityContext, name: &str| {
        let capability = capability.clone();
        let args = UseSkillArgs {
            name: name.to_string(),
            file: None,
        };
        async move {
            capability
                .use_skill(ctx, args)
                .await
                .unwrap_err()
                .to_string()
        }
    };
    let bounded = |text: &str| {
        assert!(
            text.len() <= capabilities_core::MAX_ERROR_BYTES,
            "{} bytes: {text}",
            text.len()
        );
    };

    let said = ask(&capability, CapabilityContext::detached(), &unknown).await;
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
    capability.set_test_skills(vec![skill(
        SkillRoot::Global,
        workspace.path(),
        &name,
        "Off desc",
        "o",
    )]);
    let mut cfg = config::Config::default();
    cfg.set_skill_on(
        &crate::switch_key(&capability.state.skills_of(config::DEFAULT_PROFILE)[0]),
        false,
    );
    *capability.state.off.write().recover_poisoned() = cfg.skills_off();
    let said = ask(&capability, CapabilityContext::detached(), &name).await;
    assert_eq!(
        said,
        format!(
            "The `{name}` skill is switched off, so it did not load. Do the task without it, and say in your answer that the skill is off."
        )
    );
    bounded(&said);
    let SlashOutcome::SysMsg(person) = capability
        .run_slash(&name, "", &CapabilityContext::detached())
        .await
    else {
        panic!("an off skill's command is answered, not run");
    };
    assert_eq!(
        person,
        format!("Skill {name} is off; turn it on in /skills.")
    );

    // A project skill the user has not trusted.
    capability.set_test_skills(vec![skill(
        SkillRoot::Project,
        workspace.path(),
        &name,
        "Project desc",
        "p",
    )]);
    *capability.state.off.write().recover_poisoned() = std::collections::HashSet::default();
    *capability.state.trust_mode.write().recover_poisoned() = TrustMode::Never;
    let said = ask(&capability, CapabilityContext::detached(), &name).await;
    assert_eq!(
        said,
        format!(
            "The project skill `{name}` is not trusted by the user, so it did not load. Do the task without it, and say in your answer that the user can trust it in /skills."
        )
    );
    bounded(&said);

    // A channel that can only defer.
    *capability.state.trust_mode.write().recover_poisoned() = TrustMode::Prompt;
    let ctx = ctx_with_approval(Arc::new(CountingApproval {
        calls: Arc::new(AtomicUsize::new(0)),
        decision: ApprovalDecision::Defer,
    }));
    let said = ask(&capability, ctx, &name).await;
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
    let capability = SkillsCapability::default();
    capability.set_test_skills(vec![Skill {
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

    let response = capability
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
    let capability = SkillsCapability::default();
    capability.set_test_skills(vec![Skill {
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

    let error = capability
        .use_skill(
            CapabilityContext::detached(),
            UseSkillArgs {
                name: "global".to_string(),
                file: Some("../../secret".to_string()),
            },
        )
        .await
        .unwrap_err()
        .to_string();
    assert!(error.contains("workspace path must use normal relative components"));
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
    let capability = SkillsCapability::default();
    capability.set_test_skills(vec![Skill {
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

    let error = capability
        .use_skill(
            CapabilityContext::detached(),
            UseSkillArgs {
                name: "global".to_string(),
                file: Some("blob.bin".to_string()),
            },
        )
        .await
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("not valid UTF-8"),
        "expected UTF-8 rejection, got: {error}"
    );
}
