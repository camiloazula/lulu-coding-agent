//! The `web_fetch` tool's arguments; the tool is the `#[tool]` method of
//! `capability.rs`.

use serde::{Deserialize, Serialize};
use tool_macro::ToolArgs;

/// Arguments for the `web_fetch` tool.
#[derive(Debug, Clone, Serialize, Deserialize, ToolArgs)]
pub(crate) struct WebFetchArgs {
    #[field(description = "Absolute URL to fetch. http or https only.")]
    pub(crate) url: String,
}
