//! Thinking capability — injects the configured reasoning effort into each model
//! request via the `before_request` lifecycle hook.
//!
//! Reasoning effort differs per provider (Anthropic `output_config.effort`,
//! `OpenAI` `reasoning_effort`), so the level is held **per provider** as
//! process-global state (see [`effort`]), seeded from config at startup and
//! switched live by `/thinking` — no agent rebuild, exactly like the permission
//! mode. The data plane (the [`model::Effort`] type, each provider's wire
//! mapping, streamed thinking output, scrollback rendering) stays in the
//! model/provider/CLI layers; this capability only owns the control plane.

mod effort;

pub use effort::{current_effort, current_level, provider_of, set_level, DEFAULT_LEVEL};

use std::sync::Arc;

use async_trait::async_trait;
use capabilities_core::{Capability, CapabilityContext, RequestEdit};
use model::Provider;

/// The reasoning-effort capability. Stateless: the per-provider level lives in
/// the process-global [`effort`] state; `before_request` reads the one for the
/// request's provider.
pub struct ThinkingCapability;

#[async_trait]
impl Capability for ThinkingCapability {
    fn name(&self) -> &'static str {
        "thinking"
    }

    fn description(&self) -> &'static str {
        "Reasoning effort controls."
    }

    fn locked(&self) -> bool {
        true
    }

    fn configure(&self, cfg: &config::Config) {
        for provider in Provider::ALL {
            set_level(provider, &cfg.thinking_effort(provider.as_str()));
        }
    }

    /// Default config: a per-provider effort level, materialized into
    /// `capabilities.thinking.configurations.<provider>` at boot. `low` is the
    /// value both providers accept.
    fn default_config(&self) -> serde_json::Map<String, serde_json::Value> {
        let mut m = serde_json::Map::new();
        for p in Provider::ALL {
            m.insert(
                p.as_str().to_string(),
                serde_json::Value::String(DEFAULT_LEVEL.into()),
            );
        }
        m
    }

    /// Set this request's reasoning effort from the current level for the
    /// request's PROVIDER (derived from `ctx.model_name`). When the capability
    /// is disabled it isn't loaded, so effort stays `None` (off) — no
    /// special-casing needed.
    async fn before_request(&self, ctx: &CapabilityContext, edit: &mut RequestEdit<'_>) {
        let provider = provider_of(&ctx.model_name);
        *edit.thinking = current_effort(provider);
    }
}

/// Build the thinking capability for the registry.
#[must_use]
pub fn register() -> Arc<dyn Capability> {
    Arc::new(ThinkingCapability)
}

#[cfg(test)]
// The test lock is intentionally held across `.await` to serialize tests that
// mutate the process-global thinking level.
#[allow(clippy::await_holding_lock)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn before_request_sets_effort_from_provider_level() {
        let _g = effort::LEVEL_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        set_level(Provider::Anthropic, "xhigh");
        let cap = ThinkingCapability;
        let mut ctx = CapabilityContext::detached();
        ctx.model_name = "anthropic:claude-x".into();
        let mut messages = Vec::new();
        let mut suffix = String::new();
        let mut tools = Vec::new();
        let mut thinking = None;
        {
            let mut edit = RequestEdit {
                messages: &mut messages,
                system_suffix: &mut suffix,
                tool_defs: &mut tools,
                thinking: &mut thinking,
            };
            cap.before_request(&ctx, &mut edit).await;
        }
        assert_eq!(thinking, Some("xhigh".to_string()));
        set_level(Provider::Anthropic, "low"); // restore
    }

    #[test]
    fn thinking_is_locked() {
        assert!(ThinkingCapability.locked());
    }
}
