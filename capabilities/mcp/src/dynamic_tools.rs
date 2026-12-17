use std::collections::HashSet;

use capabilities_core::RecoverPoisonedLock;
use capabilities_core::{CapabilityContext, ToolResponse, MAX_TOOL_NAME_LEN};
use model::{Tool, ToolDef, ToolDisplay, ToolFault};
use rmcp::model::JsonObject;
use rmcp::model::Tool as McpTool;
use serde_json::Value;

use super::inventory::DiscoveredTool;
use super::names::ServerNames;
use crate::capability::MAX_DYNAMIC_TOOLS;
use crate::error::McpError;
use crate::inventory::PublishedAlias;
use crate::invoke;
use crate::tool_listing::pasted_names;
use crate::tools::{reserved_in, McpCallResult, NamedTool};
use crate::McpCapability;

/// Turn one tool a server listed into a proxy tool. Proxy tools are exempt from
/// `ToolArgs`/`ToolResult`: their schema comes from the server, so the model-facing
/// text is the server's, and only a missing parameter description is filled in.
pub(super) fn discovered_tool(
    server: &str,
    names: &ServerNames,
    trusted: bool,
    tool: McpTool,
) -> DiscoveredTool {
    let name = names.name_of(server);
    let (exposed_name, clamped) = names.exposed(server, &tool.name);
    let home = names.home(server, &tool.name);
    let read_only = trusted
        && tool
            .annotations
            .as_ref()
            .and_then(|annotations| annotations.read_only_hint)
            == Some(true);
    let description = tool.description.as_deref().map_or_else(
        || format!("Call MCP tool `{}` on server `{name}`.", tool.name),
        |description| format!("MCP `{name}` tool `{}`: {description}", tool.name),
    );
    let mut parameters = Value::Object((*tool.input_schema).clone());
    backfill_param_descriptions(&mut parameters);
    DiscoveredTool {
        server: server.to_string(),
        server_name: name.to_string(),
        original_name: tool.name.to_string(),
        exposed_name,
        clamped,
        home_name: home.as_ref().map(|(name, _)| name.clone()),
        home_clamped: home.is_some_and(|(_, clamped)| clamped),
        description,
        parameters,
        read_only,
    }
}

/// Give every top-level schema property a non-empty `description`. External MCP
/// servers commonly omit per-parameter descriptions, but lulu requires one on
/// every tool parameter (`capabilities_core::check_tool_metadata`, debug-asserted
/// at agent assembly). We can't make the server describe its params, so backfill
/// a minimal description (the property's `title`, else its name) — better for the
/// model than an empty one, and it keeps a param-less server from crashing the
/// agent build.
fn backfill_param_descriptions(schema: &mut Value) {
    let Some(props) = schema.get_mut("properties").and_then(Value::as_object_mut) else {
        return;
    };
    for (name, prop) in props.iter_mut() {
        let Some(obj) = prop.as_object_mut() else {
            continue;
        };
        let has_desc = obj
            .get("description")
            .and_then(Value::as_str)
            .is_some_and(|description| !description.trim().is_empty());
        if has_desc {
            continue;
        }
        let fallback = obj
            .get("title")
            .and_then(Value::as_str)
            .filter(|title| !title.trim().is_empty())
            .map_or_else(|| name.clone(), str::to_string);
        obj.insert("description".to_string(), Value::String(fallback));
    }
}

/// Truncate an already-sanitized (ASCII) name to `max` bytes without leaving a
/// dangling separator. Byte-truncation is safe because [`sanitize_name`] only
/// emits ASCII.
pub(super) fn clamp_tool_name(mut name: String, max: usize) -> String {
    if name.len() > max {
        name.truncate(max);
    }
    while name.ends_with('_') || name.ends_with('-') {
        name.pop();
    }
    name
}

/// Which tool keeps a name two tools meet at: one the clamp did not cut (its
/// own name is whole) before one it did, and, among those, a tool whose own
/// name is already what the sanitizer makes of it (`foo_bar`) before one it
/// changed (`foo.bar`). The order the tools came in holds within each rank (the
/// user's servers first).
fn rank(tool: &DiscoveredTool, at_home: bool) -> (bool, bool) {
    (
        if at_home {
            tool.home_clamped
        } else {
            tool.clamped
        },
        sanitize_name(&tool.original_name) != tool.original_name,
    )
}

/// Give every name in `names` that another before it in `order` has a suffix
/// that no name has: every name is reserved first, in `order`, and only one
/// that lost its name is numbered, so a real `foo_bar_2` is never taken by the
/// `_2` of a `foo_bar` that came twice.
fn settle(names: &mut [String], order: &[usize]) {
    let mut reserved = HashSet::new();
    let mut lost = Vec::new();
    for &at in order {
        if !reserved.insert(names[at].clone()) {
            lost.push(at);
        }
    }
    for at in lost {
        let base = names[at].clone();
        for i in 2.. {
            // Re-clamp after appending the disambiguating suffix so the result
            // still satisfies the length bound.
            let suffix = format!("_{i}");
            let keep = MAX_TOOL_NAME_LEN.saturating_sub(suffix.len());
            let candidate = format!("{}{suffix}", clamp_tool_name(base.clone(), keep));
            if reserved.insert(candidate.clone()) {
                names[at] = candidate;
                break;
            }
        }
    }
}

/// Make the exposed names unique, and the home names of the tools that have
/// one, each in the same way: a tool's home name is the exposed name it would
/// have with no server displacing its server's name.
pub(super) fn dedupe_exposed_tool_names(mut tools: Vec<DiscoveredTool>) -> Vec<DiscoveredTool> {
    let mut order: Vec<usize> = (0..tools.len()).collect();
    order.sort_by_key(|&at| rank(&tools[at], false));
    let mut exposed: Vec<String> = tools.iter().map(|tool| tool.exposed_name.clone()).collect();
    settle(&mut exposed, &order);
    // The home names meet among the tools of the displaced servers only.
    // The home name is shorter than the exposed one, so it is ranked by whether
    // the clamp cut it, not the exposed one.
    let mut homed: Vec<usize> = (0..tools.len())
        .filter(|&at| tools[at].home_name.is_some())
        .collect();
    homed.sort_by_key(|&at| rank(&tools[at], true));
    let mut homes: Vec<String> = tools
        .iter()
        .map(|tool| tool.home_name.clone().unwrap_or_default())
        .collect();
    settle(&mut homes, &homed);
    for ((tool, exposed), home) in tools.iter_mut().zip(exposed).zip(homes) {
        tool.exposed_name = exposed;
        if tool.home_name.is_some() {
            tool.home_name = Some(home);
        }
    }
    tools
}

/// `raw` as a part of a tool's name ([`capabilities_core::tool_name_part`]).
pub(super) fn sanitize_name(raw: &str) -> String {
    capabilities_core::tool_name_part(raw)
}

/// The tool for one discovered proxy. It is exempt from the `ToolArgs`/`ToolResult`
/// derives because its schema comes from the server, not from a Rust type; the
/// tool is built from `Tool::from_def`, so `#[tool]`'s bounds do not apply.
pub(super) fn dynamic_tool(
    mcp: &McpCapability,
    discovered: DiscoveredTool,
) -> Tool<CapabilityContext> {
    let this = mcp.clone();
    let server = discovered.server.clone();
    let tool_name = discovered.original_name.clone();
    // A person sees the server's own tool name made readable
    // (`Search issues`), never the exposed `mcp__server__tool` id.
    let def = ToolDef::new(
        discovered.exposed_name,
        discovered.description,
        discovered.parameters,
    )
    .deferred()
    .with_display(ToolDisplay::remote(
        discovered.server_name.clone(),
        &discovered.original_name,
    ))
    // The name can pass to another server, or to another tool of this one,
    // when they change: a session rule is bound to this tool.
    .owned_by(format!(
        "{}\n{}",
        discovered.server, discovered.original_name
    ));
    let def = match &discovered.home_name {
        Some(home) => def.at_home(home.clone()),
        None => def,
    };
    let tool = Tool::from_def(def, move |ctx: CapabilityContext, args: Value| {
        let this = this.clone();
        let server = server.clone();
        let tool_name = tool_name.clone();
        async move {
            let args = match args {
                Value::Object(obj) => obj,
                Value::Null => JsonObject::new(),
                other => return Err(McpError::ArgumentsNotObject { got: other }),
            };
            invoke::invoke_tool(&this, &ctx, &server, &tool_name, args, true)
                .await
                .and_then(|value| serde_json::to_string_pretty(&value).map_err(McpError::from))
        }
    });
    if discovered.read_only {
        tool.read_only()
    } else {
        tool
    }
}

/// The canonical tool a plugin's server serves (`web_search`): the
/// contract's name, description, schema and flags
/// ([`capabilities_core::CanonicalTool::tool_def`]), so the model sees
/// the same tool whichever plugin serves it. A call is read as the contract
/// reads it (a count out of range is refused),
/// its arguments renamed by the plugin's map, and forwarded to the
/// server's tool through the same keyed path as every MCP call; the
/// server's answer comes back whole, for the usual `after_tool` pipeline.
pub(super) fn alias_tool(
    mcp: &McpCapability,
    published: PublishedAlias,
) -> Tool<CapabilityContext> {
    let this = mcp.clone();
    let canonical = published.alias.canonical;
    let def = canonical.tool_def();
    let tool = Tool::from_def(def, move |ctx: CapabilityContext, args: Value| {
        let this = this.clone();
        let published = published.clone();
        async move {
            let name = canonical.as_str();
            let sent = match canonical.read_call(args) {
                Ok(sent) => sent,
                Err(error) => {
                    return Ok(ToolResponse::<McpCallResult>::error(
                        format!("{name} failed"),
                        error.to_string(),
                    )
                    .to_json());
                }
            };
            let arguments = published.alias.rename(sent);
            let summary = format!("{name} through {}", this.names().name_of(&published.server));
            let data = invoke::invoke_tool(
                &this,
                &ctx,
                &published.server,
                &published.alias.tool,
                arguments,
                false,
            )
            .await?;
            let response = if data.result.get("isError").and_then(Value::as_bool) == Some(true) {
                ToolResponse::error_with_data(
                    summary,
                    "the server reported isError: true for this call; its reply is in data",
                    data,
                )
            } else {
                ToolResponse::ok(summary, data)
            };
            Ok::<_, ToolFault>(response.to_json())
        }
    });
    canonical.conform(tool)
}

/// The tool the model's `tool` argument names. The model passes what it
/// saw: the server's own name, the `mcp__` name discovery published, or a
/// line of a listing ([`pasted_names`]).
///
/// An `mcp__` name resolves to its server's tool, unless the `server` given
/// itself has a published tool of that very name: the literal wins. When
/// the `server` given is not the `mcp__` name's, the name is a literal
/// for the server given and is passed on unchanged, so that the server
/// answers, never lulu steering the model to another one. With no
/// `server`, the `mcp__` name says it.
pub(super) fn named_tool(mcp: &McpCapability, server: Option<&str>, tool: &str) -> NamedTool {
    let names = pasted_names(tool);
    let state = mcp.published.state.read().recover_poisoned();
    let published = || state.tools.iter().take(MAX_DYNAMIC_TOOLS);
    for name in &names {
        if let Some(given) = server {
            if published()
                .any(|discovered| discovered.server == given && discovered.original_name == *name)
            {
                return NamedTool {
                    server: Some(given.to_owned()),
                    names: vec![name.clone()],
                };
            }
        }
        let wrapper = published().find(|discovered| {
            discovered.exposed_name == *name
                && server.is_none_or(|given| given == discovered.server)
        });
        if let Some(wrapper) = wrapper {
            return NamedTool {
                server: Some(wrapper.server.clone()),
                names: vec![wrapper.original_name.clone()],
            };
        }
    }
    // The tool a canonical name reserves has no wrapper: its own name,
    // the `mcp__` name it had or the canonical name resolve to it, so the
    // listing answers with the line the model calls.
    // With no server given, a tool's own name and the canonical name are
    // left to the listing: a user's server may have a tool of that name
    // too, and both are listed.
    let names_of = ServerNames::of(&state.servers);
    let reserved = state
        .servers
        .keys()
        .filter(|id| server.is_none_or(|given| given == id.as_str()))
        .find_map(|id| {
            reserved_in(&state, &names_of, id, tool, server.is_none())
                .map(|alias| (id.clone(), alias))
        });
    if let Some((id, alias)) = reserved {
        // As the server lists it, once discovery has published it.
        let listed = state
            .aliases
            .iter()
            .find(|published| {
                published.server == id && published.alias.canonical == alias.canonical
            })
            .map_or(alias.tool, |published| published.alias.tool.clone());
        return NamedTool {
            server: Some(id),
            names: vec![listed],
        };
    }
    NamedTool {
        server: server.map(str::to_owned),
        names,
    }
}

/// The alias whose server tool `given` names on server `id`, when the
/// tool is reserved: see [`reserved_in`]. `spelled_only` leaves out the
/// names a server's listing holds.
pub(super) fn reserved_tool(
    mcp: &McpCapability,
    id: &str,
    given: &str,
    spelled_only: bool,
) -> Option<capabilities_core::ToolAlias> {
    let state = mcp.published.state.read().recover_poisoned();
    reserved_in(
        &state,
        &ServerNames::of(&state.servers),
        id,
        given,
        spelled_only,
    )
}

/// What a refused call to the reserved tool `tool` of server `id` (shown as
/// `name`) says: to call the canonical tool when discovery has published
/// it or is still running, that it is not available here otherwise.
pub(super) fn reserved_refusal(
    mcp: &McpCapability,
    id: &str,
    name: &str,
    tool: &str,
    alias: &capabilities_core::ToolAlias,
) -> McpError {
    McpError::Reserved {
        server: name.to_owned(),
        tool: tool.to_owned(),
        canonical: alias.canonical,
        available: mcp.serves(id, alias),
    }
}
