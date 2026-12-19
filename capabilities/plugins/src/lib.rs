//! Plugins: Agent Plugins 1.0.0 folders of skills, MCP servers and hooks that
//! run as commands. This crate finds them, validates each by the failure
//! ladder of `docs/design/plugins.md`, reports them, and runs the hooks of the
//! ones that are on and trusted as hook-trait hooks. Discovery never
//! starts a process; a hook does, through [`runner`].

use std::sync::Arc;

use capabilities_core::Capability;

mod capability;
pub mod check;
mod config_access;
mod discovery;
pub mod egress;
pub mod hooks;
pub mod install;
pub mod manifest;
mod mcp;
pub mod ops;
mod plugin;
pub mod registry;
pub mod runner;
pub mod sheet;
mod skill_roots;
pub mod source;
mod status;
pub mod tool_claims;
mod trust;

pub use capability::PluginsCapability;
pub use check::probe;
pub use config_access::PluginsConfigExt;
pub use discovery::{
    discover, RootSpec, Roots, DATA_FOLDER, LULU_GLOBAL_RELATIVE, LULU_PROJECT_RELATIVE,
    MAX_PLUGINS,
};
pub use hooks::{
    EgressStanza, GateRefusal, GateRefusals, HookMode, HookNote, HookSpec, HooksError, Matcher,
    PluginHooks, RefusedEntry, RefusedTool, MAX_TIMEOUT,
};
pub use manifest::{Author, Manifest, ManifestError};
pub use plugin::{Component, Discovered, Finding, Found, Plugin, Rejection, Rung, Scope};
pub use runner::{
    describe, run_hook, AsyncProcesses, AsyncStart, HookOutcome, ProtocolError, Reason, RunContext,
};
pub use skill_roots::{
    mcp_servers, session_mcp_servers, session_mcp_servers_in, session_skill_roots,
    session_skill_roots_in, skill_roots,
};
pub use source::{Source, DEFAULT_REGISTRY};
pub use status::{list_table, state_of, status_rows, PluginState};
pub use trust::{content_hash, hash_pinned, switch_key, trust_key, PinWatch};

/// The name this capability registers under: what its
/// [`capabilities_core::Capability::name`] returns.
pub const ID: &str = "plugins";

#[must_use]
pub fn register() -> Arc<dyn Capability> {
    Arc::new(PluginsCapability::default())
}

#[cfg(test)]
mod tests;
