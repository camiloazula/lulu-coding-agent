//! The compact answer of `mcp_list_tools`.
//!
//! A server such as a browser one lists dozens of tools, each with a full JSON
//! schema; the whole of it is tens of kilobytes, far past what the run loop
//! keeps of a result (it keeps the head and the tail and spills the rest). So
//! the listing names each tool with a line of what it does and no schema. A
//! schema comes only when the call asks for one tool by name.

use rmcp::model::Tool as McpTool;
use serde::Serialize;
use serde_json::Value;
use tool_macro::ToolResult;

use super::dynamic_tools::sanitize_name;
use super::{DiscoveredTool, MAX_TOOL_NAME_LEN};

/// The most characters of a tool's description the listing keeps. With the name
/// and the punctuation around it, thirty-odd tools stay under the smallest
/// offload threshold a large window uses.
const DESCRIPTION_CAP: usize = 60;

/// One tool a server listed.
#[derive(Debug, Clone, Serialize, ToolResult)]
#[schemars(description = "One tool a server listed.")]
pub(crate) struct ListedTool {
    #[field(description = "The tool's name on its server, as `mcp_call_tool` takes it.")]
    name: String,
    #[field(description = "What the tool does, in a line.")]
    description: String,
    #[field(description = "Present and true when the tool only reads; absent otherwise.")]
    #[serde(default, skip_serializing_if = "is_false")]
    read_only: bool,
    #[field(
        description = "The exact name of the tool's loadable `mcp__` wrapper, given only when it is not the server's `wrapper_prefix` followed by `name`."
    )]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    wrapper: Option<String>,
    #[field(
        description = "Present and true when the tool has no `mcp__` wrapper though its server has others: call it with `mcp_call_tool`."
    )]
    #[serde(default, skip_serializing_if = "is_false")]
    call_only: bool,
    #[field(description = "The tool's input schema, given only when the call named this tool.")]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    input_schema: Option<Value>,
}

/// The tools of one server.
#[derive(Debug, Clone, Serialize, ToolResult)]
#[schemars(description = "The tools of one server.")]
pub(crate) struct ServerTools {
    #[field(
        description = "Put this before a tool's `name` to get the `mcp__` tool you can call or load with `search_tools`. Absent while the server's tools are not loadable as `mcp__` tools yet; `mcp_call_tool` always works."
    )]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    wrapper_prefix: Option<String>,
    #[field(description = "The server's tools.")]
    tools: Vec<ListedTool>,
}

#[allow(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde's skip_serializing_if passes a reference"
)]
fn is_false(flag: &bool) -> bool {
    !flag
}

/// The first sentence of `description`, cut at a word to [`DESCRIPTION_CAP`].
fn one_line(description: &str) -> String {
    let flat = description.split_whitespace().collect::<Vec<_>>().join(" ");
    let first = flat.split(". ").next().unwrap_or(&flat);
    let first = first.strip_suffix('.').unwrap_or(first);
    if first.chars().count() <= DESCRIPTION_CAP {
        return first.to_string();
    }
    let head: String = first.chars().take(DESCRIPTION_CAP).collect();
    let ends_a_word = first[head.len()..].starts_with(' ');
    let at_word = match head.rfind(' ') {
        Some(at) if !ends_a_word => &head[..at],
        _ => head.as_str(),
    };
    format!("{}…", at_word.trim_end())
}

/// The listing of one server: `listed` is what the server answered,
/// `advertised` the `mcp__` tools discovery has published (of any server).
/// With `only`, the one tool of that name, with its schema.
pub(super) fn server_tools(
    server: &str,
    trusted: bool,
    listed: &[McpTool],
    advertised: &[DiscoveredTool],
    only: Option<&str>,
) -> ServerTools {
    let mine: Vec<&DiscoveredTool> = advertised.iter().filter(|t| t.server == server).collect();
    let prefix = format!(
        "{}{}__",
        capabilities_core::MCP_TOOL_PREFIX,
        sanitize_name(server)
    );
    let tools = listed
        .iter()
        .filter(|tool| only.is_none_or(|name| tool.name == name))
        .map(|tool| {
            let usual = clamped(format!("{prefix}{}", sanitize_name(&tool.name)));
            let advertised = mine
                .iter()
                .find(|t| t.original_name == tool.name.as_ref())
                .map(|t| t.exposed_name.clone());
            // A tool discovery did not publish (the server added it since, or
            // it is past the cap) has no wrapper to load.
            let call_only = !mine.is_empty() && advertised.is_none();
            let wrapper = advertised.filter(|exposed| *exposed != usual);
            ListedTool {
                name: tool.name.to_string(),
                description: tool
                    .description
                    .as_deref()
                    .map(one_line)
                    .unwrap_or_default(),
                read_only: trusted
                    && tool
                        .annotations
                        .as_ref()
                        .and_then(|annotations| annotations.read_only_hint)
                        == Some(true),
                wrapper,
                call_only,
                input_schema: only.map(|_| Value::Object((*tool.input_schema).clone())),
            }
        })
        .collect();
    ServerTools {
        wrapper_prefix: (!mine.is_empty()).then_some(prefix),
        tools,
    }
}

fn clamped(mut name: String) -> String {
    name.truncate(MAX_TOOL_NAME_LEN);
    while name.ends_with('_') || name.ends_with('-') {
        name.pop();
    }
    name
}

#[cfg(test)]
mod tests {
    use super::*;
    use rmcp::model::JsonObject;
    use serde_json::json;

    fn schema() -> JsonObject {
        serde_json::from_value(json!({
            "type": "object",
            "properties": {"url": {"type": "string", "description": "A long, long description of the parameter that no listing needs"}}
        }))
        .unwrap()
    }

    fn browser_tools() -> Vec<McpTool> {
        [
            "click",
            "close_page",
            "drag",
            "emulate",
            "evaluate_script",
            "fill",
            "fill_form",
            "get_console_message",
            "get_network_request",
            "handle_dialog",
            "hover",
            "list_console_messages",
            "list_network_requests",
            "list_pages",
            "navigate_page",
            "new_page",
            "performance_analyze_insight",
            "performance_start_trace",
            "performance_stop_trace",
            "press_key",
            "resize_page",
            "select_page",
            "take_screenshot",
            "take_snapshot",
            "upload_file",
            "wait_for",
            "lighthouse_audit",
            "take_memory_snapshot",
            "screencast_start",
            "screencast_stop",
            "list_extensions",
            "install_extension",
        ]
        .into_iter()
        .map(|name| {
            McpTool::new(
                name.to_string(),
                format!(
                    "Does the {name} thing in the page the browser has selected right now. A second sentence says much more about it that the listing never needs."
                ),
                schema(),
            )
        })
        .collect()
    }

    fn advertised(server: &str, listed: &[McpTool]) -> Vec<DiscoveredTool> {
        listed
            .iter()
            .map(|tool| DiscoveredTool {
                server: server.to_string(),
                original_name: tool.name.to_string(),
                exposed_name: format!(
                    "mcp__{}__{}",
                    sanitize_name(server),
                    sanitize_name(&tool.name)
                ),
                description: String::new(),
                parameters: Value::Null,
                read_only: false,
            })
            .collect()
    }

    #[test]
    fn a_thirty_two_tool_listing_stays_under_the_offload_threshold() {
        let listed = browser_tools();
        assert_eq!(listed.len(), 32);
        let found = advertised("lulu-chrome/chrome", &listed);
        let out = server_tools("lulu-chrome/chrome", true, &listed, &found, None);
        let body = serde_json::to_string(&out).unwrap();
        assert!(
            body.len() < capabilities_core::spill::OFFLOAD_THRESHOLD - 400,
            "{} chars: {body}",
            body.len()
        );
        assert!(!body.contains("long, long"), "no schema in a listing");
        assert!(!body.contains("second sentence"), "one sentence each");
        assert_eq!(
            out.wrapper_prefix.as_deref(),
            Some("mcp__lulu-chrome_chrome__")
        );
        assert!(out.tools.iter().all(|t| t.wrapper.is_none()));
    }

    #[test]
    fn asking_for_one_tool_gives_its_schema_and_only_its() {
        let listed = browser_tools();
        let found = advertised("chrome", &listed);
        let out = server_tools("chrome", false, &listed, &found, Some("navigate_page"));
        assert_eq!(out.tools.len(), 1);
        assert_eq!(out.tools[0].name, "navigate_page");
        let schema = out.tools[0].input_schema.as_ref().unwrap();
        assert!(schema.to_string().contains("long, long"));
    }

    #[test]
    fn a_wrapper_that_is_not_the_usual_name_is_given_in_full() {
        let listed = vec![McpTool::new(
            "a.b".to_string(),
            "Dotted.".to_string(),
            schema(),
        )];
        let mut found = advertised("fx", &listed);
        found[0].exposed_name = "mcp__fx__a_b_2".to_string();
        let out = server_tools("fx", false, &listed, &found, None);
        assert_eq!(out.tools[0].wrapper.as_deref(), Some("mcp__fx__a_b_2"));
        let plain = advertised("fx", &listed);
        let out = server_tools("fx", false, &listed, &plain, None);
        assert_eq!(out.tools[0].wrapper, None, "the usual name is not repeated");
    }

    /// A tool the server lists now but discovery did not publish (added since,
    /// or past the advertise cap) has no wrapper, so the listing does not let
    /// the prefix promise one.
    #[test]
    fn a_tool_with_no_published_wrapper_is_call_only() {
        let listed = browser_tools();
        let found = advertised("chrome", &listed[1..]);
        let out = server_tools("chrome", false, &listed, &found, None);
        assert_eq!(out.wrapper_prefix.as_deref(), Some("mcp__chrome__"));
        assert!(out.tools[0].call_only, "{:?}", out.tools[0]);
        assert!(out.tools[1..].iter().all(|tool| !tool.call_only));
        let body = serde_json::to_string(&out.tools[1]).unwrap();
        assert!(!body.contains("call_only"), "absent when false: {body}");
    }

    #[test]
    fn before_discovery_publishes_there_is_no_wrapper_prefix() {
        let listed = browser_tools();
        let out = server_tools("chrome", false, &listed, &[], None);
        assert_eq!(out.wrapper_prefix, None);
        assert!(out.tools.iter().all(|tool| !tool.call_only));
    }
}
