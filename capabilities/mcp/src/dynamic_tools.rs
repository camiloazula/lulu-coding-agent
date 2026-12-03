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
    let home = names.home(server, &tool.name);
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
