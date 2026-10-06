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

impl Config {
    /// The configured default reasoning effort for `provider`: `off` or one of
    /// that provider's own levels, as written (the agent validates it).
    #[must_use]
    pub fn effort(&self, provider: &ProviderName) -> String {
        self.capability_config_str(EFFORT_SECTION, provider.as_str(), DEFAULT_EFFORT)
    }

    /// Make `level` the default reasoning effort for `provider`.
    pub fn set_effort(&mut self, provider: &ProviderName, level: &str) {
        self.set_capability_config_str(EFFORT_SECTION, provider.as_str(), level);
    }

    /// Move the saved default reasoning effort of `old` to `new`.
    pub fn move_effort(&mut self, old: &ProviderName, new: &ProviderName) {
        if let Some(effort) = self
            .capability_config_value(EFFORT_SECTION, old.as_str())
            .cloned()
        {
            self.set_capability_config_value(EFFORT_SECTION, new.as_str(), effort);
            self.clear_effort(old);
        }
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
