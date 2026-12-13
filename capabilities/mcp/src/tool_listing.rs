//! The answer of `mcp_list_tools`.
//!
//! A server such as a browser one lists dozens of tools, each with a full JSON
//! schema; the whole of it is tens of kilobytes, far past what the run loop
//! keeps of a result (it keeps the head and the tail and spills the rest). So
//! the listing names each tool with a line of what it does and no schema. A
//! schema comes only when the call asks for one tool by name.
//!
//! A line starts with exactly the name to call, and nothing is glued to it
//! that the model would copy into `tool`: `<name>: <description>`, with
//! ` [read-only]` after the description when the tool only reads. A server's
//! tools come in two fields, so the model never builds a name: `tools` holds
//! the ones that have an `mcp__` name, listed by it, and `via_mcp_call_tool`
//! the ones that have none, listed by the server's own name.
//!
//! A listing is sized for one server of about thirty tools at the largest
//! offload threshold ([`capabilities_core::spill::OFFLOAD_THRESHOLD`]); a
//! smaller window offloads sooner (`WindowPlan::offload_chars`, from 1,000
//! characters), and the run loop then spills the listing to a file that `read`
//! pages by line. A call for every server whose lines together pass
//! [`listing_budget`] answers with each server's count and the servers to ask
//! for ([`narrow_next`]); one named server is always listed whole.

use std::collections::BTreeMap;

use rmcp::model::Tool as McpTool;
use serde::Serialize;
use serde_json::Value;
use tool_macro::ToolResult;

use capabilities_core::ToolAlias;

use super::inventory::DiscoveredTool;
use super::server_config::name_key;

/// The most characters of a tool's description the listing keeps. With the name
/// and the punctuation around it, thirty-odd tools of one server stay under the
/// largest offload threshold.
const DESCRIPTION_CAP: usize = 60;

/// The most characters the lines of every server may come to together before a
/// listing of all of them gives each server's count only: three quarters of
/// the offload budget of the window (`WindowPlan::offload_chars`, which the
/// call's context gives), so 3,000 at the largest. It is a cap on the size of
/// this tool's result, as `repo_map`'s `MAP_BUDGET_CHARS` is on its map, and
/// not a threshold of its own: lines that the run loop would spill to a file
/// anyway are not worth a call, and the counts say which server to ask for. The
/// last quarter is room for the envelope and the counts.
pub(super) fn listing_budget(offload_chars: usize) -> usize {
    offload_chars / 4 * 3
}

/// The mark after a line of a tool that only reads.
const READ_ONLY_MARK: &str = " [read-only]";

/// The tools of one server.
#[derive(Debug, Clone, Serialize, ToolResult)]
#[schemars(description = "The tools of one server, one line each.")]
pub(crate) struct ServerTools {
    #[field(
        description = "How many tools the server has in this answer, `tools` and `via_mcp_call_tool` together."
    )]
    count: usize,
    #[field(
        description = "The tools you call by name, one a line: `<name>: <what it does>`, the name being an `mcp__` name, or a canonical name such as `web_search` for the server's tool that serves it; ` [read-only]` at the end of a line marks a tool that only reads. Absent when none has one, and when the answer gives counts only."
    )]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    tools: Option<String>,
    #[field(
        description = "The tools that have no `mcp__` name, one a line in the same form, the name being the server's own: call them with `mcp_call_tool`. Absent when none, and when the answer gives counts only."
    )]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    via_mcp_call_tool: Option<String>,
    #[field(
        description = "The input schema of the one tool the call named; absent when the call named none, or this server has no tool of that name."
    )]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    input_schema: Option<Value>,
}

impl ServerTools {
    /// The characters of the lines this listing holds.
    pub(super) fn lines_len(&self) -> usize {
        [&self.tools, &self.via_mcp_call_tool]
            .into_iter()
            .flatten()
            .map(|lines| lines.chars().count())
            .sum()
    }

    /// The listing with its lines left out: the count alone.
    pub(super) fn counted(&self) -> Self {
        Self {
            count: self.count,
            tools: None,
            via_mcp_call_tool: None,
            input_schema: None,
        }
    }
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

/// Whether `tool` is what a call for `name` asks: the tool of that name, or the
/// tool a served alias of `reserved` names when `name` is its canonical name
/// (`web_search`).
fn is_called(tool: &McpTool, reserved: &[ToolAlias], name: &str) -> bool {
    tool.name == name || {
        let key = name_key(&tool.name);
        !key.is_empty()
            && reserved
                .iter()
                .any(|alias| alias.canonical.as_str() == name && name_key(&alias.tool) == key)
    }
}

/// Whether `listed` holds a tool a call for `name` asks ([`is_called`]).
pub(super) fn has_tool(listed: &[McpTool], reserved: &[ToolAlias], name: &str) -> bool {
    listed.iter().any(|tool| is_called(tool, reserved, name))
}

/// The names a pasted `tool` of `mcp_list_tools` may mean, the likeliest first: a
/// model copies a line of a listing as readily as a name, with the backticks of
/// its own quoting. Only the read-only listing reads a name so; `mcp_call_tool`
/// sends its `tool` as given and uses this only to name the clean one it asks
/// for. The text trimmed of whitespace and backticks, without a trailing
/// ` [read-only]`; and, when that holds `: `, the part before the first one
/// (a line's name).
pub(super) fn pasted_names(text: &str) -> Vec<String> {
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    fn clean(text: &str) -> &str {
        let text = text.trim_matches(|c: char| c.is_whitespace() || c == '`');
        text.strip_suffix(READ_ONLY_MARK)
            .map_or(text, |rest| clean(rest))
    }
    let whole = clean(text);
    let mut names = vec![whole.to_owned()];
    if let Some((name, _)) = whole.split_once(": ") {
        names.push(clean(name).to_owned());
    }
    names
}

/// The listing of one server: `listed` is what the server answered,
/// `advertised` the `mcp__` tools discovery has published (of any server),
/// `reserved` the server's aliases: a tool one of them names is listed as its
/// canonical tool (`web_search: …`), the name to call, with the contract's
/// description and schema, never under its own name.
/// With `only`, the one tool of that name, with its schema.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(super) fn server_tools(
    server: &str,
    trusted: bool,
    listed: &[McpTool],
    advertised: &[DiscoveredTool],
    reserved: &[ToolAlias],
    only: Option<&str>,
) -> ServerTools {
    let mine: Vec<&DiscoveredTool> = advertised.iter().filter(|t| t.server == server).collect();
    let (mut named, mut via) = (Vec::new(), Vec::new());
    let mut input_schema = None;
    let mut reserved_listed = Vec::new();
    for tool in listed
        .iter()
        .filter(|tool| only.is_none_or(|name| is_called(tool, reserved, name)))
    {
        // A tool discovery did not publish (the server added it since, or it
        // is past the cap) has no `mcp__` name: it is called through
        // `mcp_call_tool`, by the server's own name.
        let key = name_key(&tool.name);
        if let Some(alias) = reserved
            .iter()
            .find(|alias| !key.is_empty() && name_key(&alias.tool) == key)
        {
            // Two tools of one key are one tool to call: one line.
            if !reserved_listed.contains(&alias.canonical) {
                reserved_listed.push(alias.canonical);
                let canonical = alias.canonical;
                let def = canonical.tool_def();
                let mut line = format!("{}: {}", canonical.as_str(), one_line(&def.description));
                if canonical.read_only() {
                    line.push_str(READ_ONLY_MARK);
                }
                named.push(line);
                if only.is_some() {
                    input_schema = Some(def.parameters);
                }
            }
            continue;
        }
        let published = mine.iter().find(|t| t.original_name == tool.name.as_ref());
        let mut line = published.map_or_else(|| tool.name.to_string(), |t| t.exposed_name.clone());
        let description = tool.description.as_deref().map(one_line);
        if let Some(description) = description.filter(|text| !text.is_empty()) {
            line.push_str(": ");
            line.push_str(&description);
        }
        let reads_only = trusted
            && tool
                .annotations
                .as_ref()
                .and_then(|annotations| annotations.read_only_hint)
                == Some(true);
        if reads_only {
            line.push_str(READ_ONLY_MARK);
        }
        if published.is_some() {
            named.push(line);
        } else {
            via.push(line);
        }
        if only.is_some() {
            input_schema = Some(Value::Object((*tool.input_schema).clone()));
        }
    }
    ServerTools {
        count: named.len() + via.len(),
        tools: (!named.is_empty()).then(|| named.join("\n")),
        via_mcp_call_tool: (!via.is_empty()).then(|| via.join("\n")),
        input_schema,
    }
}

/// What a listing of every server says when it is too long to show: the
/// servers to ask for one at a time, each with its number of tools. As many as
/// fit whole in [`capabilities_core::MAX_NEXT_BYTES`], since a name cut in two is
/// one a model may send; the rest are counted.
pub(super) fn narrow_next(
    servers: &BTreeMap<String, ServerTools>,
    no_such_tool: Option<&str>,
) -> String {
    let lead = no_such_tool.map_or_else(String::new, |tool| {
        format!("No tool \"{tool}\" on any of these servers. ")
    });
    let before = format!(
        "{lead}Too long to list for every server at once. Call `mcp_list_tools` again with \
         `server` set to one of these names, each with its number of tools: "
    );
    let after = ".";
    // `, and 9999 more` is the room the count of the rest may take.
    let room = capabilities_core::MAX_NEXT_BYTES
        .saturating_sub(before.len() + after.len() + ", and 9999 more".len());
    let mut listed = String::new();
    let mut named = 0;
    for (id, listing) in servers {
        let item = format!("`{id}` ({})", listing.count);
        let joined = if named == 0 { 0 } else { ", ".len() };
        // A name that does not fit is left out, and a shorter one after it may.
        if listed.len() + joined + item.len() > room {
            continue;
        }
        if named > 0 {
            listed.push_str(", ");
        }
        listed.push_str(&item);
        named += 1;
    }
    if named == 0 {
        return format!(
            "{lead}Too long to list for every server at once. Call `mcp_list_tools` again with \
             `server` set to one server's name."
        );
    }
    let rest = servers.len() - named;
    let more = if rest > 0 {
        format!(", and {rest} more")
    } else {
        String::new()
    };
    format!("{before}{listed}{more}{after}")
}

#[cfg(test)]
mod tests {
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
        let names =
            ServerNames::from_ids([(server, server.split_once('/').map(|(plugin, _)| plugin))]);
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
}
