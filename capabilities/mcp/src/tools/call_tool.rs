//! `mcp_call_tool`: a call to a server's tool by server and tool name.

use super::clean_name_wanted;
use super::is_error_reply;
use super::refusal;
use super::rejection;
use super::unknown_tool;
use super::CallToolArgs;
use super::McpCallResult;
use super::Resolved;
use crate::dynamic_tools::{reserved_refusal, reserved_tool};
use crate::invoke::{self, Invoked};
use crate::McpCapability;
use capabilities_core::CapabilityContext;
use capabilities_core::ToolResponse;
use model::ToolFault;
use serde_json::Value;

/// What `mcp_call_tool` answers.
pub(crate) async fn call_tool(
    mcp: &McpCapability,
    ctx: CapabilityContext,
    args: CallToolArgs,
) -> Result<ToolResponse<McpCallResult>, ToolFault> {
    // The approval was drawn from `tool` as the model wrote it, so it is
    // sent as written: an `mcp__` name of this server is resolved, and
    // nothing else is cleaned up. A line of a listing, or a quoted name,
    // is refused with the name to pass, before anything is sent.
    // The model passes the server's name or its id; every call below is
    // by id, and every word to the model is by name.
    let Resolved { id, name } = mcp.resolve(&args.server)?;
    // The tool a canonical name reserves is called as that name, whatever
    // it is written as (its own name, a line copied from a listing, or
    // the `mcp__` name it had): one way to search.
    if let Some(alias) = reserved_tool(mcp, &id, &args.tool, false) {
        return Ok(ToolResponse::error(
            format!("did not call a tool on {name}"),
            reserved_refusal(mcp, &id, &name, &args.tool, &alias).to_string(),
        ));
    }
    let tool = mcp.called_tool(&id, &args.tool);
    if tool == args.tool {
        if let Some(clean) = mcp.clean_name_for(&id, &args.tool).await {
            return Ok(ToolResponse::error(
                format!("did not call a tool on {name}"),
                clean_name_wanted(&name, &args.tool, &clean),
            ));
        }
    }
    let summary = format!("called {tool} on {name}");
    let data = match invoke::invoke(mcp, &ctx, &id, &tool, args.arguments, true).await? {
        Invoked::Replied(data) => data,
        Invoked::Rejected(refused) => {
            let said = refused.to_string();
            // JSON-RPC invalid params is how a server refuses bad
            // arguments and also how many refuse a tool they do not have:
            // the server's own list tells them apart.
            let error = match mcp.server_tool_names(&id).await {
                Some(names) if names.contains(&tool) => rejection(&name, &tool, &said),
                Some(_) => unknown_tool(&name, &tool),
                None => refusal(&name, &said),
            };
            return Ok(ToolResponse::error(summary, error));
        }
    };
    // A reply the server marked `isError` is a failed call: the reply still
    // rides in `data`, so the model can read what the tool said.
    if data.result.get("isError").and_then(Value::as_bool) == Some(true) {
        return Ok(ToolResponse::error_with_data(
            summary,
            is_error_reply(&name),
            data,
        ));
    }
    Ok(ToolResponse::ok(summary, data))
}
