use std::collections::HashMap;

use super::Config;
use model::ProviderName;
use serde_json::Value;

/// The reasoning effort a session starts at when the config names none for
/// its provider. `low` is a level every supported provider accepts.
pub const DEFAULT_EFFORT: &str = "low";

/// Where the default effort is kept: the section the `thinking` capability
/// used before effort became an SDK setting, so existing configs keep theirs.
const EFFORT_SECTION: &str = "thinking";

/// Whether a session starts with thinking `on` or `off` when the config names
/// none for its provider.
pub const DEFAULT_THINKING: &str = "on";

/// Where the saved thinking default is kept: beside the effort, in its own
/// section, one value per provider name.
const THINKING_SECTION: &str = "thinking-switch";

impl Config {
    /// The configured default reasoning effort for `provider`: one of
    /// that provider's own levels, as written (the agent validates it).
    #[must_use]
    pub fn effort(&self, provider: &ProviderName) -> String {
        self.capability_config_str(EFFORT_SECTION, provider.as_str(), DEFAULT_EFFORT)
    }

    /// Make `level` the default reasoning effort for `provider`.
    pub fn set_effort(&mut self, provider: &ProviderName, level: &str) {
        self.set_capability_config_str(EFFORT_SECTION, provider.as_str(), level);
    }

    /// Move the saved default reasoning effort of `old_provider` to `new_provider`.
    pub fn move_effort(&mut self, old_provider: &ProviderName, new_provider: &ProviderName) {
        if let Some(effort) = self
            .capability_config_value(EFFORT_SECTION, old_provider.as_str())
            .cloned()
        {
            self.set_capability_config_value(EFFORT_SECTION, new_provider.as_str(), effort);
            self.clear_effort(old_provider);
        }
    }

    /// The configured default for whether `provider`'s model thinks: `on` or
    /// `off`, as written (the agent validates it). Independent of the effort,
    /// which is kept while thinking is off.
    #[must_use]
    pub fn thinking(&self, provider: &ProviderName) -> String {
        self.capability_config_str(THINKING_SECTION, provider.as_str(), DEFAULT_THINKING)
    }

    /// Make `state` (`on` or `off`) the default for whether `provider`'s
    /// model thinks.
    pub fn set_thinking(&mut self, provider: &ProviderName, state: &str) {
        self.set_capability_config_str(THINKING_SECTION, provider.as_str(), state);
    }

    /// Move the saved thinking default of `old_provider` to `new_provider`.
    pub fn move_thinking(&mut self, old_provider: &ProviderName, new_provider: &ProviderName) {
        if let Some(state) = self
            .capability_config_value(THINKING_SECTION, old_provider.as_str())
            .cloned()
        {
            self.set_capability_config_value(THINKING_SECTION, new_provider.as_str(), state);
            self.clear_thinking(old_provider);
        }
    }

    /// Forget the thinking default `provider` had (it was deleted).
    pub fn clear_thinking(&mut self, provider: &ProviderName) {
        self.remove_capability_config(THINKING_SECTION, provider.as_str());
    }

    /// Forget the default reasoning effort `provider` had (it was deleted: one
    /// added later under the same name starts fresh).
    pub fn clear_effort(&mut self, provider: &ProviderName) {
        self.remove_capability_config(EFFORT_SECTION, provider.as_str());
    }

    pub fn capability_config_str(&self, capability: &str, key: &str, fallback: &str) -> String {
        self.capabilities
            .get(capability)
            .and_then(|entry| entry.configurations.get(key))
            .and_then(|value| value.as_str())
            .unwrap_or(fallback)
            .to_string()
    }

    pub fn set_capability_config_str(&mut self, capability: &str, key: &str, value: &str) {
        self.set_capability_config_value(capability, key, Value::String(value.to_string()));
    }

    #[must_use]
    pub fn capability_config_value(&self, capability: &str, key: &str) -> Option<&Value> {
        self.capabilities
            .get(capability)
            .and_then(|entry| entry.configurations.get(key))
    }

    pub fn set_capability_config_value(&mut self, capability: &str, key: &str, value: Value) {
        self.capabilities
            .entry(capability.to_string())
            .or_default()
            .configurations
            .insert(key.to_string(), value);
    }

    pub fn remove_capability_config(&mut self, capability: &str, key: &str) {
        if let Some(entry) = self.capabilities.get_mut(capability) {
            entry.configurations.remove(key);
        }
    }

    #[must_use]
    pub fn capabilities_active(&self) -> bool {
        self.capabilities_active.unwrap_or(true)
    }

    pub fn capability_enabled(&self, name: &str) -> bool {
        self.capabilities_active()
            && self
                .capabilities
                .get(name)
                .is_none_or(|entry| entry.enabled)
    }

    pub fn capability_slots(&self) -> &HashMap<String, String> {
        &self.capability_slots
    }

    pub fn set_capability_slot(&mut self, slot: impl Into<String>, name: impl Into<String>) {
        self.capability_slots.insert(slot.into(), name.into());
    }
}
