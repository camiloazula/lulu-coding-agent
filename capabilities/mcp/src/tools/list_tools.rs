//! `mcp_list_tools`: the tools of the servers, or the one tool a call names.

use super::clip;
use super::reserved_tool;
use super::ListToolsArgs;
use super::NamedTool;
use super::ToolsByServer;
use super::SUMMARY_NAME_BYTES;
use crate::capability::MAX_DYNAMIC_TOOLS;
use crate::dynamic_tools::named_tool;
use crate::error::McpError;
use crate::inventory::DiscoveredTool;
use crate::tool_listing::has_tool;
use crate::tool_listing::listing_budget;
use crate::tool_listing::narrow_next;
use crate::tool_listing::server_tools;
use crate::tool_listing::ServerTools;
use crate::transport::run_mcp_on_manager;
use crate::transport::timeout_call;
use crate::McpCapability;
use capabilities_core::budget::WindowPlan;
use capabilities_core::CapabilityContext;
use capabilities_core::RecoverPoisonedLock;
use capabilities_core::ToolResponse;
use model::ToolFault;
use std::collections::BTreeMap;

/// What `mcp_list_tools` answers.
pub(crate) async fn list_tools(
    mcp: &McpCapability,
    ctx: CapabilityContext,
    args: ListToolsArgs,
) -> Result<ToolResponse<ToolsByServer>, ToolFault> {
    // A tool may be named by the `mcp__` name the model was shown, which
    // also says its server, or by a line it copied.
    let given = args
        .server
        .as_deref()
        .map(|given| mcp.resolve(given))
        .transpose()?;
    let asked = args.tool;
    let named = asked.as_deref().map(|tool| {
        named_tool(
            mcp,
            given.as_ref().map(|resolved| resolved.id.as_str()),
            tool,
        )
    });
    if let Some(answer) = unserved_reserved_tool(mcp, asked.as_deref(), named.as_ref()) {
        return Ok(answer);
    }
    let server = match &named {
        Some(named) => named.server.clone(),
        None => given.map(|resolved| resolved.id),
    };
    let one_server = server.is_some();
    let names = named.map(|named| named.names);
    let fetched = fetch(mcp, server, names).await?;
    // The tool the call named, when no server has it.
    let missing = asked
        .as_deref()
        .filter(|_| fetched.unmatched.is_some())
        .map(|tool| clip(tool, SUMMARY_NAME_BYTES));
    // Every server at once, and more lines than are worth reading: the
    // counts, and the servers to ask for one at a time. A server the call
    // named is always listed whole.
    let lines: usize = fetched.servers.values().map(ServerTools::lines_len).sum();
    let budget = listing_budget(
        WindowPlan::compute(&ctx.model.limits, &ctx.model.engine_profile).offload_chars,
    );
    if !one_server && fetched.servers.len() > 1 && lines > budget {
        return Ok(counted(fetched, missing.as_deref()));
    }
    let summary = summary(&fetched, missing.as_deref(), one_server);
    let Fetched {
        servers, failed, ..
    } = fetched;
    Ok(ToolResponse::ok(summary, ToolsByServer { servers, failed }))
}

/// The answer for a reserved tool the call named whose alias is not served:
/// the one a call to it gets, not the vendor's schema.
fn unserved_reserved_tool(
    mcp: &McpCapability,
    asked: Option<&str>,
    named: Option<&NamedTool>,
) -> Option<ToolResponse<ToolsByServer>> {
    if let (Some(tool), Some(id)) = (asked, named.and_then(|named| named.server.as_deref())) {
        if let Some(alias) = crate::dynamic_tools::reserved_tool(mcp, id, tool, false) {
            if !mcp.serves(id, &alias) {
                let name = mcp.names().name_of(id).to_owned();
                return Some(ToolResponse::error(
                    format!("did not list a tool on {name}"),
                    reserved_tool(&name, tool, alias.canonical, false),
                ));
            }
        }
    }
    None
}

/// What the servers listed: by server name, the tools of each that has the
/// name the call gave (all of them when it gave none or no server has it),
/// and the servers that failed.
struct Fetched {
    servers: BTreeMap<String, ServerTools>,
    failed: BTreeMap<String, String>,
    /// When the call named a tool no server has: how many servers and tools
    /// were listed instead.
    unmatched: Option<(usize, usize)>,
    /// The name the call gave, as the servers list it.
    wanted: Option<String>,
}

/// Ask `server`, or every server, for its tools, and keep those named
/// `names` when a server has one of them.
async fn fetch(
    mcp: &McpCapability,
    server: Option<String>,
    names: Option<Vec<String>>,
) -> Result<Fetched, McpError> {
    let capability = mcp.clone();
    let one_server = server.is_some();
    run_mcp_on_manager(mcp.manager.clone(), move |manager, generation| async move {
        let servers = capability.selected_servers(server, generation)?;
        let server_names = capability.names();
        // The wrappers `tools` advertises: past the cap there is none.
        let advertised: Vec<DiscoveredTool> = capability
            .published
            .state
            .read()
            .recover_poisoned()
            .tools
            .iter()
            .take(MAX_DYNAMIC_TOOLS)
            .cloned()
            .collect();
        let mut listed = BTreeMap::new();
        let mut failed = BTreeMap::new();
        for (id, cfg) in servers {
            let timeout = cfg.startup_timeout();
            let answered = async {
                let peer = manager.peer_for_generation(&id, &cfg, generation).await?;
                timeout_call(timeout, peer.list_all_tools()).await
            }
            .await;
            match answered {
                Ok(mut tools) => {
                    // A reserved tool is listed as its canonical name,
                    // when that is served; when it is not (discovery
                    // did not publish it) there is nothing to call
                    // it by, and it is not listed at all.
                    let served = capability.served_aliases(&id, &cfg);
                    tools.retain(|tool| {
                        cfg.withheld(&tool.name).is_none()
                            && cfg
                                .reserved(&tool.name)
                                .is_none_or(|alias| served.contains(alias))
                    });
                    listed.insert(id.clone(), (cfg.trusted(), tools, served));
                }
                // A server the call named is the whole question, so its
                // failure is the call's. Among all of them, one down
                // must not hide the rest.
                Err(error) if one_server => return Err(error),
                Err(error) => {
                    failed.insert(server_names.name_of(&id).to_owned(), error.to_string());
                }
            }
        }
        // The name the call gave, as the servers list it. When no
        // server has it, every server is listed whole, and the
        // summary says so: the answer is never empty.
        let wanted = names.as_ref().and_then(|names| {
            names
                .iter()
                .find(|name| {
                    listed
                        .values()
                        .any(|(_, tools, served)| has_tool(tools, served, name))
                })
                .cloned()
        });
        let unmatched = (names.is_some() && wanted.is_none()).then(|| {
            (
                listed.len(),
                listed
                    .values()
                    .map(|(_, tools, _)| tools.len())
                    .sum::<usize>(),
            )
        });
        let mut out = BTreeMap::new();
        for (id, (trusted, tools, reserved)) in &listed {
            if wanted
                .as_deref()
                .is_some_and(|name| !has_tool(tools, reserved, name))
            {
                continue;
            }
            let listing = server_tools(
                id,
                *trusted,
                tools,
                &advertised,
                reserved,
                wanted.as_deref(),
            );
            out.insert(server_names.name_of(id).to_owned(), listing);
        }
        Ok(Fetched {
            servers: out,
            failed,
            unmatched,
            wanted,
        })
    })
    .await
}

/// The summary of a listing given whole.
fn summary(fetched: &Fetched, missing: Option<&str>, one_server: bool) -> String {
    let Fetched {
        servers,
        failed,
        unmatched,
        wanted,
    } = fetched;
    let unmatched = *unmatched;
    // The tool the call named, when servers have it: which ones do, so that
    // a name a plugin serves and another server has too says both.
    let found = wanted
        .as_deref()
        .filter(|_| unmatched.is_none() && !one_server)
        .map(|tool| {
            let on: Vec<String> = servers
                .keys()
                .map(|name| clip(name, SUMMARY_NAME_BYTES))
                .collect();
            format!(
                "tool \"{}\" found on {}",
                clip(tool, SUMMARY_NAME_BYTES),
                on.join(", ")
            )
        });
    match (missing, unmatched) {
        _ if found.is_some() && failed.is_empty() => found.unwrap_or_default(),
        _ if found.is_some() => {
            format!("{}; {} failed", found.unwrap_or_default(), failed.len())
        }
        // No server is selected at all.
        (Some(tool), Some((0, _))) if failed.is_empty() => {
            format!("no tool \"{tool}\" listed: no MCP server is configured")
        }
        // Every selected server failed, so none was asked for the tool.
        (Some(tool), Some((0, _))) => {
            format!("no tool \"{tool}\" listed: no server answered, see `failed`")
        }
        (Some(tool), Some((1, tools))) => {
            let id = servers.keys().next().map_or("", String::as_str);
            format!(
                "no tool \"{tool}\" on \"{}\": its {tools} tools are listed",
                clip(id, SUMMARY_NAME_BYTES)
            )
        }
        (Some(tool), Some((count, tools))) => format!(
            "no tool \"{tool}\" on any of the {count} servers: their {tools} tools are listed"
        ),
        _ if failed.is_empty() => format!("tools listed from {} server(s)", servers.len()),
        _ => format!(
            "tools listed from {} server(s); {} failed",
            servers.len(),
            failed.len()
        ),
    }
}

/// The answer when every server's tools are too many to read: the counts of
/// each, and how to ask for one server at a time.
fn counted(fetched: Fetched, missing: Option<&str>) -> ToolResponse<ToolsByServer> {
    let Fetched {
        servers,
        failed,
        unmatched,
        ..
    } = fetched;
    let next = narrow_next(&servers, missing);
    let summary = match (missing, unmatched) {
        (Some(tool), Some((count, tools))) => format!(
            "no tool \"{tool}\" on any of the {count} servers; their {tools} tools are \
             too many to list, so each server is counted"
        ),
        _ => format!(
            "the tools of {} servers are too many to list; each server is counted",
            servers.len()
        ),
    };
    let servers = servers
        .iter()
        .map(|(id, listing)| (id.clone(), listing.counted()))
        .collect();
    ToolResponse::truncated(summary, ToolsByServer { servers, failed }, next)
}
