//! A capability's entry under `capabilities:`, and a canonical tool's switch
//! under `tools:`.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CapabilityEntry {
    #[serde(default = "bool_true")]
    pub enabled: bool,
    #[serde(default)]
    pub configurations: HashMap<String, serde_json::Value>,
}

fn bool_true() -> bool {
    true
}

/// A canonical tool switched on or off by its name, under `tools:`
/// (`tools: { web_search: { enabled: false } }`): off, the tool is served by
/// nobody, not even a plugin that aliases the name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolSwitch {
    #[serde(default = "bool_true")]
    pub enabled: bool,
}

impl Default for CapabilityEntry {
    fn default() -> Self {
        Self {
            enabled: true,
            configurations: HashMap::new(),
        }
    }
}
