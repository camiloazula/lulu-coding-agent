//! What discovery finds on the servers: their tools, and the aliases that
//! serve a canonical name.

use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct DiscoveredTool {
    /// The server's id, which every call is made by.
    pub(crate) server: String,
    /// The name the model is shown for the server ([`names::ServerNames`](crate::names::ServerNames)).
    pub(crate) server_name: String,
    pub(crate) original_name: String,
    pub(crate) exposed_name: String,
    /// Whether the clamp cut the exposed name: a name that is whole is the
    /// tool's own, and a cut one gives way to it when the two meet.
    #[serde(skip)]
    pub(crate) clamped: bool,
    /// The name the tool has when no server displaces its server's name, when
    /// that is not `exposed_name` (`ServerNames::home`).
    #[serde(skip)]
    pub(crate) home_name: Option<String>,
    /// Whether the clamp cut `home_name`: the home name is shorter than the
    /// exposed one, so it can be whole where the exposed one is cut.
    #[serde(skip)]
    pub(crate) home_clamped: bool,
    pub(crate) description: String,
    pub(crate) parameters: Value,
    pub(crate) read_only: bool,
}

/// A plugin's alias whose tool its server lists: published to the model
/// under the canonical name, with the contract's text, schema and flags.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PublishedAlias {
    /// The server's id (`<plugin>/<server>`).
    pub(crate) server: String,
    pub(crate) alias: capabilities_core::ToolAlias,
}

/// What one discovery found: the servers' tools, the aliases that serve a
/// canonical name, what each server's aliases say on its row, and why each
/// server that failed did.
#[derive(Debug, Clone, Default)]
pub(crate) struct Inventory {
    pub(crate) tools: Vec<DiscoveredTool>,
    pub(crate) aliases: Vec<PublishedAlias>,
    /// By server id: `serves web_search`, `web_search: tool not found: <tool>`.
    pub(crate) alias_notes: std::collections::BTreeMap<String, Vec<String>>,
    pub(crate) errors: std::collections::BTreeMap<String, String>,
}
