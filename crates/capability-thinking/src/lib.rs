//! Thinking capability — injects the configured reasoning effort into each model
//! request via the `before_request` lifecycle hook.
//!
//! Reasoning effort differs per provider (Anthropic `output_config.effort`,
//! `OpenAI` `reasoning_effort`), so the level is held **per provider** as
//! process-global state (the `effort` module), seeded from config at startup
//! and switched live by `/thinking` — no agent rebuild, exactly like the
//! permission mode. The data plane (the provider-native value carried on
//! [`model::CompletionRequest::thinking`], each provider's wire mapping,
//! streamed thinking output, scrollback rendering) stays in the
//! model/provider/CLI layers; this capability only owns the control plane.

mod config_access;
mod effort;

pub use config_access::{ThinkingConfigExt, DEFAULT_THINKING};
pub use effort::{current_effort, current_level, set_level};

use std::sync::Arc;

use async_trait::async_trait;
use capabilities_core::{Capability, CapabilityContext, RequestEdit, StatusRow};
use model::Provider;

/// The reasoning-effort capability. Stateless: the per-provider level lives in
/// the process-global `effort` state; `before_request` reads the one for the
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
                serde_json::Value::String(DEFAULT_THINKING.into()),
            );
        }
        m
    }

    /// Set this request's reasoning effort from the current level for the
    /// request's PROVIDER, which the context carries verbatim from the model
    /// (`Model::system`). Deriving it from `ctx.model_name` instead was wrong
    /// twice over: that field is the BARE name, so a local-server id containing
    /// a colon (`qwen2.5-14b-instruct-generic-gpu:4`) parsed its own prefix as a
    /// provider and failed, while a colon-free bare name silently fell back to
    /// Anthropic and applied ANTHROPIC's level to an `OpenAI` request. An unknown
    /// provider now sends no effort rather than guessing one. When the
    /// capability is disabled it isn't loaded, so effort stays `None` (off).
    async fn before_request(&self, ctx: &CapabilityContext, edit: &mut RequestEdit<'_>) {
        *edit.thinking = ctx.provider.and_then(current_effort);
    }

    /// The live level for the active provider (what `/thinking` last set),
    /// which is what `before_request` will send. No provider, no row.
    fn status_rows(&self, ctx: &CapabilityContext) -> Vec<StatusRow> {
        ctx.provider
            .map(|provider| vec![StatusRow::new("reasoning", current_level(provider))])
            .unwrap_or_default()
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

    #[test]
    fn status_row_reports_the_live_level_for_the_active_provider() {
        let _g = effort::LEVEL_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        set_level(Provider::OpenAi, "high");
        let mut ctx = CapabilityContext::detached();
        ctx.provider = Some(Provider::OpenAi);
        assert_eq!(
            ThinkingCapability.status_rows(&ctx),
            vec![StatusRow::new("reasoning", "high")]
        );

        ctx.provider = None;
        assert!(ThinkingCapability.status_rows(&ctx).is_empty());
        set_level(Provider::OpenAi, "low"); // restore
    }

    #[tokio::test]
    async fn before_request_sets_effort_from_provider_level() {
        let _g = effort::LEVEL_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        set_level(Provider::Anthropic, "xhigh");
        let mut ctx = CapabilityContext::detached();
        ctx.model_name = "claude-x".into();
        ctx.provider = Some(Provider::Anthropic);
        assert_eq!(effort_for(&ctx).await, Some("xhigh".to_string()));
        set_level(Provider::Anthropic, "low"); // restore
    }

    /// Regression: the provider came from parsing `ctx.model_name`, which is the
    /// BARE model name. Local-server ids carry their own colon
    /// (`qwen2.5-14b-instruct-generic-gpu:4`), so the prefix parse read
    /// `qwen2.5-14b-instruct-generic-gpu` as a provider and PANICKED inside the
    /// hook — swallowed, so effort silently never shipped while the status bar
    /// still advertised a level.
    #[tokio::test]
    async fn colon_bearing_local_model_name_uses_the_reported_provider() {
        let _g = effort::LEVEL_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        set_level(Provider::OpenAi, "low");
        let mut ctx = CapabilityContext::detached();
        ctx.model_name = "qwen2.5-14b-instruct-generic-gpu:4".into();
        ctx.provider = Some(Provider::OpenAi);
        assert_eq!(effort_for(&ctx).await, Some("low".to_string()));
    }

    /// Regression: a colon-FREE bare name fell through `Provider::parse`'s
    /// default arm to Anthropic, so an `OpenAI` request was sent ANTHROPIC's
    /// configured level — and an Anthropic-only value like `max` would have
    /// failed the request outright.
    #[tokio::test]
    async fn openai_request_never_picks_up_the_anthropic_level() {
        let _g = effort::LEVEL_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        set_level(Provider::Anthropic, "max"); // Anthropic-only value
        set_level(Provider::OpenAi, "xhigh");
        let mut ctx = CapabilityContext::detached();
        ctx.model_name = "some-local-model".into(); // no colon, no prefix
        ctx.provider = Some(Provider::OpenAi);
        assert_eq!(effort_for(&ctx).await, Some("xhigh".to_string()));
        set_level(Provider::Anthropic, "low"); // restore
    }

    /// An unknown provider must send NO effort rather than guess one.
    #[tokio::test]
    async fn unknown_provider_sends_no_effort() {
        let _g = effort::LEVEL_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        set_level(Provider::Anthropic, "max");
        let ctx = CapabilityContext::detached(); // provider: None
        assert_eq!(effort_for(&ctx).await, None);
        set_level(Provider::Anthropic, "low"); // restore
    }

    /// Run `before_request` and report the effort it wrote onto the request.
    async fn effort_for(ctx: &CapabilityContext) -> Option<String> {
        let mut messages = Vec::new();
        let mut suffix = String::new();
        let mut tools = Vec::new();
        let mut thinking = None;
        let mut edit = RequestEdit {
            messages: &mut messages,
            system_suffix: &mut suffix,
            tool_defs: &mut tools,
            thinking: &mut thinking,
        };
        ThinkingCapability.before_request(ctx, &mut edit).await;
        thinking
    }

    #[test]
    fn thinking_is_locked() {
        assert!(ThinkingCapability.locked());
    }

    #[test]
    fn config_access_owns_the_default_and_keeps_providers_independent() {
        let mut cfg = config::Config::default();
        assert_eq!(cfg.thinking_effort("anthropic"), DEFAULT_THINKING);
        assert_eq!(cfg.thinking_effort("openai"), DEFAULT_THINKING);

        cfg.set_thinking_effort("openai", "xhigh");

        assert_eq!(cfg.thinking_effort("openai"), "xhigh");
        assert_eq!(cfg.thinking_effort("anthropic"), DEFAULT_THINKING);
    }
}
