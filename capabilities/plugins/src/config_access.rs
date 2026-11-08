//! Plugins-owned access to the generic capability configuration document.
//! Config holds exceptions only: what is off and what is trusted. The folder
//! is the registry.

use std::collections::{HashMap, HashSet};

pub(crate) const CAPABILITY_ID: &str = "plugins";
const TRUSTED_PINS_KEY: &str = "trusted";
const OFF_KEY: &str = "off";
const REGISTRY_KEY: &str = "registry";

/// Plugins-specific configuration access layered over [`config::Config`]'s
/// generic capability configuration primitives.
pub trait PluginsConfigExt {
    /// Read durable `"{workspace}:{name}" -> "sha256hex"` project-plugin pins.
    fn plugins_trusted_pins(&self) -> HashMap<String, String>;

    /// Persist a durable project-plugin content pin.
    fn set_plugin_trust_pin(&mut self, key: impl Into<String>, hash: impl Into<String>);

    /// Remove a durable project-plugin content pin.
    fn remove_plugin_trust_pin(&mut self, key: &str);

    /// The plugins turned off, by their switch key
    /// ([`crate::trust::switch_key`]); a plugin not named is on.
    fn plugins_off(&self) -> HashSet<String>;

    /// The registry `lulu plugin add` and `search` read:
    /// `capabilities.plugins.configurations.registry`, a git address. `None` when it is not
    /// set (or is not text), and the compiled-in default applies. A project
    /// config cannot set it.
    fn plugins_registry(&self) -> Option<String>;

    /// Turn the plugin with switch key `key` on or off. The list keeps its
    /// order and holds a key once; an empty list is removed.
    fn set_plugin_on(&mut self, key: &str, on: bool);
}

impl PluginsConfigExt for config::Config {
    fn plugins_trusted_pins(&self) -> HashMap<String, String> {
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

    fn set_plugin_trust_pin(&mut self, key: impl Into<String>, hash: impl Into<String>) {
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

    fn remove_plugin_trust_pin(&mut self, key: &str) {
        if let Some(pins) = self
            .capabilities
            .get_mut(CAPABILITY_ID)
            .and_then(|entry| entry.configurations.get_mut(TRUSTED_PINS_KEY))
            .and_then(serde_json::Value::as_object_mut)
        {
            pins.remove(key);
        }
    }

    fn plugins_off(&self) -> HashSet<String> {
        off_keys(self).into_iter().collect()
    }

    fn plugins_registry(&self) -> Option<String> {
        self.capability_config_value(CAPABILITY_ID, REGISTRY_KEY)
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|address| !address.is_empty())
            .map(str::to_owned)
    }

    fn set_plugin_on(&mut self, key: &str, on: bool) {
        if on && !self.plugins_off().contains(key) {
            // Nothing to take off the list: leave the config as it is.
            return;
        }
        let mut keys = off_keys(self);
        keys.retain(|held| held != key);
        if !on {
            keys.push(key.to_string());
        }
        let entry = self
            .capabilities
            .entry(CAPABILITY_ID.to_string())
            .or_default();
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

/// The off list in the order the config holds it.
fn off_keys(cfg: &config::Config) -> Vec<String> {
    cfg.capabilities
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
