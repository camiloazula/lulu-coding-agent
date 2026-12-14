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
mod tests;
