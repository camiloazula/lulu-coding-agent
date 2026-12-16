//! Tests of `auto` mode's classifier: when it allows, when it asks, and when it stalls.

use super::*;

/// A model whose completion never resolves — the stalled-endpoint case.
struct HangingModel;

#[async_trait]
impl model::Model for HangingModel {
    fn name(&self) -> &'static str {
        "hanging"
    }
    async fn complete(
        &self,
        _request: model::CompletionRequest,
    ) -> Result<model::CompletionResponse, model::ModelError> {
        std::future::pending().await
    }
    fn stream(&self, _request: model::CompletionRequest) -> model::BoxStream {
        unreachable!("the classifier uses complete()")
    }
}

fn auto_ctx(
    reply: &'static str,
    approvals: Arc<AtomicUsize>,
    classifier_calls: Arc<AtomicUsize>,
) -> CapabilityContext {
    let mut ctx = ctx_with(Arc::new(CountingApproval { calls: approvals }));
    ctx.model.handle = Some(Arc::new(ScriptedModel {
        reply,
        calls: classifier_calls,
    }));
    ctx
}

#[tokio::test]
async fn auto_mode_allows_without_asking_when_the_classifier_says_allow() {
    let approvals = Arc::new(AtomicUsize::new(0));
    let classifier = Arc::new(AtomicUsize::new(0));
    let ctx = auto_ctx("ALLOW", approvals.clone(), classifier.clone());
    in_mode(&ctx, Mode::Auto);
    let gate = PermissionCapability::default()
        .before_tool_interactive(
            &ctx,
            "deploy",
            false,
            &mut serde_json::json!({"path": "a.rs"}),
        )
        .await;
    assert!(matches!(gate, ToolGate::Allow));
    assert_eq!(classifier.load(Ordering::SeqCst), 1, "one classifier call");
    assert_eq!(approvals.load(Ordering::SeqCst), 0, "and no user prompt");
}

#[tokio::test]
async fn auto_mode_falls_back_to_asking_on_ask_or_garbage() {
    for reply in ["ASK", "definitely maybe", ""] {
        let approvals = Arc::new(AtomicUsize::new(0));
        let classifier = Arc::new(AtomicUsize::new(0));
        let mut ctx = ctx_with(Arc::new(CountingApproval {
            calls: approvals.clone(),
        }));
        ctx.model.handle = Some(Arc::new(ScriptedModel {
            // Leaked once per literal per run; fine in a test.
            reply: Box::leak(reply.to_string().into_boxed_str()),
            calls: classifier.clone(),
        }));
        in_mode(&ctx, Mode::Auto);
        let gate = PermissionCapability::default()
            .before_tool_interactive(
                &ctx,
                "deploy",
                false,
                &mut serde_json::json!({"path": "a.rs"}),
            )
            .await;
        // CountingApproval allows, so the gate allows — via the PROMPT.
        assert!(matches!(gate, ToolGate::Allow), "{reply:?}");
        assert_eq!(
            approvals.load(Ordering::SeqCst),
            1,
            "user was asked: {reply:?}"
        );
    }
}

/// Read-only tools skip the classifier entirely — auto mode adds latency
/// only to writable calls.
#[tokio::test]
async fn auto_mode_never_classifies_read_only_tools() {
    let approvals = Arc::new(AtomicUsize::new(0));
    let classifier = Arc::new(AtomicUsize::new(0));
    let ctx = auto_ctx("ASK", approvals.clone(), classifier.clone());
    in_mode(&ctx, Mode::Auto);
    let gate = PermissionCapability::default()
        .before_tool_interactive(
            &ctx,
            "read",
            true,
            &mut serde_json::json!({"path": "src/main.rs"}),
        )
        .await;
    assert!(matches!(gate, ToolGate::Allow));
    assert_eq!(classifier.load(Ordering::SeqCst), 0);
    assert_eq!(approvals.load(Ordering::SeqCst), 0);
}

/// No model on the context (detached / dry-run) → the ask path, exactly as
/// `Manual` would behave. Never an unprompted allow.
#[tokio::test]
async fn auto_mode_without_a_model_asks() {
    let approvals = Arc::new(AtomicUsize::new(0));
    let ctx = ctx_with(Arc::new(CountingApproval {
        calls: approvals.clone(),
    }));
    in_mode(&ctx, Mode::Auto);
    let gate = PermissionCapability::default()
        .before_tool_interactive(&ctx, "deploy", false, &mut serde_json::json!({}))
        .await;
    assert!(matches!(gate, ToolGate::Allow));
    assert_eq!(approvals.load(Ordering::SeqCst), 1);
}

/// A hanging classifier is bounded by the timeout and degrades to asking.
/// Uses a paused tokio clock so the 20s ceiling elapses instantly.
#[tokio::test(start_paused = true)]
async fn auto_mode_times_out_a_stalled_classifier_and_asks() {
    let approvals = Arc::new(AtomicUsize::new(0));
    let mut ctx = ctx_with(Arc::new(CountingApproval {
        calls: approvals.clone(),
    }));
    ctx.model.handle = Some(Arc::new(HangingModel));
    in_mode(&ctx, Mode::Auto);
    let gate = PermissionCapability::default()
        .before_tool_interactive(&ctx, "deploy", false, &mut serde_json::json!({}))
        .await;
    assert!(matches!(gate, ToolGate::Allow));
    assert_eq!(
        approvals.load(Ordering::SeqCst),
        1,
        "timeout must fall back to the prompt"
    );
}
