//! Skills-owned access to the generic capability configuration document.

use std::collections::{HashMap, HashSet};

use crate::folders::same_folder;

const CAPABILITY_ID: &str = crate::ID;
const TRUST_MODE_KEY: &str = "trust_project_skills";
const TRUSTED_PINS_KEY: &str = "trusted";
const OFF_KEY: &str = "off";
const FOLDERS_KEY: &str = "folders";

/// One entry of the user's `folders` list: a skills folder, spelled as
/// [`crate::folders::FolderPath`] spells it, and whether it is read. An entry
/// of a convention's folder is the user's switch of its default; any other is
/// a folder the user added.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderSetting {
    pub path: String,
    pub on: bool,
}

impl FolderSetting {
    fn from_value(value: &serde_json::Value) -> Option<Self> {
        Some(Self {
            path: value.get("path")?.as_str()?.to_string(),
            on: value.get("on")?.as_bool()?,
        })
    }

    fn to_value(&self) -> serde_json::Value {
        serde_json::json!({ "path": self.path, "on": self.on })
    }
}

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

    /// The `folders` list, in config order. An entry that is not a path with
    /// a switch is skipped.
    fn skills_folders(&self) -> Vec<FolderSetting>;

    /// Set the switch of the folder `path`: its entry changes in place, and
    /// a folder with none gets one at the end. An entry is of `path` when it
    /// spells the same folder.
    fn set_skill_folder(&mut self, path: &str, on: bool);

    /// Take the entry of the folder `path` away; an emptied list removes the
    /// key.
    fn remove_skill_folder(&mut self, path: &str);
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

    fn skills_folders(&self) -> Vec<FolderSetting> {
        self.capabilities
            .get(CAPABILITY_ID)
            .and_then(|entry| entry.configurations.get(FOLDERS_KEY))
            .and_then(serde_json::Value::as_array)
            .map(|entries| {
                entries
                    .iter()
                    .filter_map(FolderSetting::from_value)
                    .collect()
            })
            .unwrap_or_default()
    }

    fn set_skill_folder(&mut self, path: &str, on: bool) {
        let setting = FolderSetting {
            path: path.to_string(),
            on,
        };
        let entry = self
            .capabilities
            .entry(CAPABILITY_ID.to_string())
            .or_default();
        let mut entries: Vec<serde_json::Value> = entry
            .configurations
            .get(FOLDERS_KEY)
            .and_then(serde_json::Value::as_array)
            .cloned()
            .unwrap_or_default();
        let held = entries.iter_mut().find(|held| {
            FolderSetting::from_value(held).is_some_and(|held| same_folder(&held.path, path))
        });
        match held {
            Some(held) => *held = setting.to_value(),
            None => entries.push(setting.to_value()),
        }
        entry
            .configurations
            .insert(FOLDERS_KEY.to_string(), serde_json::Value::Array(entries));
    }

    fn remove_skill_folder(&mut self, path: &str) {
        let Some(entry) = self.capabilities.get_mut(CAPABILITY_ID) else {
            return;
        };
        let Some(entries) = entry
            .configurations
            .get_mut(FOLDERS_KEY)
            .and_then(serde_json::Value::as_array_mut)
        else {
            return;
        };
        entries.retain(|held| {
            !FolderSetting::from_value(held).is_some_and(|held| same_folder(&held.path, path))
        });
        if entries.is_empty() {
            entry.configurations.remove(FOLDERS_KEY);
        }
    }
}
