//! Permission capability — the mode-aware tool-call approval gate, as a
//! capability.
//!
//! This is the authoritative interactive gate for the agent's tool lifecycle.
//! It is a mandatory `Slot("approval")` capability, so exactly one is always
//! loaded; the run loop's fail-safe backstop denies writable tools if none is
//! present, so there is no fail-open path.
//!
//! The decision is deliberately trivial — a tool is either read-only (no
//! writes, no shell, no side effects) or it isn't:
//!
//! - read-only tool → `Allow`, in any mode.
//! - writable tool → in `Bypass`, `Allow`; in `Default`, ask the user via the
//!   interactive channel carried on [`CapabilityContext::approval`].
//!
//! The `read_only` bit is supplied per call by the run loop (from each tool's
//! [`model::Tool::read_only`] flag), so this capability holds no tool registry.

mod modes;

pub use modes::{get_mode, set_mode, Mode};

use std::sync::Arc;

use async_trait::async_trait;
use capabilities_core::{Capability, CapabilityContext, CapabilityKind, ToolGate};
use model::ApprovalDecision;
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
        // Read-only tools run without confirmation, in any mode.
        if read_only {
            return ToolGate::Allow;
        }
        match get_mode() {
            // YOLO: every writable tool runs without asking.
            Mode::Bypass => ToolGate::Allow,
            // Ask the user via the interactive channel on the context. The
            // channel denies (fail-safe) if no real handler was injected.
            Mode::Default => match ctx.approval.approve(tool_name, args).await {
                ApprovalDecision::Allow => ToolGate::Allow,
                ApprovalDecision::Deny(reason) => ToolGate::Deny(reason),
            },
        }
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
        async fn approve(&self, _tool: &str, _args: &Value) -> ApprovalDecision {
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

    #[tokio::test]
    async fn writable_without_handler_denies() {
        let _guard = MODE_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
        // The detached context's approval channel is a fail-safe deny-all.
        let ctx = ctx_with(Arc::new(DeniedApproval));
        set_mode(Mode::Default);
        let gate = PermissionCapability
            .before_tool_interactive(&ctx, "bash", false, &mut serde_json::json!({}))
            .await;
        assert!(matches!(gate, ToolGate::Deny(_)));
    }
}
