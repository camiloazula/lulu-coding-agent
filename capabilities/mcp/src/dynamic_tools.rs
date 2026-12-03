use std::collections::HashSet;

use rmcp::model::Tool as McpTool;
use serde_json::Value;

use super::names::ServerNames;
use super::{DiscoveredTool, MAX_TOOL_NAME_LEN};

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
    let read_only = trusted
        && tool
            .annotations
            .as_ref()
            .and_then(|annotations| annotations.read_only_hint)
            == Some(true);
    let description = tool.description.as_deref().map_or_else(
        || format!("Call MCP tool `{}` on server `{name}`.", tool.name),
        |desc| format!("MCP `{name}` tool `{}`: {desc}", tool.name),
    );
    let mut parameters = Value::Object((*tool.input_schema).clone());
    backfill_param_descriptions(&mut parameters);
    DiscoveredTool {
        server: server.to_string(),
        server_name: name.to_string(),
        original_name: tool.name.to_string(),
        exposed_name,
        clamped,
        home_name: names.home(server, &tool.name),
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
            .is_some_and(|s| !s.trim().is_empty());
        if has_desc {
            continue;
        }
        let fallback = obj
            .get("title")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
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

pub(super) fn dedupe_exposed_tool_names(mut tools: Vec<DiscoveredTool>) -> Vec<DiscoveredTool> {
    // A name the clamp did not cut is its tool's own: it is settled before the
    // cut ones, so a long name never pushes a sibling's natural one aside. The
    // order the tools came in holds within each kind (the user's servers first).
    let mut order: Vec<usize> = (0..tools.len()).collect();
    order.sort_by_key(|&at| tools[at].clamped);
    // Every tool's own name is reserved first, in that order; only a tool that
    // lost its name is given another, and one no tool has: a real `foo_bar_2`
    // is never taken by the `_2` of a `foo_bar` that came twice.
    let mut reserved = HashSet::new();
    let mut lost = Vec::new();
    for at in order {
        if reserved.insert(tools[at].exposed_name.clone()) {
            continue;
        }
        lost.push(at);
    }
    // The names that are still to be taken: the reserved ones, and those given.
    for at in lost {
        let base = tools[at].exposed_name.clone();
        for i in 2.. {
            // Re-clamp after appending the disambiguating suffix so the result
            // still satisfies the length bound.
            let suffix = format!("_{i}");
            let keep = MAX_TOOL_NAME_LEN.saturating_sub(suffix.len());
            let candidate = format!("{}{suffix}", clamp_tool_name(base.clone(), keep));
            if reserved.insert(candidate.clone()) {
                tools[at].exposed_name = candidate;
                break;
            }
        }
    }
    tools
}

/// `raw` as a part of a tool's name: ASCII letters, digits, `-` and `_`, every
/// other character a `_`, and a run of `_` (written or made) one `_`, so no
/// part holds the `__` that separates the parts.
pub(super) fn sanitize_name(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut last_was_underscore = false;
    for ch in raw.chars() {
        let next = if ch.is_ascii_alphanumeric() || ch == '-' {
            last_was_underscore = false;
            ch
        } else if last_was_underscore {
            continue;
        } else {
            last_was_underscore = true;
            '_'
        };
        out.push(next);
    }
    let trimmed = out.trim_matches('_');
    if trimmed.is_empty() {
        "unnamed".to_string()
    } else {
        trimmed.chars().take(MAX_TOOL_NAME_LEN).collect()
    }
}
