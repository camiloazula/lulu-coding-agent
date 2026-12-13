//! Model Context Protocol client capability.

#![expect(
    deprecated,
    reason = "MCP roots are deprecated upstream by SEP-2577 but remain part of the protocol surface lulu supports for compatibility."
)]

use std::sync::Arc;

use capabilities_core::MAX_TOOL_NAME_LEN;

mod capability;
mod dynamic_tools;
#[cfg(test)]
mod golden_schemas;
mod images;
mod inventory;
mod manager;
mod names;
mod secrets;
mod server_config;
mod summaries;
mod tool_listing;
mod tools;
mod transport;

pub use capabilities_core::McpServerStatus;
pub use capability::McpCapability;
pub use manager::McpTestReport;
use server_config::ServerConfig;

/// The name this capability registers under: what its
/// [`capabilities_core::Capability::name`] returns.
pub const ID: &str = "mcp";

#[must_use]
pub fn register() -> Arc<McpCapability> {
    Arc::new(McpCapability::default())
}

#[cfg(test)]
mod tests;
