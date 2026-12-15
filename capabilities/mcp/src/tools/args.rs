//! The management tools' argument and result types, and the spellings a listed tool's name
//! comes in.

use std::collections::BTreeMap;

use rmcp::model::JsonObject;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tool_macro::{ToolArgs, ToolResult};

use crate::tool_listing::ServerTools;

/// The tool a `tool` argument of `mcp_list_tools` names, in the spellings it
/// may come in.
pub(crate) struct NamedTool {
    /// The server: the one the call gave, else the one an `mcp__` name says.
    pub(crate) server: Option<String>,
    /// The names it may be, the likeliest first; one when it was resolved.
    pub(crate) names: Vec<String>,
}

#[derive(Debug, Clone, Deserialize, ToolArgs)]
pub(crate) struct EmptyArgs {}

#[derive(Debug, Clone, Deserialize, ToolArgs)]
pub(crate) struct ListServerItemsArgs {
    #[field(
        description = "One MCP server's name, as `mcp_list_servers` shows it. Omit for every server."
    )]
    pub(crate) server: Option<String>,
}

#[derive(Debug, Clone, Deserialize, ToolArgs)]
pub(crate) struct ListToolsArgs {
    #[field(
        description = "One MCP server's name, as `mcp_list_servers` shows it. Omit for every server."
    )]
    pub(crate) server: Option<String>,
    #[field(
        description = "One tool's name, as listed. Give it to get that tool's argument schema."
    )]
    pub(crate) tool: Option<String>,
}

#[derive(Debug, Clone, Deserialize, ToolArgs)]
pub(crate) struct CallToolArgs {
    #[field(description = "MCP server name, as `mcp_list_servers` shows it.")]
    pub(crate) server: String,
    #[field(description = "The tool's name, as `mcp_list_tools` lists it.")]
    pub(crate) tool: String,
    #[field(description = "The tool's arguments as a JSON object, matching its argument schema.")]
    #[serde(default)]
    pub(crate) arguments: JsonObject,
}

#[derive(Debug, Clone, Deserialize, ToolArgs)]
pub(crate) struct ReadResourceArgs {
    #[field(description = "MCP server name, as `mcp_list_servers` shows it.")]
    pub(crate) server: String,
    #[field(description = "The resource's URI, as `mcp_list_resources` lists it.")]
    pub(crate) uri: String,
}

#[derive(Debug, Clone, Deserialize, ToolArgs)]
pub(crate) struct GetPromptArgs {
    #[field(description = "MCP server name, as `mcp_list_servers` shows it.")]
    pub(crate) server: String,
    #[field(description = "The prompt's name, as `mcp_list_prompts` lists it.")]
    pub(crate) prompt: String,
    #[field(description = "The prompt's arguments as a JSON object.")]
    #[serde(default)]
    pub(crate) arguments: JsonObject,
}

#[derive(Debug, Clone, Serialize, ToolResult)]
pub(crate) struct ServerSummary {
    #[field(description = "The server's name: pass it as `server` to the other `mcp_*` tools.")]
    pub(crate) name: String,
    #[field(description = "How the server is reached (its transport).")]
    pub(crate) transport: &'static str,
    #[field(description = "Whether the server is marked trusted in the configuration.")]
    pub(crate) trusted: bool,
    #[field(description = "Whether a client is connected to the server now.")]
    pub(crate) connected: bool,
    #[field(description = "The MCP protocol version the server agreed to, when connected.")]
    pub(crate) protocol_version: Option<String>,
    #[field(description = "The server's self-reported implementation name, when connected.")]
    pub(crate) implementation: Option<String>,
    #[field(description = "The server's status: `ok`, `discovering`, or `error: <detail>`.")]
    pub(crate) status: String,
    #[field(
        description = "The plugin that declared the server; absent for a server the user configured."
    )]
    pub(crate) source: Option<String>,
    #[field(
        description = "What the server's keys from the credential store are: one note each (`key set: Tavily API key`, `key missing: ...`, `no key (optional): ...`), never the key; absent when it declares none or has not started."
    )]
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) keys: Vec<String>,
}

/// The configured MCP servers, with their discovery status.
#[derive(Debug, Clone, Serialize, ToolResult)]
#[schemars(description = "The configured MCP servers, with their discovery status.")]
pub(crate) struct ServerList {
    #[field(description = "One entry per configured server.")]
    pub(crate) servers: Vec<ServerSummary>,
}

/// The tools each selected MCP server listed.
#[derive(Debug, Clone, Serialize, ToolResult)]
#[schemars(description = "The tools each selected MCP server listed, and the servers that failed.")]
pub(crate) struct ToolsByServer {
    #[field(
        description = "Each server that answered, keyed by server name: how many tools it has and its tools, one line each."
    )]
    pub(crate) servers: BTreeMap<String, ServerTools>,
    #[field(
        description = "Why each server that did not answer failed, keyed by server name; absent when none failed."
    )]
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) failed: BTreeMap<String, String>,
}

/// The resources and resource templates each selected MCP server listed.
#[derive(Debug, Clone, Serialize, ToolResult)]
#[schemars(description = "The resources and resource templates each selected MCP server listed.")]
pub(crate) struct ResourcesByServer {
    #[field(
        description = "Each selected server's `resources` and `templates`, keyed by server name."
    )]
    pub(crate) servers: BTreeMap<String, Value>,
}

/// The prompt templates each selected MCP server listed.
#[derive(Debug, Clone, Serialize, ToolResult)]
#[schemars(description = "The prompt templates each selected MCP server listed.")]
pub(crate) struct PromptsByServer {
    #[field(
        description = "The prompt templates each selected server listed, keyed by server name."
    )]
    pub(crate) servers: BTreeMap<String, Value>,
}

/// The result of a tool call on a configured MCP server.
#[derive(Debug, Clone, Serialize, ToolResult)]
#[schemars(description = "The result of a tool call on a configured MCP server.")]
pub(crate) struct McpCallResult {
    #[field(description = "The server the call was made to.")]
    pub(crate) server: String,
    #[field(description = "The tool's result, summarized from the server's reply.")]
    pub(crate) result: Value,
}

/// The contents of a resource read from a configured MCP server.
#[derive(Debug, Clone, Serialize, ToolResult)]
#[schemars(description = "The contents of a resource read from a configured MCP server.")]
pub(crate) struct ResourceRead {
    #[field(description = "The server the resource was read from.")]
    pub(crate) server: String,
    #[field(description = "The resource's contents, summarized from the server's reply.")]
    pub(crate) contents: Vec<Value>,
}

/// A prompt template rendered by a configured MCP server.
#[derive(Debug, Clone, Serialize, ToolResult)]
#[schemars(description = "A prompt template rendered by a configured MCP server.")]
pub(crate) struct PromptRender {
    #[field(description = "The server that rendered the prompt.")]
    pub(crate) server: String,
    #[field(description = "The rendered prompt, as the server returned it.")]
    pub(crate) prompt: Value,
}
