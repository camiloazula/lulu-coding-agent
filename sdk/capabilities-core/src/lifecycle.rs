//! What a session boundary tells a capability: what opened it, and why a
//! capability is shut down.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// What opened the session boundary.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SessionSource {
    /// A saved session is loaded.
    Resume,
    /// Every other boundary.
    New,
}

/// The boundary the dispatcher names when it shuts a capability down.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub enum SessionEndReason {
    /// lulu exits.
    #[serde(rename = "agent shutdown")]
    AgentShutdown,
    /// A rebuild drops the capability.
    #[serde(rename = "bundle rebuild")]
    BundleRebuild,
}
