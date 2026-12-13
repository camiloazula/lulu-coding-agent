//! What a refused or failed call is answered with: the error texts that name the call to make
//! next, cut so the call is never the part the envelope cuts.

use capabilities_core::{CanonicalTool, MAX_ERROR_BYTES};

use crate::names::ServerNames;

/// The most bytes of a server id or tool name that a summary repeats. A
/// summary is for a person and is cut by the envelope anyway; an error is not
/// cut here ([`first_fitting`], [`ending_with`]), since a cut name is one the
/// model may send.
pub(crate) const SUMMARY_NAME_BYTES: usize = 48;

/// `text` cut to at most `max` bytes at a character, with `…` where it was cut.
pub(crate) fn clip(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_owned();
    }
    let mut cut = max.saturating_sub('…'.len_utf8());
    while !text.is_char_boundary(cut) {
        cut -= 1;
    }
    format!("{}…", &text[..cut])
}

/// The least bytes of what the server said that an error keeps before it gives
/// up a name in the call it ends with.
const MIN_SAID: usize = 60;

/// The call that gets one tool's argument schema, in words that name what to
/// pass.
fn schema_call(server: &str, tool: &str) -> String {
    format!("call mcp_list_tools with server \"{server}\" and tool \"{tool}\" to get the tool's argument schema")
}

/// The call that shows a server's tools.
fn tools_call(server: &str) -> String {
    format!("call mcp_list_tools with server \"{server}\" to see its tools")
}

/// The call that shows the servers, when no name fits.
const SERVERS_CALL: &str = "call mcp_list_servers to see the servers";

/// The first of `sentences` that fits [`MAX_ERROR_BYTES`], the most specific
/// first; the last, which repeats no name, when none does. A name is never cut:
/// a sentence that cannot hold it whole gives it up.
fn first_fitting(sentences: Vec<String>) -> String {
    let fits = sentences
        .iter()
        .position(|sentence| sentence.len() <= MAX_ERROR_BYTES)
        .unwrap_or(sentences.len() - 1);
    sentences.into_iter().nth(fits).unwrap_or_default()
}

/// `lead`, what the server `said` and the first of `tails` (the call to make
/// next, the most specific first) that leaves [`MIN_SAID`] bytes of the
/// server's words in [`MAX_ERROR_BYTES`]; the server's words are cut to what
/// is left, so that the call, at the end, is never the part the envelope cuts.
fn ending_with(lead: &str, said: &str, tails: &[String]) -> String {
    let said = said.split_whitespace().collect::<Vec<_>>().join(" ");
    let tail = tails
        .iter()
        .find(|tail| lead.len() + tail.len() + MIN_SAID <= MAX_ERROR_BYTES)
        .or(tails.last())
        .map_or("", String::as_str);
    let room = MAX_ERROR_BYTES.saturating_sub(lead.len() + tail.len());
    format!("{lead}{}{tail}", clip(&said, room))
}

/// The error of a call to the tool a canonical name reserves. When the
/// canonical tool is published the server's own tool for it is called as
/// `canonical`, with its arguments, never through `mcp_call_tool` (the tool may
/// not be loaded yet, so the arguments are named). When it is not (the server
/// does not list the tool, or is down) there is nothing to call instead, and
/// the error says so.
pub(crate) fn reserved_tool(
    server: &str,
    tool: &str,
    canonical: CanonicalTool,
    available: bool,
) -> String {
    let name = canonical.as_str();
    if !available {
        return first_fitting(vec![
            format!(
                "\"{tool}\" on MCP server \"{server}\" is reserved for {name}, which is not \
                 available here. Next: {SERVERS_CALL}."
            ),
            format!(
                "That tool is reserved for {name}, which is not available here. Next: \
                 {SERVERS_CALL}."
            ),
        ]);
    }
    let arguments = canonical
        .arguments()
        .into_iter()
        .map(|(argument, required)| {
            if required {
                argument
            } else {
                format!("optional {argument}")
            }
        })
        .collect::<Vec<_>>()
        .join(", ");
    first_fitting(vec![
        format!(
            "\"{tool}\" on MCP server \"{server}\" is served as {name}, not through \
             mcp_call_tool. Next: call {name} ({arguments})."
        ),
        format!("That tool is served as {name}, not through mcp_call_tool. Next: call {name}."),
    ])
}

/// The error of a call to a tool the server does not list.
pub(crate) fn unknown_tool(server: &str, tool: &str) -> String {
    first_fitting(vec![
        format!(
            "No tool \"{tool}\" on MCP server \"{server}\". Next: {}.",
            tools_call(server)
        ),
        format!(
            "No such tool on MCP server \"{server}\". Next: {}.",
            tools_call(server)
        ),
        format!("No such tool on that MCP server. Next: {SERVERS_CALL}."),
    ])
}

/// The error of a call that names a server that is not configured. When
/// `given` reads as exactly one of the servers (a plugin's name, the server's
/// name inside its plugin, or the parts of its tools' names joined by `__`)
/// the error says the name to pass; otherwise it sends the model to the list,
/// since a guess between two servers is a call to the wrong one.
pub(crate) fn unknown_server(given: &str, names: &ServerNames) -> String {
    match names.guess(given).as_slice() {
        [name] => first_fitting(vec![
            format!("No MCP server \"{given}\". Pass server \"{name}\"."),
            format!("No such MCP server. Pass server \"{name}\"."),
            format!("No such MCP server. Next: {SERVERS_CALL}."),
        ]),
        _ => first_fitting(vec![
            format!("No MCP server \"{given}\". Next: {SERVERS_CALL}."),
            format!("No such MCP server. Next: {SERVERS_CALL}."),
        ]),
    }
}

/// The error of a call whose `tool` is a line of a listing, or quoted: refused
/// before anything is sent, since the approval was drawn from the text as
/// given, with the name to pass.
pub(crate) fn clean_name_wanted(server: &str, given: &str, clean: &str) -> String {
    first_fitting(vec![
        format!("No tool \"{given}\" on MCP server \"{server}\". Pass tool \"{clean}\"."),
        format!("No such tool on MCP server \"{server}\". Pass tool \"{clean}\"."),
        "No such tool on that MCP server. Pass the tool's name alone, as a listing starts its \
         line."
            .to_owned(),
    ])
}

/// The error of a call whose arguments the server refused.
pub(crate) fn rejection(server: &str, tool: &str, said: &str) -> String {
    ending_with(
        "The server rejected the arguments: ",
        said,
        &[
            format!(". Next: {}.", schema_call(server, tool)),
            format!(". Next: {}.", tools_call(server)),
            format!(". Next: {SERVERS_CALL}."),
        ],
    )
}

/// The error of a call the server refused when it could not be asked whether
/// it lists the tool: nothing is promised of the tool.
pub(crate) fn refusal(server: &str, said: &str) -> String {
    ending_with(
        "The server refused the call: ",
        said,
        &[
            format!(". Next: see the server's tools with mcp_list_tools, server \"{server}\"."),
            format!(". Next: {SERVERS_CALL}."),
        ],
    )
}

/// The error of a reply the server marked `isError`: its words are in `data`,
/// and nothing is promised of the tool, since a plain failure of a tool that
/// exists is the common case.
pub(crate) fn is_error_reply(server: &str) -> String {
    let said = "the server reported isError: true for this call; its reply is in data.";
    first_fitting(vec![
        format!(
            "{said} If the tool name or its arguments were wrong, see the server's tools with \
             mcp_list_tools, server \"{server}\"."
        ),
        format!("{said} If the tool name or its arguments were wrong, {SERVERS_CALL}."),
    ])
}
