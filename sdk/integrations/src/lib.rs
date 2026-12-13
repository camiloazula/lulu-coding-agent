//! What lulu takes in from outside, below `capabilities-core`: the canonical
//! tools a plugin may claim (`CanonicalTool`, `ToolClaims`), MCP servers from the
//! user's config and from plugins, the secrets and environment their processes
//! are owed, plugin skill roots, and a skill's `SKILL.md`. `capabilities-core`
//! re-exports all of it: a caller names it there.

// The derives of `tool-macro` name the tool types by `capabilities_core::`, as
// every other crate writes it: the canonical tools' argument type derives
// `ToolArgs` here, so that name is the crate that declares them.
extern crate tool_types as capabilities_core;

use tool_types::{sanitize_text, server_name_problem, ToolArgs, ToolIdentity};

mod canonical_tool;
mod mcp_server_status;
mod mcp_user_server;
mod plugin_mcp_servers;
mod plugin_skill_roots;
mod secret_env;
mod secret_from_store;
pub mod skill_md;

pub use canonical_tool::{
    advertise_result_range, check_results, decide_claims, is_plain_name, owner_of,
    switch_off_claims, CanonicalTool, ClaimState, Claimant, ResultRange, ToolAlias,
    ToolAliasDeclaration, ToolClaim, ToolClaims, ToolContract, WebSearchArgs, MAX_ALIAS_NAME,
    MAX_RESULTS_ARG, WEB_SEARCH, WEB_SEARCH_RESULTS,
};
pub use mcp_server_status::McpServerStatus;
pub use mcp_user_server::{
    mcp_user_server_usable, read_mcp_user_server, KeysOnly, McpUserServer,
    DEFAULT_MCP_STARTUP_TIMEOUT_SECS, DEFAULT_MCP_TOOL_TIMEOUT_SECS,
};
pub use plugin_mcp_servers::{
    EgressHow, EgressProxy, EgressProxyHost, PluginMcpServer, PluginMcpServers, PluginMcpTransport,
    SandboxedSpawn, SpawnGuard, SpawnSandbox, WithheldReason, WithheldTool,
};
pub use plugin_skill_roots::{PluginSkillRoot, PluginSkillRoots};
pub use secret_env::{
    allow_words, export_words, from_env_words, is_plugin_server, not_allowed_words, use_words,
    EnvSource, SecretEnv, ServerEnv, CONFIG_SECRET_ENV,
};
pub use secret_from_store::{SecretDeclaration, SecretFromStore, ServerSecrets, MAX_SECRET_LABEL};
