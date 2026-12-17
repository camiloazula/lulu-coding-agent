//! A call to a server's tool, from a wrapper, a plugin's alias or
//! `mcp_call_tool`: how it is made, and how it ended.

use crate::dynamic_tools::reserved_refusal;
use crate::error::McpError;
use crate::images::save_images;
use crate::summaries::summarize_call_result;
use crate::tools::McpCallResult;
use crate::transport::run_mcp_on_manager;
use crate::McpCapability;
use capabilities_core::CapabilityContext;
use rmcp::model::CallToolRequestParams;
use rmcp::model::ErrorCode;
use rmcp::model::JsonObject;
use std::borrow::Cow;
use std::sync::atomic::Ordering;

/// Invoke a remote MCP tool. Shared by every deferred `mcp__server__tool`
/// wrapper and a plugin's alias, which read a refusal of the arguments as
/// any other failure.
pub(crate) async fn invoke_tool(
    mcp: &McpCapability,
    ctx: &CapabilityContext,
    server: &str,
    tool: &str,
    arguments: JsonObject,
    raw: bool,
) -> Result<McpCallResult, McpError> {
    invoke(mcp, ctx, server, tool, arguments, raw)
        .await?
        .replied()
}

/// Invoke a remote MCP tool, telling a server's refusal of the arguments
/// (JSON-RPC invalid params) from a call that failed otherwise. `raw` says
/// the call does not come from the canonical tool the plugin's alias
/// serves (a wrapper, or `mcp_call_tool`): the tool a canonical name
/// reserves is refused then, by the config this call runs with, so a
/// rebuild after the caller looked, or a wrapper built before the tool was
/// reserved, cannot reach it.
pub(crate) async fn invoke(
    mcp: &McpCapability,
    ctx: &CapabilityContext,
    server: &str,
    tool: &str,
    arguments: JsonObject,
    raw: bool,
) -> Result<Invoked, McpError> {
    let capability = mcp.clone();
    let server = server.to_string();
    let tool = tool.to_string();
    let ctx = ctx.clone();
    let max_image_bytes = mcp.max_image_bytes.load(Ordering::Relaxed);
    run_mcp_on_manager(mcp.manager.clone(), move |manager, generation| async move {
        let cfg = capability.server_config(&server, generation)?;
        let name = capability.names().name_of(&server).to_owned();
        // A tool the config withholds is called by no path, the
        // model's `mcp_call_tool` included.
        if let Some(reason) = cfg.withheld(&tool) {
            return Err(match reason {
                capabilities_core::WithheldReason::SwitchedOff => {
                    McpError::SwitchedOff { tool, name }
                }
                capabilities_core::WithheldReason::ServedBy { canonical, plugin } => {
                    McpError::ServedBy {
                        tool,
                        name,
                        canonical: *canonical,
                        plugin: plugin.clone(),
                    }
                }
            });
        }
        if let Some(alias) = cfg.reserved(&tool).filter(|_| raw) {
            return Err(reserved_refusal(&capability, &server, &name, &tool, alias));
        }
        let timeout = cfg.tool_timeout();
        // A server whose key is missing never sees the call: the model
        // reads where to set the key, not a vendor's 401.
        let peer = manager
            .keyed_peer(&server, &name, &cfg, generation, &tool)
            .await?;
        let request =
            CallToolRequestParams::new(Cow::Owned(tool.clone())).with_arguments(arguments);
        let called = tokio::time::timeout(timeout, peer.call_tool(request))
            .await
            .map_err(|_| McpError::TimedOut {
                seconds: timeout.as_secs(),
            })?;
        let result = match called {
            Ok(result) => result,
            Err(error) => return refused_or_failed(error),
        };
        let images = save_images(&ctx, &tool, &result, max_image_bytes).await;
        Ok(Invoked::Replied(McpCallResult {
            server: name,
            result: summarize_call_result(&result, &images),
        }))
    })
    .await
}

/// How a call to a server's tool ended, short of a failure to make it.
pub(crate) enum Invoked {
    /// The server answered, though the answer may say the tool failed.
    Replied(McpCallResult),
    /// The server refused the arguments (JSON-RPC invalid params): its error,
    /// as rmcp has it.
    Rejected(rmcp::ServiceError),
}

impl Invoked {
    /// The server's answer; a refusal of the arguments is a failed call.
    fn replied(self) -> Result<McpCallResult, McpError> {
        match self {
            Self::Replied(reply) => Ok(reply),
            Self::Rejected(error) => Err(error.into()),
        }
    }
}

/// A failed `tools/call` request: a refusal of the arguments, or a failure.
fn refused_or_failed(error: rmcp::ServiceError) -> Result<Invoked, McpError> {
    match &error {
        rmcp::ServiceError::McpError(data) if data.code == ErrorCode::INVALID_PARAMS => {
            Ok(Invoked::Rejected(error))
        }
        _ => Err(error.into()),
    }
}
