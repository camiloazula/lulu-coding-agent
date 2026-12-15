use serde::{Deserialize, Serialize};

/// How the agent's turn is bounded (`agent:` in the config).
///
/// Every field is `Option`, so an unset value is omitted from the file and the
/// merge can tell "set" from "left out"; read the effective value with the
/// accessor. The section is the user's own: a repository's config cannot raise
/// what a turn may cost (the project merge drops it).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentSettings {
    /// How many steps (requests to the model) one turn may take before it is
    /// asked to report what it did and ends. Unset is the agent's own default
    /// (100); `0` is read as unset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_iterations: Option<u32>,
}

impl AgentSettings {
    /// The iteration limit the config sets, when it sets one.
    #[must_use]
    pub fn max_iterations(&self) -> Option<u32> {
        self.max_iterations.filter(|steps| *steps > 0)
    }
}
