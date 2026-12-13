//! Redaction capability — the controls around the `redaction` engine.
//!
//! The engine (the guard-backed scrub, `scrub_text`, the request-boundary scrub and
//! `RedactingModel`) lives in the `redaction` SDK library, which the run loop
//! calls directly: every request is scrubbed whether or not this capability
//! is registered. What stays here is what a client chooses:
//!
//! - the config (`entropy`, `phone`), seeded into the engine at boot;
//! - the `after_tool` hook, which scrubs a tool result before it enters
//!   context and history (registered before `grounding`, so grounding reads
//!   the scrubbed text).

use std::sync::Arc;

use async_trait::async_trait;
use capabilities_core::{Capability, CapabilityContext, CapabilityKind, Hooks, ToolResultHooks};

pub struct RedactionCapability {}

impl Capability for RedactionCapability {
    fn name(&self) -> &'static str {
        ID
    }

    fn kind(&self) -> CapabilityKind {
        CapabilityKind::Mandatory
    }

    fn description(&self) -> &'static str {
        "Scrubs secrets from tool output"
    }

    fn group(&self) -> capabilities_core::CapabilityGroup {
        capabilities_core::CapabilityGroup::Core
    }

    fn configure(&self, cfg: &config::Config) {
        configure_from(cfg);
    }

    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    fn default_config(&self) -> serde_json::Map<String, serde_json::Value> {
        // Entropy is opt-in (it garbles a coding agent's code/hashes); the
        // structured rules are always on.
        let mut m = serde_json::Map::new();
        m.insert("entropy".into(), serde_json::Value::String("false".into()));
        m.insert("phone".into(), serde_json::Value::String("false".into()));
        m
    }

    fn hooks(&self) -> Hooks<'_> {
        Hooks {
            results: Some(self),
            ..Hooks::none()
        }
    }
}

#[async_trait]
impl ToolResultHooks for RedactionCapability {
    async fn after_tool(
        &self,
        _ctx: &CapabilityContext,
        name: &str,
        _args: &serde_json::Value,
        result: &mut String,
    ) {
        let hits = redaction::scrub_text(result);
        if hits > 0 {
            tracing::debug!(
                tool = name,
                pattern_kinds = hits,
                "redacted secrets from tool result"
            );
        }
    }
}

/// Seed the engine's opt-in passes from config at boot (mirrors how
/// `thinking` seeds their process-global state).
pub fn configure_from(cfg: &config::Config) {
    redaction::set_options(redaction::Options {
        entropy: cfg.capability_config_str("redaction", "entropy", "false") == "true",
        phone: cfg.capability_config_str("redaction", "phone", "false") == "true",
    });
}

/// The name this capability registers under: what its
/// [`capabilities_core::Capability::name`] returns.
pub const ID: &str = "redaction";

/// Build the redaction capability for the registry.
#[must_use]
pub fn register() -> Arc<dyn Capability> {
    Arc::new(RedactionCapability {})
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fake_anthropic_key() -> String {
        [
            "sk-ant-api03-",
            "aB3dEf6GhIjKlM9nOpQrStUvWxYz",
            "12cD3456eF7gH8",
        ]
        .concat()
    }

    #[test]
    fn redaction_is_mandatory_not_toggleable_open_capability() {
        assert_eq!(register().kind(), CapabilityKind::Mandatory);
    }

    /// The only test in this crate that touches the engine's process-wide
    /// options, so it needs no lock; it restores the defaults either way.
    #[test]
    fn configure_seeds_the_engine_options_from_config() {
        let mut cfg = config::Config::default();
        cfg.set_capability_config_str("redaction", "phone", "true");
        cfg.set_capability_config_str("redaction", "entropy", "true");
        RedactionCapability {}.configure(&cfg);
        let seeded = redaction::options();

        configure_from(&config::Config::default());
        let defaults = redaction::options();

        assert_eq!(
            seeded,
            redaction::Options {
                entropy: true,
                phone: true
            }
        );
        assert_eq!(defaults, redaction::Options::default());
    }

    #[test]
    fn default_config_lists_both_opt_in_passes_off() {
        let defaults = RedactionCapability {}.default_config();
        assert_eq!(defaults["entropy"], "false");
        assert_eq!(defaults["phone"], "false");
    }

    #[tokio::test]
    async fn after_tool_scrubs_the_result_in_place() {
        let key = fake_anthropic_key();
        let mut result = format!("found {key} in .env");
        RedactionCapability {}
            .after_tool(
                &CapabilityContext::detached(),
                "read",
                &serde_json::Value::Null,
                &mut result,
            )
            .await;
        assert!(!result.contains(&key), "{result}");
        assert_eq!(result, "found [redacted:api_key] in .env");
    }
}
