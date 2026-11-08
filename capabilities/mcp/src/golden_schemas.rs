//! Golden snapshot of the model-facing schemas of the MCP capability's own
//! management tools: each tool's argument schema and its result schema. The file
//! `tests/golden/mcp.json` is the snapshot. Regenerate it with
//! `UPDATE_GOLDEN=1 cargo test -p capability-mcp golden_schemas` and review the diff.

use std::path::PathBuf;

use capabilities_core::{check_golden, model_schema, render_golden, ToolResponse};
use serde_json::json;

use crate::tools::{
    CallToolArgs, EmptyArgs, GetPromptArgs, ListServerItemsArgs, ListToolsArgs, McpCallResult,
    PromptRender, PromptsByServer, ReadResourceArgs, ResourceRead, ResourcesByServer, ServerList,
    ToolsByServer,
};

/// The snapshot, rendered the way every capability's snapshot is.
fn generated() -> String {
    render_golden(json!({
        "mcp_call_tool": {
            "arguments": model_schema::<CallToolArgs>(),
            "result": model_schema::<ToolResponse<McpCallResult>>(),
        },
        "mcp_get_prompt": {
            "arguments": model_schema::<GetPromptArgs>(),
            "result": model_schema::<ToolResponse<PromptRender>>(),
        },
        "mcp_list_prompts": {
            "arguments": model_schema::<ListServerItemsArgs>(),
            "result": model_schema::<ToolResponse<PromptsByServer>>(),
        },
        "mcp_list_resources": {
            "arguments": model_schema::<ListServerItemsArgs>(),
            "result": model_schema::<ToolResponse<ResourcesByServer>>(),
        },
        "mcp_list_servers": {
            "arguments": model_schema::<EmptyArgs>(),
            "result": model_schema::<ToolResponse<ServerList>>(),
        },
        "mcp_list_tools": {
            "arguments": model_schema::<ListToolsArgs>(),
            "result": model_schema::<ToolResponse<ToolsByServer>>(),
        },
        "mcp_read_resource": {
            "arguments": model_schema::<ReadResourceArgs>(),
            "result": model_schema::<ToolResponse<ResourceRead>>(),
        },
    }))
}

#[test]
fn golden_schemas_match_the_tools() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/golden/mcp.json");
    check_golden(&path, &generated()).unwrap();
}
