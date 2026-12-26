//! The redaction capability: its type, `impl Capability`, its `after_tool` hook and the config
//! it seeds into the engine.

use async_trait::async_trait;
use capabilities_core::{Capability, CapabilityContext, CapabilityKind, Hooks, ToolResultHooks};

use crate::ID;

/// What a result with something taken out of it says, so that the model does
/// not take a mark for the text it stands for.
pub(crate) const HIDDEN_NOTE: &str = "part of this result was hidden from you and shows as \
     [redacted:<rule>]; the real text is still where it came from, so do not write or \
     search for the mark in its place";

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

    fn default_config(&self) -> serde_json::Map<String, serde_json::Value> {
        // Entropy is opt-in (it garbles a coding agent's code/hashes); the
        // structured rules are always on.
        let mut defaults = serde_json::Map::new();
        defaults.insert("entropy".into(), serde_json::Value::String("false".into()));
        defaults.insert("phone".into(), serde_json::Value::String("false".into()));
        defaults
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
            *result = capabilities_core::with_note(std::mem::take(result), HIDDEN_NOTE);
        }
    }
}

/// Seed the engine's opt-in passes from config at boot (mirrors how
/// `thinking` seeds their process-global state).
pub fn configure_from(cfg: &config::Config) {
    redaction::set_options(redaction::Options {
        entropy: cfg.capability_config_str(ID, "entropy", "false") == "true",
        phone: cfg.capability_config_str(ID, "phone", "false") == "true",
    });
}
