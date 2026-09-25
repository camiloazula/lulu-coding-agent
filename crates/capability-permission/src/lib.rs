//! Permission capability — the mode-aware tool-call approval gate, as a
//! capability.
//!
//! This is the authoritative interactive gate for the agent's tool lifecycle.
//! It is a mandatory `Slot("approval")` capability, so exactly one is always
//! loaded; the run loop's fail-safe backstop denies writable tools if none is
//! present, so there is no fail-open path.
//!
//! A caller's decision comes first. In a resumed run the run loop puts the
//! caller's answer for this exact call on [`CapabilityContext::call_decision`];
//! `Approve`/`ApproveWith` allow and `Deny` denies, in every mode, because the
//! user already answered this call and a laxer mode must never override a
//! deny.
//!
//! Otherwise the decision starts from one trivial fact — a tool is either
//! read-only (no writes, no shell, no side effects) or it isn't:
//!
//! - read-only tool → `Allow`, in any mode.
//! - writable tool → in `Bypass`, `Allow`; in `Default`, ask the user via the
//!   interactive channel carried on [`CapabilityContext::approval`]; in
//!   `Auto`, a separate classifier request (the `auto` module) decides between
//!   allowing outright and falling back to the `Default` ask — with every
//!   classifier failure degrading to the ask, never to an allow.
//!
//! The ask has two routes. The engine's channel reaches the user inline and
//! answers allow or deny while the run waits. With no such channel the ask
//! answers `Defer`: the run ends with the call deferred, and the caller's
//! decision comes back on a follow-up run through the first rule above.
//!
//! The `read_only` bit is supplied per call by the run loop (from each tool's
//! [`model::Tool::read_only`] flag), so this capability holds no tool registry.

mod auto;
mod config_access;
mod modes;

pub use config_access::PermissionConfigExt;
pub use modes::{get_mode, set_mode, Mode};

use std::sync::Arc;

use async_trait::async_trait;
use capabilities_core::{Capability, CapabilityContext, CapabilityKind, ToolGate};
use model::{ApprovalDecision, Decision};
use serde_json::Value;

/// The approval-gate capability. Stateless: the posture lives in the
/// process-global [`Mode`] and the interactive channel arrives per-call on the
/// context.
pub struct PermissionCapability;

#[async_trait]
impl Capability for PermissionCapability {
    fn name(&self) -> &'static str {
        "permission"
    }

    /// Mutually-exclusive `approval` slot: exactly one approval gate per
    /// session. Being a slot (not an `Open` toggle) is what makes it mandatory.
    fn kind(&self) -> CapabilityKind {
        CapabilityKind::Slot("approval")
    }

    fn description(&self) -> &'static str {
        "Tool approval gate."
    }

    fn locked(&self) -> bool {
        true
    }

    fn configure(&self, cfg: &config::Config) {
        if let Some(mode) = cfg.permission_mode() {
            set_mode(Mode::from_config_str(&mode));
        }
    }

    /// Default config: the starting permission mode. Materialized into
    /// `capabilities.permission.configurations.mode` at boot.
    fn default_config(&self) -> serde_json::Map<String, Value> {
        let mut m = serde_json::Map::new();
        m.insert(
            "mode".to_string(),
            Value::String(Mode::Default.as_str().to_string()),
        );
        m
    }

    async fn before_tool_interactive(
        &self,
        ctx: &CapabilityContext,
        tool_name: &str,
        read_only: bool,
        args: &mut Value,
    ) -> ToolGate {
        // The caller already answered this exact call (a resumed run): honour
        // it in every mode, before anything else.
        match &ctx.call_decision {
            Some(Decision::Approve | Decision::ApproveWith { .. }) => return ToolGate::Allow,
            Some(Decision::Deny { reason }) => return ToolGate::Deny(reason.clone()),
            None => {}
        }
        // Read-only tools run without confirmation, in any mode.
        if read_only {
            return ToolGate::Allow;
        }
        match get_mode() {
            // YOLO: every writable tool runs without asking.
            Mode::Bypass => ToolGate::Allow,
            // Ask the user via the interactive channel on the context. The
            // channel denies (fail-safe) if no real handler was injected.
            Mode::Default => ask_user(ctx, tool_name, args).await,
            // A separate classifier call decides; anything short of a positive
            // ALLOW — including a context with no model — falls back to the
            // same interactive ask `Default` uses. The classifier can convert
            // an ask into an allow, never a deny: the user stays the deny
            // authority, at the prompt.
            Mode::Auto => match &ctx.model {
                Some(model)
                    if auto::classify(model, tool_name, args).await == auto::Verdict::Allow =>
                {
                    ToolGate::Allow
                }
                _ => ask_user(ctx, tool_name, args).await,
            },
        }
    }
}

/// The interactive ask, shared by `Default` and by `Auto`'s fallback. With
/// no interactive handler injected the channel defers, and the call waits for
/// the caller's decision on a follow-up run.
async fn ask_user(ctx: &CapabilityContext, tool_name: &str, args: &Value) -> ToolGate {
    match ctx
        .approval
        .approve(tool_name, args, &ctx.tool_call_id)
        .await
    {
        ApprovalDecision::Allow => ToolGate::Allow,
        ApprovalDecision::Deny(reason) => ToolGate::Deny(reason),
        ApprovalDecision::Defer => ToolGate::Defer,
    }
}

/// Build the permission capability for the registry.
#[must_use]
pub fn register() -> Arc<dyn Capability> {
    Arc::new(PermissionCapability)
}

#[cfg(test)]
// MODE_LOCK is intentionally held across `.await` to serialise tests that
// mutate the process-global permission mode.
#[allow(clippy::await_holding_lock)]
mod tests {
    use super::*;
    use capabilities_core::DeniedApproval;
    use model::ApprovalProvider;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Mutex, PoisonError};

    /// These tests mutate the process-global permission mode, so they must not
    /// interleave. Each acquires this lock for its full duration.
    static MODE_LOCK: Mutex<()> = Mutex::new(());

    /// A context whose approval channel records how many times it was asked and
    /// always allows — lets us assert whether a call reached the prompt path.
    struct CountingApproval {
        calls: Arc<AtomicUsize>,
    }

    #[async_trait]
    impl ApprovalProvider for CountingApproval {
        async fn approve(&self, _tool: &str, _args: &Value, _call_id: &str) -> ApprovalDecision {
            self.calls.fetch_add(1, Ordering::SeqCst);
            ApprovalDecision::Allow
        }
    }

    fn ctx_with(approval: Arc<dyn ApprovalProvider>) -> CapabilityContext {
        let mut ctx = CapabilityContext::detached();
        ctx.approval = approval;
        ctx
    }

    #[test]
    fn configure_seeds_mode_from_config() {
        let _guard = MODE_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
        set_mode(Mode::Default);
        let mut cfg = config::Config::default();
        cfg.set_permission_mode("bypass");
        assert_eq!(cfg.permission_mode().as_deref(), Some("bypass"));

        PermissionCapability.configure(&cfg);

        assert_eq!(get_mode(), Mode::Bypass);
        set_mode(Mode::Default);
    }

    #[tokio::test]
    async fn read_only_tool_never_asks() {
        let _guard = MODE_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
        let calls = Arc::new(AtomicUsize::new(0));
        let ctx = ctx_with(Arc::new(CountingApproval {
            calls: calls.clone(),
        }));
        set_mode(Mode::Default);
        let gate = PermissionCapability
            .before_tool_interactive(&ctx, "read", true, &mut serde_json::json!({}))
            .await;
        assert!(matches!(gate, ToolGate::Allow));
        assert_eq!(calls.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn writable_tool_asks_in_default() {
        let _guard = MODE_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
        let calls = Arc::new(AtomicUsize::new(0));
        let ctx = ctx_with(Arc::new(CountingApproval {
            calls: calls.clone(),
        }));
        set_mode(Mode::Default);
        let gate = PermissionCapability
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
        let _guard = MODE_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
        let calls = Arc::new(AtomicUsize::new(0));
        let ctx = ctx_with(Arc::new(CountingApproval {
            calls: calls.clone(),
        }));
        set_mode(Mode::Bypass);
        let gate = PermissionCapability
            .before_tool_interactive(
                &ctx,
                "bash",
                false,
                &mut serde_json::json!({"command": "rm -rf x"}),
            )
            .await;
        assert!(matches!(gate, ToolGate::Allow));
        assert_eq!(calls.load(Ordering::SeqCst), 0);
        set_mode(Mode::Default);
    }

    /// A model that always answers with a fixed reply — the classifier stub.
    struct ScriptedModel {
        reply: &'static str,
        calls: Arc<AtomicUsize>,
    }

    #[async_trait]
    impl model::Model for ScriptedModel {
        fn name(&self) -> &'static str {
            "scripted"
        }
        async fn complete(
            &self,
            _req: model::CompletionRequest,
        ) -> Result<model::CompletionResponse, model::ModelError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            Ok(model::CompletionResponse {
                message: model::Message::assistant_text(self.reply.to_string()),
                usage: model::Usage::default(),
                stop_reason: model::StopReason::EndTurn,
            })
        }
        fn stream(&self, _req: model::CompletionRequest) -> model::BoxStream {
            unreachable!("the classifier uses complete()")
        }
    }

    /// A model whose completion never resolves — the stalled-endpoint case.
    struct HangingModel;

    #[async_trait]
    impl model::Model for HangingModel {
        fn name(&self) -> &'static str {
            "hanging"
        }
        async fn complete(
            &self,
            _req: model::CompletionRequest,
        ) -> Result<model::CompletionResponse, model::ModelError> {
            std::future::pending().await
        }
        fn stream(&self, _req: model::CompletionRequest) -> model::BoxStream {
            unreachable!("the classifier uses complete()")
        }
    }

    fn auto_ctx(
        reply: &'static str,
        approvals: Arc<AtomicUsize>,
        classifier_calls: Arc<AtomicUsize>,
    ) -> CapabilityContext {
        let mut ctx = ctx_with(Arc::new(CountingApproval { calls: approvals }));
        ctx.model = Some(Arc::new(ScriptedModel {
            reply,
            calls: classifier_calls,
        }));
        ctx
    }

    #[tokio::test]
    async fn auto_mode_allows_without_asking_when_the_classifier_says_allow() {
        let _guard = MODE_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
        let approvals = Arc::new(AtomicUsize::new(0));
        let classifier = Arc::new(AtomicUsize::new(0));
        let ctx = auto_ctx("ALLOW", approvals.clone(), classifier.clone());
        set_mode(Mode::Auto);
        let gate = PermissionCapability
            .before_tool_interactive(
                &ctx,
                "edit",
                false,
                &mut serde_json::json!({"path": "a.rs"}),
            )
            .await;
        assert!(matches!(gate, ToolGate::Allow));
        assert_eq!(classifier.load(Ordering::SeqCst), 1, "one classifier call");
        assert_eq!(approvals.load(Ordering::SeqCst), 0, "and no user prompt");
        set_mode(Mode::Default);
    }

    #[tokio::test]
    async fn auto_mode_falls_back_to_asking_on_ask_or_garbage() {
        let _guard = MODE_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
        for reply in ["ASK", "definitely maybe", ""] {
            let approvals = Arc::new(AtomicUsize::new(0));
            let classifier = Arc::new(AtomicUsize::new(0));
            let mut ctx = ctx_with(Arc::new(CountingApproval {
                calls: approvals.clone(),
            }));
            ctx.model = Some(Arc::new(ScriptedModel {
                // Leaked once per literal per run; fine in a test.
                reply: Box::leak(reply.to_string().into_boxed_str()),
                calls: classifier.clone(),
            }));
            set_mode(Mode::Auto);
            let gate = PermissionCapability
                .before_tool_interactive(
                    &ctx,
                    "bash",
                    false,
                    &mut serde_json::json!({"command": "rm -rf /"}),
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
        set_mode(Mode::Default);
    }

    /// Read-only tools skip the classifier entirely — auto mode adds latency
    /// only to writable calls.
    #[tokio::test]
    async fn auto_mode_never_classifies_read_only_tools() {
        let _guard = MODE_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
        let approvals = Arc::new(AtomicUsize::new(0));
        let classifier = Arc::new(AtomicUsize::new(0));
        let ctx = auto_ctx("ASK", approvals.clone(), classifier.clone());
        set_mode(Mode::Auto);
        let gate = PermissionCapability
            .before_tool_interactive(&ctx, "read", true, &mut serde_json::json!({}))
            .await;
        assert!(matches!(gate, ToolGate::Allow));
        assert_eq!(classifier.load(Ordering::SeqCst), 0);
        assert_eq!(approvals.load(Ordering::SeqCst), 0);
        set_mode(Mode::Default);
    }

    /// No model on the context (detached / dry-run) → the ask path, exactly as
    /// `Default` would behave. Never an unprompted allow.
    #[tokio::test]
    async fn auto_mode_without_a_model_asks() {
        let _guard = MODE_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
        let approvals = Arc::new(AtomicUsize::new(0));
        let ctx = ctx_with(Arc::new(CountingApproval {
            calls: approvals.clone(),
        }));
        set_mode(Mode::Auto);
        let gate = PermissionCapability
            .before_tool_interactive(&ctx, "bash", false, &mut serde_json::json!({}))
            .await;
        assert!(matches!(gate, ToolGate::Allow));
        assert_eq!(approvals.load(Ordering::SeqCst), 1);
        set_mode(Mode::Default);
    }

    /// A hanging classifier is bounded by the timeout and degrades to asking.
    /// Uses a paused tokio clock so the 20s ceiling elapses instantly.
    #[tokio::test(start_paused = true)]
    async fn auto_mode_times_out_a_stalled_classifier_and_asks() {
        let _guard = MODE_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
        let approvals = Arc::new(AtomicUsize::new(0));
        let mut ctx = ctx_with(Arc::new(CountingApproval {
            calls: approvals.clone(),
        }));
        ctx.model = Some(Arc::new(HangingModel));
        set_mode(Mode::Auto);
        let gate = PermissionCapability
            .before_tool_interactive(&ctx, "bash", false, &mut serde_json::json!({}))
            .await;
        assert!(matches!(gate, ToolGate::Allow));
        assert_eq!(
            approvals.load(Ordering::SeqCst),
            1,
            "timeout must fall back to the prompt"
        );
        set_mode(Mode::Default);
    }

    #[tokio::test]
    async fn writable_without_handler_defers() {
        let _guard = MODE_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
        // The detached context's approval channel defers: nobody can be asked.
        let ctx = CapabilityContext::detached();
        set_mode(Mode::Default);
        let gate = PermissionCapability
            .before_tool_interactive(&ctx, "bash", false, &mut serde_json::json!({}))
            .await;
        assert!(matches!(gate, ToolGate::Defer));
    }

    #[tokio::test]
    async fn writable_with_a_deny_all_handler_denies() {
        let _guard = MODE_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
        let ctx = ctx_with(Arc::new(DeniedApproval));
        set_mode(Mode::Default);
        let gate = PermissionCapability
            .before_tool_interactive(&ctx, "bash", false, &mut serde_json::json!({}))
            .await;
        assert!(matches!(gate, ToolGate::Deny(_)));
    }

    #[tokio::test]
    async fn an_approve_decision_allows_without_asking() {
        let _guard = MODE_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
        let asked = Arc::new(AtomicUsize::new(0));
        let mut ctx = ctx_with(Arc::new(CountingApproval {
            calls: asked.clone(),
        }));
        set_mode(Mode::Default);
        for decision in [
            Decision::Approve,
            Decision::ApproveWith {
                args: serde_json::json!({"command": "ls"}),
            },
        ] {
            ctx.call_decision = Some(decision);
            let gate = PermissionCapability
                .before_tool_interactive(&ctx, "bash", false, &mut serde_json::json!({}))
                .await;
            assert!(matches!(gate, ToolGate::Allow));
        }
        assert_eq!(asked.load(Ordering::SeqCst), 0, "a decision is the answer");
    }

    #[tokio::test]
    async fn a_deny_decision_wins_over_bypass_and_read_only() {
        let _guard = MODE_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
        let mut ctx = CapabilityContext::detached();
        ctx.call_decision = Some(Decision::Deny {
            reason: "not that file".into(),
        });
        set_mode(Mode::Bypass);
        for read_only in [false, true] {
            let gate = PermissionCapability
                .before_tool_interactive(&ctx, "bash", read_only, &mut serde_json::json!({}))
                .await;
            assert!(
                matches!(&gate, ToolGate::Deny(reason) if reason == "not that file"),
                "read_only={read_only}"
            );
        }
        set_mode(Mode::Default);
    }
}
