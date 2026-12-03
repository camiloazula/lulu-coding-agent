//! Model Context Protocol client capability.

#![expect(
    deprecated,
    reason = "MCP roots are deprecated upstream by SEP-2577 but remain part of the protocol surface lulu supports for compatibility."
)]

use std::sync::atomic::AtomicU64;
use std::sync::{Arc, RwLock};

use serde::{Deserialize, Serialize};
use serde_json::Value;

mod dynamic_tools;
#[cfg(test)]
mod golden_schemas;
mod images;
mod manager;
mod names;
mod secrets;
mod server_config;
mod summaries;
mod tool_listing;
mod tools;
mod transport;

use manager::{McpManager, McpState};
pub use manager::{McpServerStatus, McpTestReport};
use server_config::ServerConfig;
pub use tools::register;

const MCP_CAPABILITY: &str = "mcp";
const CONFIG_SERVERS: &str = "servers";
const CONFIG_MAX_IMAGE_BYTES: &str = "max_image_bytes";
const DEFAULT_STARTUP_TIMEOUT_SECS: u64 = 10;
const DEFAULT_TOOL_TIMEOUT_SECS: u64 = 30;
const MAX_DYNAMIC_TOOLS: usize = 128;
/// Max length of a model-facing tool name. The Anthropic/OpenAI tool-name
/// constraint is `^[a-zA-Z0-9_-]{1,64}$`; a longer or otherwise-invalid name is
/// rejected with a 400 the moment the deferred wrapper is loaded, so every
/// exposed `mcp__server__tool` name is clamped to this.
const MAX_TOOL_NAME_LEN: usize = 64;

/// Environment variables preserved when launching a stdio MCP server. lulu's
/// own environment (which holds provider API keys) is cleared first so a
/// possibly-untrusted server can't read it; this base keeps the child able to
/// find executables and behave normally. Server-specific secrets come from the
/// explicit `env` / `env_from` config, never from inheritance.
const SAFE_ENV_PASSTHROUGH: &[&str] = &[
    "PATH",
    "HOME",
    "TMPDIR",
    "TMP",
    "TEMP",
    "LANG",
    "LC_ALL",
    "LC_CTYPE",
    "TERM",
    "USER",
    "LOGNAME",
    "SHELL",
    // Windows equivalents so `npx` / `node` / etc. still resolve there.
    "SYSTEMROOT",
    "SYSTEMDRIVE",
    "PATHEXT",
    "USERPROFILE",
    "APPDATA",
    "LOCALAPPDATA",
    "PROGRAMDATA",
    "PROGRAMFILES",
    "PROGRAMFILES(X86)",
    "COMSPEC",
    "WINDIR",
];

#[derive(Clone)]
pub struct McpCapability {
    state: Arc<RwLock<McpState>>,
    manager: Arc<McpManager>,
    /// The most one returned image may weigh, from `configure`.
    max_image_bytes: Arc<AtomicU64>,
}

impl std::fmt::Debug for McpCapability {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("McpCapability")
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct DiscoveredTool {
    /// The server's id, which every call is made by.
    server: String,
    /// The name the model is shown for the server ([`names::ServerNames`]).
    server_name: String,
    original_name: String,
    exposed_name: String,
    /// Whether the clamp cut the exposed name: a name that is whole is the
    /// tool's own, and a cut one gives way to it when the two meet.
    #[serde(skip)]
    clamped: bool,
    /// The name the tool has when no server displaces its server's name, when
    /// that is not `exposed_name` (`ServerNames::home`).
    #[serde(skip)]
    home_name: Option<String>,
    /// Whether the clamp cut `home_name`: the home name is shorter than the
    /// exposed one, so it can be whole where the exposed one is cut.
    #[serde(skip)]
    home_clamped: bool,
    description: String,
    parameters: Value,
    read_only: bool,
}

/// A plugin's alias whose tool its server lists: published to the model
/// under the canonical name, with the contract's text, schema and flags.
#[derive(Debug, Clone, PartialEq, Eq)]
struct PublishedAlias {
    /// The server's id (`<plugin>/<server>`).
    server: String,
    alias: capabilities_core::ToolAlias,
}

/// What one discovery found: the servers' tools, the aliases that serve a
/// canonical name, what each server's aliases say on its row, and why each
/// server that failed did.
#[derive(Debug, Clone, Default)]
struct Inventory {
    tools: Vec<DiscoveredTool>,
    aliases: Vec<PublishedAlias>,
    /// By server id: `serves web_search`, `web_search: tool not found: <tool>`.
    alias_notes: std::collections::BTreeMap<String, Vec<String>>,
    errors: std::collections::BTreeMap<String, String>,
}

#[cfg(test)]
mod tests;
