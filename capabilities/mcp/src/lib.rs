//! Model Context Protocol client capability.

#![expect(
    deprecated,
    reason = "MCP roots are deprecated upstream by SEP-2577 but remain part of the protocol surface lulu supports for compatibility."
)]

use capabilities_core::Capability;
use std::sync::Arc;

mod capability;
mod dynamic_tools;
mod error;
#[cfg(test)]
mod golden_schemas;
mod images;
mod inventory;
mod invoke;
mod lifecycle;
mod names;
mod published;
mod refresh;
mod secrets;
mod server_config;
mod servers;
mod summaries;
mod tool_listing;
mod tools;
mod transport;

pub use capabilities_core::McpServerStatus;
pub use capability::McpCapability;
pub use error::McpError;
pub use servers::McpTestReport;

/// The name this capability registers under: what its
/// [`capabilities_core::Capability::name`] returns.
pub const ID: &str = "mcp";

/// The mcp capability, as every capability gives itself. A frontend that
/// keeps it to reach its servers builds it with [`McpCapability::shared`].
#[must_use]
pub fn register() -> Arc<dyn Capability> {
    McpCapability::shared()
}

#[cfg(test)]
mod tests;
