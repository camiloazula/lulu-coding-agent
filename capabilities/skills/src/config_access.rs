//! Skills-owned access to the generic capability configuration document.

use std::collections::{HashMap, HashSet};

const CAPABILITY_ID: &str = "skills";
const TRUST_MODE_KEY: &str = "trust_project_skills";
const TRUSTED_PINS_KEY: &str = "trusted";
const OFF_KEY: &str = "off";

/// Skills-specific configuration access layered over [`config::Config`]'s
/// generic capability configuration primitives.
pub trait SkillsConfigExt {
    /// Read the project-skill trust mode, if one was configured.
    fn skills_trust_mode(&self) -> Option<String>;

    /// Read durable `"{workspace}:{name}" -> "sha256hex"` skill pins.
    fn skills_trusted_pins(&self) -> HashMap<String, String>;

    /// Persist a durable project-skill content pin.
    fn set_skill_trust_pin(&mut self, key: impl Into<String>, hash: impl Into<String>);

    /// Remove a durable project-skill content pin.
    fn remove_skill_trust_pin(&mut self, key: &str);

    /// The skills turned off, by their switch key
    /// ([`crate::trust::switch_key`]); a skill not named is on.
    fn skills_off(&self) -> HashSet<String>;

    /// Turn the skill with switch key `key` on or off. The list keeps its
    /// order and holds a key once; an empty list is removed.
    fn set_skill_on(&mut self, key: &str, on: bool);
}

impl SkillsConfigExt for config::Config {
    fn skills_trust_mode(&self) -> Option<String> {
        self.capabilities
            .get(CAPABILITY_ID)
            .and_then(|entry| entry.configurations.get(TRUST_MODE_KEY))
            .and_then(serde_json::Value::as_str)
            .map(String::from)
    }

    fn skills_trusted_pins(&self) -> HashMap<String, String> {
        self.capabilities
            .get(CAPABILITY_ID)
            .and_then(|entry| entry.configurations.get(TRUSTED_PINS_KEY))
            .and_then(serde_json::Value::as_object)
            .map(|pins| {
                pins.iter()
                    .filter_map(|(key, value)| {
                        value.as_str().map(|hash| (key.clone(), hash.to_string()))
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    fn set_skill_trust_pin(&mut self, key: impl Into<String>, hash: impl Into<String>) {
        let entry = self
            .capabilities
            .entry(CAPABILITY_ID.to_string())
            .or_default();
        let trusted = entry
            .configurations
            .entry(TRUSTED_PINS_KEY.to_string())
            .or_insert_with(|| serde_json::Value::Object(serde_json::Map::new()));
        if !trusted.is_object() {
            *trusted = serde_json::Value::Object(serde_json::Map::new());
        }
        if let Some(pins) = trusted.as_object_mut() {
            pins.insert(key.into(), serde_json::Value::String(hash.into()));
        }
    }

    fn remove_skill_trust_pin(&mut self, key: &str) {
        if let Some(pins) = self
            .capabilities
            .get_mut(CAPABILITY_ID)
            .and_then(|entry| entry.configurations.get_mut(TRUSTED_PINS_KEY))
            .and_then(serde_json::Value::as_object_mut)
        {
            pins.remove(key);
        }
    }

    fn skills_off(&self) -> HashSet<String> {
        self.capabilities
            .get(CAPABILITY_ID)
            .and_then(|entry| entry.configurations.get(OFF_KEY))
            .and_then(serde_json::Value::as_array)
            .map(|keys| {
                keys.iter()
                    .filter_map(serde_json::Value::as_str)
                    .map(String::from)
                    .collect()
            })
            .unwrap_or_default()
    }

    fn set_skill_on(&mut self, key: &str, on: bool) {
        if on && !self.skills_off().contains(key) {
            // Nothing to take off the list: leave the config as it is.
            return;
        }
        let entry = self
            .capabilities
            .entry(CAPABILITY_ID.to_string())
            .or_default();
        let mut keys: Vec<String> = entry
            .configurations
            .get(OFF_KEY)
            .and_then(serde_json::Value::as_array)
            .map(|keys| {
                keys.iter()
                    .filter_map(serde_json::Value::as_str)
                    .map(String::from)
                    .collect()
            })
            .unwrap_or_default();
        keys.retain(|held| held != key);
        if !on {
            keys.push(key.to_string());
        }
        if keys.is_empty() {
            entry.configurations.remove(OFF_KEY);
        } else {
            entry.configurations.insert(
                OFF_KEY.to_string(),
                serde_json::Value::Array(keys.into_iter().map(serde_json::Value::String).collect()),
            );
        }
    }
}
