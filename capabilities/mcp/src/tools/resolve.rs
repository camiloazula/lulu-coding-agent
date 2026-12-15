//! What a tool's server or tool name resolves to.

use crate::names::ServerNames;
use crate::servers::McpState;
use crate::tool_listing::pasted_names;

/// The alias that serves the canonical tool `given` names on server `id`:
/// the server's own name for it, a line of a listing or a quoted name
/// ([`pasted_names`]), the `mcp__` name the tool had before it was reserved,
/// or the canonical name. `None` when `given` is no such tool, and when the
/// server publishes a tool of that name (a wrapper's `mcp__` name, a tool's
/// own name): the reserved tool takes no name, so a sibling may now hold its
/// old one, and a server may have a real tool called `web_search`. With
/// `spelled_only`, only the `mcp__` names it had count: neither the server's
/// own name for the tool nor the canonical name does.
pub(crate) fn reserved_in(
    state: &McpState,
    names: &ServerNames,
    id: &str,
    given: &str,
    spelled_only: bool,
) -> Option<capabilities_core::ToolAlias> {
    let cfg = state.servers.get(id)?;
    pasted_names(given).iter().find_map(|name| {
        if state.tools.iter().any(|tool| {
            tool.server == id && (tool.exposed_name == *name || tool.original_name == *name)
        }) {
            return None;
        }
        cfg.reserved(name)
            .filter(|_| !spelled_only)
            .or_else(|| {
                cfg.aliases().iter().find(|alias| {
                    (!spelled_only && alias.canonical.as_str() == name)
                        || names.spellings(id, &alias.tool).contains(name)
                })
            })
            .cloned()
    })
}

/// A server the model named: its id, and the name it is shown by.
pub(crate) struct Resolved {
    pub(crate) id: String,
    pub(crate) name: String,
}
