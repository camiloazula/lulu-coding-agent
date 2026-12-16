//! `mcp_read_resource`: one resource, read by its URI.

use super::ReadResourceArgs;
use super::Resolved;
use super::ResourceRead;
use crate::summaries::summarize_resource;
use crate::transport::run_mcp_on_manager;
use crate::transport::timeout_call;
use crate::McpCapability;
use capabilities_core::ToolResponse;
use model::ToolFault;
use rmcp::model::ReadResourceRequestParams;

/// What `mcp_read_resource` answers.
pub(crate) async fn read_resource(
    mcp: &McpCapability,
    args: ReadResourceArgs,
) -> Result<ToolResponse<ResourceRead>, ToolFault> {
    let capability = mcp.clone();
    let Resolved {
        id: target,
        name: server,
    } = mcp.resolve(&args.server)?;
    let summary = format!("read {} from {server}", args.uri);
    let name = server.clone();
    let uri = args.uri;
    let contents = run_mcp_on_manager(mcp.manager.clone(), move |manager, generation| async move {
        let cfg = capability.server_config(&target, generation)?;
        let timeout = cfg.tool_timeout();
        // A read may reach the vendor as a call does: gated alike.
        let peer = manager
            .keyed_peer(&target, &name, &cfg, generation, "read_resource")
            .await?;
        let result = timeout_call(
            timeout,
            peer.read_resource(ReadResourceRequestParams::new(uri)),
        )
        .await?;
        Ok(result.contents.iter().map(summarize_resource).collect())
    })
    .await?;
    Ok(ToolResponse::ok(summary, ResourceRead { server, contents }))
}
