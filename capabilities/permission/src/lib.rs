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
//! - a writable call one of the session's allow-rules covers runs without
//!   asking. The user adds one by answering an ask with "for this session"
//!   ([`ApprovalDecision::AllowForSession`]); it lives in the session's
//!   state, keyed by tool and program (`capabilities_core::SessionRule`),
//!   and is never saved.
//!
//! The ask has two routes. The agent's channel reaches the user inline and
//! answers allow or deny while the run waits. With no such channel the ask
//! answers `Defer`: the run ends with the call deferred, and the caller's
//! decision comes back on a follow-up run through the first rule above.
//!
//! The `read_only` bit is supplied per call by the run loop (from each tool's
//! [`model::Tool::read_only`] flag), so this capability holds no tool registry.

mod auto;
mod config_access;
mod modes;
mod session_rules;

pub use config_access::PermissionConfigExt;
pub use modes::Mode;

use std::sync::{Arc, PoisonError, RwLock};

use async_trait::async_trait;
use capabilities_core::{Capability, CapabilityContext, CapabilityKind, LiveSetting, ToolGate};
use model::{ApprovalDecision, Decision};
use serde_json::Value;

/// The name of the permission mode's live setting.
pub const MODE_SETTING: &str = "mode";

/// The approval-gate capability. It keeps only the configured default mode;
/// each session's own mode is a live setting in its `SessionState`, and the
/// interactive channel arrives per call on the context.
#[derive(Default)]
pub struct PermissionCapability {
    default_mode: RwLock<Mode>,
}

impl PermissionCapability {
    /// The mode a session starts in: the one the last applied config names.
    #[must_use]
    pub fn default_mode(&self) -> Mode {
        *self
            .default_mode
            .read()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// The mode `ctx`'s session runs in right now. A turn reads it on every
    /// tool call, so a change mid-turn applies from the next call.
    #[must_use]
    pub fn mode(&self, ctx: &CapabilityContext) -> Mode {
        Mode::from_config_str(self.mode_setting().current(&ctx.session_state))
    }

    fn mode_setting(&self) -> LiveSetting {
        LiveSetting::new(
            MODE_SETTING,
            Mode::ALL.into_iter().map(Mode::as_str).collect(),
            self.default_mode().as_str(),
        )
    }
}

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
        "Approval gate"
    }

    fn group(&self) -> capabilities_core::CapabilityGroup {
        capabilities_core::CapabilityGroup::Core
    }

    fn locked(&self) -> bool {
        true
    }

    /// Seed the default mode from config. A session that chose its own mode
    /// keeps it; the others follow the new default.
    fn configure(&self, cfg: &config::Config) {
        *self
            .default_mode
            .write()
            .unwrap_or_else(PoisonError::into_inner) = cfg.default_permission_mode();
    }

    /// Default config: the starting permission mode. Materialized into
    /// `capabilities.permission.configurations.mode` at boot.
    fn default_config(&self) -> serde_json::Map<String, Value> {
        let mut m = serde_json::Map::new();
        m.insert(
            MODE_SETTING.to_string(),
            Value::String(Mode::Default.as_str().to_string()),
        );
        m
    }

    fn live_settings(&self) -> Vec<LiveSetting> {
        vec![self.mode_setting()]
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
        let mode = self.mode(ctx);
        // A call the user allowed for this session runs without asking, and
        // without the auto-mode classifier's request.
        if mode != Mode::Bypass && session_rules::allows(ctx, tool_name, args) {
            return ToolGate::Allow;
        }
        match mode {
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
/// the caller's decision on a follow-up run. An allow for the session keeps
/// the rule that covers the call (`session_rules`).
async fn ask_user(ctx: &CapabilityContext, tool_name: &str, args: &Value) -> ToolGate {
    match ctx
        .approval
        .approve(tool_name, args, &ctx.tool_call_id)
        .await
    {
        ApprovalDecision::Allow => ToolGate::Allow,
        ApprovalDecision::AllowForSession => {
            session_rules::keep(ctx, tool_name, args);
            ToolGate::Allow
        }
        ApprovalDecision::Deny(reason) => ToolGate::Deny(reason),
        ApprovalDecision::Defer => ToolGate::Defer,
    }
}

/// Build the permission capability for the registry.
#[must_use]
pub fn register() -> Arc<dyn Capability> {
    Arc::new(PermissionCapability::default())
}

#[cfg(test)]
mod tests {
    use super::*;
    use capabilities_core::DeniedApproval;
    use model::ApprovalProvider;
    use std::sync::atomic::{AtomicUsize, Ordering};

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

    /// Put `ctx`'s session in `mode`, as `SetSessionSetting` does.
    fn in_mode(ctx: &CapabilityContext, mode: Mode) {
        ctx.session_state
            .set_live_setting(MODE_SETTING, mode.as_str());
    }

    #[test]
    fn configure_seeds_the_default_mode_and_a_chosen_mode_wins() {
        let mut cfg = config::Config::default();
        cfg.set_permission_mode("bypass");
        assert_eq!(cfg.permission_mode().as_deref(), Some("bypass"));
        let permission = PermissionCapability::default();
        let (fresh, chosen) = (CapabilityContext::detached(), CapabilityContext::detached());
        in_mode(&chosen, Mode::Auto);

        permission.configure(&cfg);

        assert_eq!(permission.default_mode(), Mode::Bypass);
        assert_eq!(
            permission.mode(&fresh),
            Mode::Bypass,
            "no choice: the default"
        );
        assert_eq!(
            permission.mode(&chosen),
            Mode::Auto,
            "a session's choice stays"
        );
        let declared = permission.live_settings();
        assert_eq!(declared.len(), 1);
        assert_eq!(declared[0].name, MODE_SETTING);
        assert_eq!(declared[0].default, "bypass");
        assert_eq!(declared[0].values, ["default", "auto", "bypass"]);
    }

    /// Two sessions of one capability keep their own mode: one in `bypass`
    /// runs a write, the other still asks.
    #[tokio::test]
    async fn two_sessions_keep_their_own_mode() {
        let permission = PermissionCapability::default();
        let (bypass_asked, default_asked) =
            (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        let bypassed = ctx_with(Arc::new(CountingApproval {
            calls: bypass_asked.clone(),
        }));
        let asking = ctx_with(Arc::new(CountingApproval {
            calls: default_asked.clone(),
        }));
        in_mode(&bypassed, Mode::Bypass);
        for ctx in [&bypassed, &asking] {
            let gate = permission
                .before_tool_interactive(ctx, "write", false, &mut serde_json::json!({}))
                .await;
            assert!(matches!(gate, ToolGate::Allow));
        }
        assert_eq!(bypass_asked.load(Ordering::SeqCst), 0, "bypass never asks");
        assert_eq!(
            default_asked.load(Ordering::SeqCst),
            1,
            "the other still asks"
        );
    }

    /// An approval channel that answers every ask with `AllowForSession`
    /// and records the commands it was asked about.
    struct AllowingForSession {
        asked: Arc<std::sync::Mutex<Vec<String>>>,
    }

    #[async_trait]
    impl ApprovalProvider for AllowingForSession {
        async fn approve(&self, _tool: &str, args: &Value, _call_id: &str) -> ApprovalDecision {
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
        in_mode(&ctx, Mode::Default);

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

        // Auto mode: the rule answers before the classifier is asked.
        let classifier = Arc::new(AtomicUsize::new(0));
        let mut auto = ctx.clone();
        auto.model = Some(Arc::new(ScriptedModel {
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
        ctx.session_state.clear();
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
        ctx.call_decision = Some(Decision::Deny {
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
        assert!(matches!(gate, ToolGate::Deny(reason) if reason == "not now"));
    }

    #[tokio::test]
    async fn read_only_tool_never_asks() {
        let calls = Arc::new(AtomicUsize::new(0));
        let ctx = ctx_with(Arc::new(CountingApproval {
            calls: calls.clone(),
        }));
        in_mode(&ctx, Mode::Default);
        let gate = PermissionCapability::default()
            .before_tool_interactive(&ctx, "read", true, &mut serde_json::json!({}))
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
        in_mode(&ctx, Mode::Default);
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
        let ctx = ctx_with(Arc::new(CountingApproval {
            calls: calls.clone(),
        }));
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
        let approvals = Arc::new(AtomicUsize::new(0));
        let classifier = Arc::new(AtomicUsize::new(0));
        let ctx = auto_ctx("ALLOW", approvals.clone(), classifier.clone());
        in_mode(&ctx, Mode::Auto);
        let gate = PermissionCapability::default()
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
    }

    #[tokio::test]
    async fn auto_mode_falls_back_to_asking_on_ask_or_garbage() {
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
            in_mode(&ctx, Mode::Auto);
            let gate = PermissionCapability::default()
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
            .before_tool_interactive(&ctx, "read", true, &mut serde_json::json!({}))
            .await;
        assert!(matches!(gate, ToolGate::Allow));
        assert_eq!(classifier.load(Ordering::SeqCst), 0);
        assert_eq!(approvals.load(Ordering::SeqCst), 0);
    }

    /// No model on the context (detached / dry-run) → the ask path, exactly as
    /// `Default` would behave. Never an unprompted allow.
    #[tokio::test]
    async fn auto_mode_without_a_model_asks() {
        let approvals = Arc::new(AtomicUsize::new(0));
        let ctx = ctx_with(Arc::new(CountingApproval {
            calls: approvals.clone(),
        }));
        in_mode(&ctx, Mode::Auto);
        let gate = PermissionCapability::default()
            .before_tool_interactive(&ctx, "bash", false, &mut serde_json::json!({}))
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
        ctx.model = Some(Arc::new(HangingModel));
        in_mode(&ctx, Mode::Auto);
        let gate = PermissionCapability::default()
            .before_tool_interactive(&ctx, "bash", false, &mut serde_json::json!({}))
            .await;
        assert!(matches!(gate, ToolGate::Allow));
        assert_eq!(
            approvals.load(Ordering::SeqCst),
            1,
            "timeout must fall back to the prompt"
        );
    }

    #[tokio::test]
    async fn writable_without_handler_defers() {
        // The detached context's approval channel defers: nobody can be asked.
        let ctx = CapabilityContext::detached();
        in_mode(&ctx, Mode::Default);
        let gate = PermissionCapability::default()
            .before_tool_interactive(&ctx, "bash", false, &mut serde_json::json!({}))
            .await;
        assert!(matches!(gate, ToolGate::Defer));
    }

    #[tokio::test]
    async fn writable_with_a_deny_all_handler_denies() {
        let ctx = ctx_with(Arc::new(DeniedApproval));
        in_mode(&ctx, Mode::Default);
        let gate = PermissionCapability::default()
            .before_tool_interactive(&ctx, "bash", false, &mut serde_json::json!({}))
            .await;
        assert!(matches!(gate, ToolGate::Deny(_)));
    }

    #[tokio::test]
    async fn an_approve_decision_allows_without_asking() {
        let asked = Arc::new(AtomicUsize::new(0));
        let mut ctx = ctx_with(Arc::new(CountingApproval {
            calls: asked.clone(),
        }));
        in_mode(&ctx, Mode::Default);
        for decision in [
            Decision::Approve,
            Decision::ApproveWith {
                args: serde_json::json!({"command": "ls"}),
            },
        ] {
            ctx.call_decision = Some(decision);
            let gate = PermissionCapability::default()
                .before_tool_interactive(&ctx, "bash", false, &mut serde_json::json!({}))
                .await;
            assert!(matches!(gate, ToolGate::Allow));
        }
        assert_eq!(asked.load(Ordering::SeqCst), 0, "a decision is the answer");
    }

    #[tokio::test]
    async fn a_deny_decision_wins_over_bypass_and_read_only() {
        let mut ctx = CapabilityContext::detached();
        ctx.call_decision = Some(Decision::Deny {
            reason: "not that file".into(),
        });
        in_mode(&ctx, Mode::Bypass);
        for read_only in [false, true] {
            let gate = PermissionCapability::default()
                .before_tool_interactive(&ctx, "bash", read_only, &mut serde_json::json!({}))
                .await;
            assert!(
                matches!(&gate, ToolGate::Deny(reason) if reason == "not that file"),
                "read_only={read_only}"
            );
        }
    }
}
