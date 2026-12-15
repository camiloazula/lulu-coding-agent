//! Tests of session rules: what an allow for the session covers, and what drops or beats it.

use super::*;

/// An approval channel that answers every ask with `AllowForSession`
/// and records the commands it was asked about.
struct AllowingForSession {
    asked: Arc<std::sync::Mutex<Vec<String>>>,
}

#[async_trait]
impl ApprovalProvider for AllowingForSession {
    async fn approve(
        &self,
        _tool: &str,
        args: &Value,
        _call_id: &str,
        _risks: &[RiskFinding],
    ) -> ApprovalDecision {
        let command = args["command"].as_str().unwrap_or_default().to_string();
        self.asked.lock().unwrap().push(command);
        ApprovalDecision::AllowForSession
    }
}

async fn run_bash(permission: &PermissionCapability, ctx: &CapabilityContext, command: &str) {
    let gate = permission
        .before_tool_interactive(
            ctx,
            "bash",
            false,
            &mut serde_json::json!({ "command": command }),
        )
        .await;
    assert!(matches!(gate, ToolGate::Allow), "{command}");
}

/// Allowing `cargo test` for the session lets the next `cargo test` run
/// without asking, in `default` and in `auto` (no classifier request),
/// while `cargo build`, a free argument, a compound command and another
/// session still ask.
#[tokio::test]
async fn a_rule_for_the_session_covers_its_program_only() {
    let permission = PermissionCapability::default();
    let asked = Arc::new(std::sync::Mutex::new(Vec::new()));
    let ctx = ctx_with(Arc::new(AllowingForSession {
        asked: asked.clone(),
    }));
    in_mode(&ctx, Mode::Manual);

    run_bash(&permission, &ctx, "cargo test --lib").await;
    run_bash(&permission, &ctx, "cargo test").await;
    run_bash(&permission, &ctx, "cargo test --workspace").await;
    assert_eq!(*asked.lock().unwrap(), ["cargo test --lib"]);

    run_bash(&permission, &ctx, "cargo build").await;
    run_bash(&permission, &ctx, "cargo test foo").await;
    run_bash(&permission, &ctx, "cargo test && rm -rf target").await;
    run_bash(&permission, &ctx, "cargo test && rm -rf target").await;
    assert_eq!(
        *asked.lock().unwrap(),
        [
            "cargo test --lib",
            "cargo build",
            "cargo test foo",
            "cargo test && rm -rf target",
            "cargo test && rm -rf target",
        ],
        "another program asks; a free argument or a compound command asks every time"
    );

    // Auto mode: a safe line runs before the classifier is asked.
    let classifier = Arc::new(AtomicUsize::new(0));
    let mut auto = ctx.clone();
    auto.model.handle = Some(Arc::new(ScriptedModel {
        reply: "ASK",
        calls: classifier.clone(),
    }));
    in_mode(&auto, Mode::Auto);
    run_bash(&permission, &auto, "cargo build --release").await;
    assert_eq!(classifier.load(Ordering::SeqCst), 0, "no classifier call");

    // Another session keeps its own rules: it asks.
    let other = ctx_with(Arc::new(AllowingForSession {
        asked: asked.clone(),
    }));
    run_bash(&permission, &other, "cargo test").await;
    assert_eq!(asked.lock().unwrap().len(), 6, "the other session asked");
}

/// `Allow once` keeps no rule, and a session boundary (its state
/// cleared) drops the rules it kept.
#[tokio::test]
async fn allow_once_keeps_no_rule_and_a_boundary_drops_them() {
    let permission = PermissionCapability::default();
    let calls = Arc::new(AtomicUsize::new(0));
    let once = ctx_with(Arc::new(CountingApproval {
        calls: calls.clone(),
    }));
    run_bash(&permission, &once, "cargo test").await;
    run_bash(&permission, &once, "cargo test").await;
    assert_eq!(calls.load(Ordering::SeqCst), 2, "allowed once, asked again");

    let asked = Arc::new(std::sync::Mutex::new(Vec::new()));
    let ctx = ctx_with(Arc::new(AllowingForSession {
        asked: asked.clone(),
    }));
    run_bash(&permission, &ctx, "cargo test").await;
    run_bash(&permission, &ctx, "cargo test").await;
    assert_eq!(asked.lock().unwrap().len(), 1);
    ctx.session.state.clear();
    run_bash(&permission, &ctx, "cargo test").await;
    assert_eq!(asked.lock().unwrap().len(), 2, "asked after the boundary");
}

/// A rule never outranks the caller's own answer for a call.
#[tokio::test]
async fn a_deny_decision_wins_over_a_session_rule() {
    let permission = PermissionCapability::default();
    let mut ctx = ctx_with(Arc::new(AllowingForSession {
        asked: Arc::default(),
    }));
    run_bash(&permission, &ctx, "cargo test").await;
    ctx.call.decision = Some(ResumeDecision::Deny {
        reason: "not now".into(),
    });
    let gate = permission
        .before_tool_interactive(
            &ctx,
            "bash",
            false,
            &mut serde_json::json!({"command": "cargo test"}),
        )
        .await;
    assert!(matches!(gate, ToolGate::Deny { reason, .. } if reason == "not now"));
}
