//! The tool listing: what fits the offload threshold, each tool's line, marks and schema.

use super::*;
use crate::names::ServerNames;
use rmcp::model::{JsonObject, ToolAnnotations};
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

fn reading(tool: McpTool) -> McpTool {
    tool.with_annotations(ToolAnnotations::new().read_only(true))
}

fn advertised(server: &str, listed: &[McpTool]) -> Vec<DiscoveredTool> {
    let names = ServerNames::from_ids([(server, server.split_once('/').map(|(plugin, _)| plugin))]);
    listed
        .iter()
        .map(|tool| DiscoveredTool {
            server: server.to_string(),
            server_name: names.name_of(server).to_string(),
            original_name: tool.name.to_string(),
            exposed_name: names.tool_name(server, &tool.name),
            clamped: false,
            home_name: None,
            home_clamped: false,
            description: String::new(),
            parameters: Value::Null,
            read_only: false,
        })
        .collect()
}

fn lines(text: Option<&str>) -> Vec<&str> {
    text.unwrap_or_default().lines().collect()
}

/// A browser server reads with the tools that list, get and take.
fn browser_tools_with_reads() -> Vec<McpTool> {
    browser_tools()
        .into_iter()
        .map(|tool| {
            if ["list_", "get_", "take_"]
                .iter()
                .any(|start| tool.name.starts_with(start))
            {
                reading(tool)
            } else {
                tool
            }
        })
        .collect()
}

/// One server of about thirty tools fits the largest offload threshold,
/// with room for the envelope. A smaller window offloads sooner
/// (`WindowPlan::offload_chars`), and the run loop then spills the listing,
/// which `read` pages by line; this pins the default threshold only.
#[test]
fn a_thirty_two_tool_listing_fits_the_largest_offload_threshold() {
    let listed = browser_tools_with_reads();
    assert_eq!(listed.len(), 32);
    let found = advertised("lulu-chrome/chrome", &listed);
    let out = server_tools("lulu-chrome/chrome", true, &listed, &found, &[], None);
    let body = serde_json::to_string(&out).unwrap();
    assert!(
        body.len() < capabilities_core::spill::OFFLOAD_THRESHOLD - 400,
        "{} chars: {body}",
        body.len()
    );
    assert!(!body.contains("long, long"), "no schema in a listing");
    assert!(!body.contains("second sentence"), "one sentence each");
    assert_eq!(out.count, 32);
    assert_eq!(lines(out.tools.as_deref()).len(), 32);
    assert_eq!(out.via_mcp_call_tool, None);
}

/// The longest listing there is: every tool of a trusted server reads, so
/// each line carries the mark. With its envelope it still fits the
/// largest threshold.
#[test]
fn a_listing_of_tools_that_all_read_still_fits_the_largest_threshold_with_its_envelope() {
    let listed: Vec<McpTool> = browser_tools().into_iter().map(reading).collect();
    let found = advertised("lulu-chrome/chrome", &listed);
    let out = server_tools("lulu-chrome/chrome", true, &listed, &found, &[], None);
    let body = serde_json::to_string(&out).unwrap();
    assert!(
        body.len() + 200 < capabilities_core::spill::OFFLOAD_THRESHOLD,
        "{} chars",
        body.len()
    );
}

#[test]
fn a_published_tool_is_listed_by_its_mcp_name_and_nothing_else() {
    let listed = browser_tools();
    let found = advertised("chrome", &listed);
    let out = server_tools("chrome", false, &listed, &found, &[], None);
    assert_eq!(
        lines(out.tools.as_deref())[0],
        "mcp__chrome__click: Does the click thing in the page the browser has selected…"
    );
    assert_eq!(out.via_mcp_call_tool, None, "every tool has an mcp__ name");
    assert_eq!(out.input_schema, None, "no schema without a tool name");
}

#[test]
fn a_tool_with_no_mcp_name_is_listed_apart_by_its_own_name() {
    let listed = browser_tools();
    // Discovery published all but the first.
    let found = advertised("chrome", &listed[1..]);
    let out = server_tools("chrome", false, &listed, &found, &[], None);
    assert_eq!(
        out.via_mcp_call_tool.as_deref(),
        Some("click: Does the click thing in the page the browser has selected…")
    );
    assert_eq!(lines(out.tools.as_deref()).len(), 31);
    assert!(lines(out.tools.as_deref())[0].starts_with("mcp__chrome__close_page: "));
    assert_eq!(out.count, 32, "both fields are counted");
    // Before discovery publishes anything, none has an `mcp__` name.
    let out = server_tools("chrome", false, &listed, &[], &[], None);
    assert_eq!(out.tools, None);
    assert_eq!(lines(out.via_mcp_call_tool.as_deref()).len(), 32);
    // Neither field is serialized empty.
    let body = serde_json::to_value(&out).unwrap();
    assert!(body.get("tools").is_none(), "{body}");
}

#[test]
fn a_wrapper_that_is_not_the_usual_name_is_listed_in_full() {
    let listed = vec![McpTool::new(
        "a.b".to_string(),
        "Dotted.".to_string(),
        schema(),
    )];
    let mut found = advertised("fx", &listed);
    found[0].exposed_name = "mcp__fx__a_b_2".to_string();
    let out = server_tools("fx", false, &listed, &found, &[], None);
    assert_eq!(out.tools.as_deref(), Some("mcp__fx__a_b_2: Dotted"));
}

#[test]
fn the_read_only_mark_ends_the_line_and_only_a_trusted_server_earns_it() {
    let listed = vec![
        reading(McpTool::new(
            "peek".to_string(),
            "Looks.".to_string(),
            schema(),
        )),
        McpTool::new("poke".to_string(), "Changes.".to_string(), schema()),
    ];
    let found = advertised("fx", &listed[..1]);
    let trusted = server_tools("fx", true, &listed, &found, &[], None);
    assert_eq!(
        trusted.tools.as_deref(),
        Some("mcp__fx__peek: Looks [read-only]")
    );
    assert_eq!(trusted.via_mcp_call_tool.as_deref(), Some("poke: Changes"));
    // An untrusted server's hint is advisory: it earns no mark.
    let untrusted = server_tools("fx", false, &listed, &found, &[], None);
    assert_eq!(untrusted.tools.as_deref(), Some("mcp__fx__peek: Looks"));
    // A read-only tool with no description is its name and the mark.
    let bare = vec![reading(McpTool::new(
        "peek".to_string(),
        String::new(),
        schema(),
    ))];
    let out = server_tools("fx", true, &bare, &[], &[], None);
    assert_eq!(out.via_mcp_call_tool.as_deref(), Some("peek [read-only]"));
}

#[test]
fn asking_for_one_tool_gives_its_line_and_its_schema_and_only_its() {
    let listed = browser_tools();
    let found = advertised("chrome", &listed);
    let out = server_tools("chrome", false, &listed, &found, &[], Some("navigate_page"));
    assert_eq!(out.count, 1);
    assert!(
        out.tools
            .as_deref()
            .unwrap()
            .starts_with("mcp__chrome__navigate_page: "),
        "{:?}",
        out.tools
    );
    let schema = out.input_schema.as_ref().unwrap();
    assert!(schema.to_string().contains("long, long"));
    // A server without that tool lists nothing and has no schema.
    let none = server_tools("chrome", false, &listed, &found, &[], Some("nope"));
    assert_eq!((none.count, none.tools, none.input_schema), (0, None, None));
    assert!(has_tool(&listed, &[], "navigate_page") && !has_tool(&listed, &[], "nope"));
}

#[test]
fn the_listing_serializes_as_a_count_and_strings_of_lines() {
    let listed = browser_tools();
    let out = server_tools("chrome", false, &listed[..2], &[], &[], None);
    let body = serde_json::to_value(&out).unwrap();
    assert_eq!(body["count"], 2);
    assert!(body["via_mcp_call_tool"].is_string(), "{body}");
    let keys: Vec<&str> = body
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(keys, ["count", "via_mcp_call_tool"], "no schema, no prefix");
    let counted = out.counted();
    assert_eq!(serde_json::to_value(&counted).unwrap(), json!({"count": 2}));
}

/// A model pastes a line of the listing as readily as a name.
#[test]
fn a_pasted_line_is_read_as_the_name_it_starts_with() {
    assert_eq!(pasted_names("echo"), ["echo"]);
    assert_eq!(pasted_names("  `echo`\n"), ["echo"]);
    assert_eq!(pasted_names("echo [read-only]"), ["echo"]);
    assert_eq!(
        pasted_names("mcp__fx__peek: Looks at it"),
        ["mcp__fx__peek: Looks at it", "mcp__fx__peek"]
    );
    assert_eq!(
        pasted_names("`mcp__fx__peek: Looks at it [read-only]`"),
        ["mcp__fx__peek: Looks at it", "mcp__fx__peek"]
    );
    // A name with a colon and no space after it is a name.
    assert_eq!(pasted_names("ns:tool"), ["ns:tool"]);
}

fn counted(counts: &[(&str, usize)]) -> BTreeMap<String, ServerTools> {
    counts
        .iter()
        .map(|(id, count)| {
            let listed = browser_tools();
            let mut listing = server_tools(id, false, &listed[..1], &[], &[], None);
            listing.count = *count;
            ((*id).to_owned(), listing.counted())
        })
        .collect()
}

/// The budget is three quarters of what the window offloads at, counted in
/// characters, not bytes.
#[test]
fn the_budget_is_three_quarters_of_the_offload_budget_counted_in_characters() {
    assert_eq!(
        listing_budget(capabilities_core::spill::OFFLOAD_THRESHOLD),
        3_000
    );
    assert_eq!(listing_budget(1_000), 750);
    let listed = vec![McpTool::new("é".repeat(10), "ü".repeat(10), schema())];
    let out = server_tools("s", false, &listed, &[], &[], None);
    assert_eq!(out.lines_len(), 10 + 2 + 10);
}

#[test]
fn the_servers_to_ask_for_are_named_whole_with_their_counts() {
    let next = narrow_next(&counted(&[("a", 12), ("b/c", 30)]), None);
    assert_eq!(
        next,
        "Too long to list for every server at once. Call `mcp_list_tools` again with \
         `server` set to one of these names, each with its number of tools: `a` (12), `b/c` \
         (30)."
    );
    // More names than fit: the first that fit whole, and how many are left.
    let ids: Vec<String> = (0..60)
        .map(|n| format!("plugin-number-{n}/server"))
        .collect();
    let many: Vec<(&str, usize)> = ids.iter().map(|id| (id.as_str(), 9)).collect();
    let next = narrow_next(&counted(&many), None);
    assert!(
        next.len() <= capabilities_core::MAX_NEXT_BYTES,
        "{}",
        next.len()
    );
    assert!(next.contains(", and ") && next.contains(" more."), "{next}");
    let named = next.matches("/server` (9)").count();
    assert!(named > 5 && named < 60, "{named}");
    // A name too long to fit whole is never cut: the call is left general.
    let long = "x".repeat(700);
    let next = narrow_next(&counted(&[(long.as_str(), 3)]), None);
    assert!(!next.contains('x'), "{next}");
    assert!(next.contains("one server's name"), "{next}");
    // An id that does not fit is skipped, and the ones after it that fit
    // are named; the name left out is counted.
    let next = narrow_next(&counted(&[("a", 1), (long.as_str(), 2), ("c", 3)]), None);
    assert!(next.ends_with("`a` (1), `c` (3), and 1 more."), "{next}");
    assert!(!next.contains('x'), "{next}");
    // A call that named a tool no server has says so first.
    let next = narrow_next(&counted(&[("a", 1), ("b", 2)]), Some("nope"));
    assert!(
        next.starts_with("No tool \"nope\" on any of these servers. Too long"),
        "{next}"
    );
    assert!(next.ends_with("`a` (1), `b` (2)."), "{next}");
}

/// Two tools whose names are one key are one tool to call: one line.
#[test]
fn two_tools_of_one_reserved_name_are_one_line() {
    let alias = ToolAlias {
        canonical: capabilities_core::CanonicalTool::WebSearch,
        server: "p".to_owned(),
        tool: "web_search_exa".to_owned(),
        args: BTreeMap::new(),
    };
    let listed = [tool_named("Web_Search_Exa"), tool_named("web_search_exa")];
    let out = server_tools("p/p", false, &listed, &[], &[alias], None);
    assert_eq!(
        out.tools.as_deref(),
        Some("web_search: Search the web for information [read-only]")
    );
    assert_eq!(out.count, 1);
    assert_eq!(out.via_mcp_call_tool, None);
    // Not served (not published): the tool is listed as the server has it.
    let out = server_tools("p/p", false, &listed, &[], &[], None);
    assert_eq!(lines(out.via_mcp_call_tool.as_deref()).len(), 2);
}

fn tool_named(name: &str) -> McpTool {
    McpTool::new(name.to_owned(), "Searches.", schema())
}
