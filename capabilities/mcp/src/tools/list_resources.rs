//! `mcp_list_resources`: the resources the servers offer to read.

use super::ListServerItemsArgs;
use super::ResourcesByServer;
use crate::transport::run_mcp_on_manager;
use crate::transport::timeout_call;
use crate::McpCapability;
use capabilities_core::ToolResponse;
use model::ToolFault;
use serde_json::json;
use std::collections::BTreeMap;

/// What `mcp_list_resources` answers.
pub(crate) async fn list_resources(
    mcp: &McpCapability,
    args: ListServerItemsArgs,
) -> Result<ToolResponse<ResourcesByServer>, ToolFault> {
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
            let resources = timeout_call(timeout, peer.list_all_resources()).await?;
            let templates = timeout_call(timeout, peer.list_all_resource_templates()).await?;
            let resources = json!({
                "resources": resources,
                "templates": templates,
            });
            out.insert(names.name_of(&id).to_owned(), resources);
        }
        Ok(out)
    })
    .await?;
    Ok(ToolResponse::ok(
        format!("resources listed from {} server(s)", servers.len()),
        ResourcesByServer { servers },
    ))
}
