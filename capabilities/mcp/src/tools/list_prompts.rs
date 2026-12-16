//! `mcp_list_prompts`: the prompt templates the servers offer.

use super::ListServerItemsArgs;
use super::PromptsByServer;
use crate::transport::run_mcp_on_manager;
use crate::transport::timeout_call;
use crate::McpCapability;
use capabilities_core::ToolResponse;
use model::ToolFault;
use std::collections::BTreeMap;

/// What `mcp_list_prompts` answers.
pub(crate) async fn list_prompts(
    mcp: &McpCapability,
    args: ListServerItemsArgs,
) -> Result<ToolResponse<PromptsByServer>, ToolFault> {
    let capability = mcp.clone();
    let given = args
        .server
        .as_deref()
        .map(|given| mcp.resolve(given).map(|resolved| resolved.id))
        .transpose()?;
    let servers = run_mcp_on_manager(mcp.manager.clone(), move |manager, generation| async move {
        let servers = capability.selected_servers(given, generation)?;
        let names = capability.names();
        let mut out = BTreeMap::new();
        for (id, cfg) in servers {
            let timeout = cfg.startup_timeout();
            let peer = manager.peer_for_generation(&id, &cfg, generation).await?;
            let prompts = timeout_call(timeout, peer.list_all_prompts()).await?;
            out.insert(
                names.name_of(&id).to_owned(),
                serde_json::to_value(prompts)?,
            );
        }
        Ok(out)
    })
    .await?;
    Ok(ToolResponse::ok(
        format!("prompts listed from {} server(s)", servers.len()),
        PromptsByServer { servers },
    ))
}
