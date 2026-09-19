//! Thinking-owned access to the generic capability configuration document.

/// Default effort level when a provider has no persisted thinking setting.
/// `low` is accepted by every supported provider.
pub const DEFAULT_THINKING: &str = "low";

/// Thinking-specific configuration access layered over [`config::Config`]'s
/// generic capability configuration primitives.
pub trait ThinkingConfigExt {
    /// Read a provider's effort, falling back to [`DEFAULT_THINKING`].
    fn thinking_effort(&self, provider: &str) -> String;

    /// Persist a provider's effort in the thinking capability configuration.
    fn set_thinking_effort(&mut self, provider: &str, level: &str);
}

impl ThinkingConfigExt for config::Config {
    fn thinking_effort(&self, provider: &str) -> String {
        self.capability_config_str("thinking", provider, DEFAULT_THINKING)
    }

    fn set_thinking_effort(&mut self, provider: &str, level: &str) {
        self.set_capability_config_str("thinking", provider, level);
    }
}
