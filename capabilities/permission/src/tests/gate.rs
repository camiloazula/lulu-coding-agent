//! Tests of the gate's plain answers: each mode's read-only and writable calls, and decisions.

use super::*;

#[tokio::test]
async fn read_only_tool_never_asks() {
    let calls = Arc::new(AtomicUsize::new(0));
    let mut ctx = ctx_with(Arc::new(CountingApproval {
        calls: calls.clone(),
    }));
    // Inside the workspace: a read beyond it asks in `Manual`.
    let workspace = tempfile::tempdir().expect("a workspace");
    ctx.session.workspace_dirs = Arc::from(vec![workspace.path().to_path_buf()]);
    in_mode(&ctx, Mode::Manual);
    let gate = PermissionCapability::default()
        .before_tool_interactive(
            &ctx,
            "read",
            true,
            &mut serde_json::json!({"path": "src/main.rs"}),
        )
        .await;
    assert!(matches!(gate, ToolGate::Allow));
    assert_eq!(calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn writable_tool_asks_in_default() {
    let calls = Arc::new(AtomicUsize::new(0));
    let ctx = ctx_with(Arc::new(CountingApproval {
        calls: calls.clone(),
    }));
    in_mode(&ctx, Mode::Manual);
    let gate = PermissionCapability::default()
        .before_tool_interactive(
            &ctx,
            "bash",
            false,
            &mut serde_json::json!({"command": "rm -rf x"}),
        )
        .await;
    assert!(matches!(gate, ToolGate::Allow));
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn writable_tool_auto_allows_in_bypass() {
    let calls = Arc::new(AtomicUsize::new(0));
    let workspace = tempfile::tempdir().expect("a workspace");
    let mut ctx = ctx_with(Arc::new(CountingApproval {
        calls: calls.clone(),
    }));
    ctx.session.workspace_dirs = Arc::from(vec![workspace.path().to_path_buf()]);
    in_mode(&ctx, Mode::Bypass);
    let gate = PermissionCapability::default()
        .before_tool_interactive(
            &ctx,
            "bash",
            false,
            &mut serde_json::json!({"command": "rm -rf x"}),
        )
        .await;
    assert!(matches!(gate, ToolGate::Allow));
    assert_eq!(calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn writable_without_handler_defers() {
    // The detached context's approval channel defers: nobody can be asked.
    let ctx = CapabilityContext::detached();
    in_mode(&ctx, Mode::Manual);
    let gate = PermissionCapability::default()
        .before_tool_interactive(&ctx, "bash", false, &mut serde_json::json!({}))
        .await;
    assert!(matches!(gate, ToolGate::Defer(_)));
}

#[tokio::test]
async fn writable_with_a_deny_all_handler_denies() {
    let ctx = ctx_with(Arc::new(DeniedApproval));
    in_mode(&ctx, Mode::Manual);
    let gate = PermissionCapability::default()
        .before_tool_interactive(&ctx, "bash", false, &mut serde_json::json!({}))
        .await;
    // A `bash` call with no command to read is a finding (`unreadable`),
    // and the refusal carries it.
    assert!(
        matches!(&gate, ToolGate::Deny { risks, .. } if risks[0].rule == "unreadable"),
        "{gate:?}"
    );
}

#[tokio::test]
async fn an_approve_decision_allows_without_asking() {
    let asked = Arc::new(AtomicUsize::new(0));
    let mut ctx = ctx_with(Arc::new(CountingApproval {
        calls: asked.clone(),
    }));
    in_mode(&ctx, Mode::Manual);
    // An approval of the model's own call is the answer. An edit with no
    // finding is too (`the_edited_arguments_are_judged_again` has the rest).
    for decision in [
        ResumeDecision::Approve,
        ResumeDecision::ApproveWith {
            args: serde_json::json!({"command": "ls"}),
        },
    ] {
        ctx.call.decision = Some(decision);
        let gate = PermissionCapability::default()
            .before_tool_interactive(
                &ctx,
                "bash",
                false,
                &mut serde_json::json!({"command": "ls"}),
            )
            .await;
        assert!(matches!(gate, ToolGate::Allow));
    }
    assert_eq!(asked.load(Ordering::SeqCst), 0, "a decision is the answer");
}

#[tokio::test]
async fn a_deny_decision_wins_over_bypass_and_read_only() {
    let mut ctx = CapabilityContext::detached();
    ctx.call.decision = Some(ResumeDecision::Deny {
        reason: "not that file".into(),
    });
    in_mode(&ctx, Mode::Bypass);
    for read_only in [false, true] {
        let gate = PermissionCapability::default()
            .before_tool_interactive(&ctx, "bash", read_only, &mut serde_json::json!({}))
            .await;
        assert!(
            matches!(&gate, ToolGate::Deny { reason, .. } if reason == "not that file"),
            "read_only={read_only}"
        );
    }
}
