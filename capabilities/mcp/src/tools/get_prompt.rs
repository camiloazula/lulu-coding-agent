//! `mcp_get_prompt`: one prompt template, rendered with its arguments.

use super::GetPromptArgs;
use super::PromptRender;
use super::Resolved;
use crate::error::McpError;
use crate::transport::run_mcp_on_manager;
use crate::transport::timeout_call;
use crate::McpCapability;
use capabilities_core::ToolResponse;
use model::ToolFault;
use rmcp::model::GetPromptRequestParams;

/// What `mcp_get_prompt` answers.
pub(crate) async fn get_prompt(
    mcp: &McpCapability,
    args: GetPromptArgs,
) -> Result<ToolResponse<PromptRender>, ToolFault> {
    let capability = mcp.clone();
    let Resolved {
        id: target,
        name: server,
    } = mcp.resolve(&args.server)?;
    let summary = format!("rendered prompt {} from {server}", args.prompt);
    let name = server.clone();
    let prompt = args.prompt;
    let arguments = args.arguments;
    let prompt = run_mcp_on_manager(mcp.manager.clone(), move |manager, generation| async move {
        let cfg = capability.server_config(&target, generation)?;
        let timeout = cfg.tool_timeout();
        // A prompt may reach the vendor as a call does: gated alike.
        let peer = manager
            .keyed_peer(&target, &name, &cfg, generation, "get_prompt")
            .await?;
        let request = GetPromptRequestParams::new(prompt).with_arguments(arguments);
        let result = timeout_call(timeout, peer.get_prompt(request)).await?;
        serde_json::to_value(result).map_err(McpError::from)
    })
    .await?;
    Ok(ToolResponse::ok(summary, PromptRender { server, prompt }))
}
