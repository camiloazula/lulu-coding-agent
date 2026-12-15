//! What each MCP server is called, to the model and to the people who read it.
//!
//! A server has an id (the key the capability keeps it under: the user's own
//! name, or `<plugin>/<server>` for a plugin's) and a name, the short form the
//! model is shown and may pass back as `server`:
//!
//! - a server the user configured: its name is its id;
//! - a plugin's server named like its plugin (the plugin's main server): the
//!   plugin's name, unless the user configured a server of that name, which
//!   keeps it;
//! - any other plugin server: `<plugin>/<server>`, which is also its id.
//!
//! A tool is exposed as `mcp__<plugin>__<optional server>__<tool>`: the parts
//! of the name, then the tool, joined by `__`. A server's name holds no `__`
//! (`capabilities_core::server_name_problem`) and the tool part is sanitized
//! with runs of `_` collapsed, so a name splits one way, and a name never
//! changes because another server was added. Pure: nothing here reads state.

use std::collections::BTreeMap;

use capabilities_core::MAX_TOOL_NAME_LEN;

use super::dynamic_tools::{clamp_tool_name, sanitize_name};
use super::server_config::ServerConfig;

/// One server: the name the model is shown and the parts its tools' names are
/// made of.
#[derive(Debug, Clone, PartialEq, Eq)]
struct NamedServer {
    name: String,
    parts: Vec<String>,
    /// The parts it has when nothing displaces it: for a plugin's main server
    /// that goes by `<plugin>/<plugin>` because the user has a server of the
    /// plugin's name, the plugin's alone.
    home: Option<Vec<String>>,
}

/// The names of the servers configured, by id.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct ServerNames {
    by_id: BTreeMap<String, NamedServer>,
    /// Name to id.
    by_name: BTreeMap<String, String>,
}

impl ServerNames {
    /// The names of `servers`. A refused server has none: it is never called.
    pub(super) fn of(servers: &BTreeMap<String, ServerConfig>) -> Self {
        Self::from_ids(
            servers
                .iter()
                .filter(|(_, config)| config.refusal().is_none())
                .map(|(id, config)| (id.as_str(), config.plugin())),
        )
    }

    /// The names of servers given as `(id, plugin)`: the plugin that declared
    /// a plugin's server, `None` for one the user configured.
    pub(super) fn from_ids<'a>(
        entries: impl IntoIterator<Item = (&'a str, Option<&'a str>)>,
    ) -> Self {
        let entries: Vec<(&str, Option<&str>)> = entries.into_iter().collect();
        let user_ids: Vec<&str> = entries
            .iter()
            .filter(|(_, plugin)| plugin.is_none())
            .map(|(id, _)| *id)
            .collect();
        let mut names = Self::default();
        for (id, plugin) in &entries {
            let named = match plugin {
                None => NamedServer {
                    name: (*id).to_owned(),
                    parts: vec![sanitize_name(id)],
                    home: None,
                },
                Some(plugin) => {
                    let server = id
                        .strip_prefix(*plugin)
                        .and_then(|rest| rest.strip_prefix('/'))
                        .unwrap_or(id);
                    // The name is the one people are shown too.
                    let name = capabilities_core::mcp_server_name(
                        id,
                        Some(plugin),
                        user_ids.iter().copied(),
                    );
                    if name == *plugin {
                        NamedServer {
                            name,
                            parts: vec![sanitize_name(plugin)],
                            home: None,
                        }
                    } else {
                        NamedServer {
                            name: (*id).to_owned(),
                            parts: vec![sanitize_name(plugin), sanitize_name(server)],
                            // A main server the user's server displaced.
                            home: (server == *plugin).then(|| vec![sanitize_name(plugin)]),
                        }
                    }
                }
            };
            names.by_name.insert(named.name.clone(), (*id).to_owned());
            names.by_id.insert((*id).to_owned(), named);
        }
        names
    }

    /// The name of server `id`; the id itself for one that has none.
    pub(super) fn name_of<'a>(&'a self, id: &'a str) -> &'a str {
        self.by_id.get(id).map_or(id, |named| named.name.as_str())
    }

    /// The id of the server `given` names: its name, or its id. Exact.
    pub(super) fn resolve(&self, given: &str) -> Option<&str> {
        if let Some(id) = self.by_name.get(given) {
            return Some(id);
        }
        self.by_id.get_key_value(given).map(|(id, _)| id.as_str())
    }

    /// The exposed name of `tool` of server `id`:
    /// `mcp__<name parts>__<tool>`, clamped to [`MAX_TOOL_NAME_LEN`].
    #[cfg(test)]
    pub(super) fn tool_name(&self, id: &str, tool: &str) -> String {
        self.exposed(id, tool).0
    }

    /// [`Self::tool_name`], and whether the clamp cut it.
    pub(super) fn exposed(&self, id: &str, tool: &str) -> (String, bool) {
        self.compose(id, tool, false)
    }

    /// The name `tool` of server `id` has when nothing displaces it, when that
    /// is not the one it has now.
    /// Whether the clamp cut it, as [`Self::exposed`] says of the other.
    pub(super) fn home(&self, id: &str, tool: &str) -> Option<(String, bool)> {
        self.by_id.get(id)?.home.as_ref()?;
        Some(self.compose(id, tool, true))
    }

    /// The `mcp__` names `tool` of server `id` has, or had before it was
    /// reserved: the exposed name and the home name. A model that saw one
    /// passes it back, and is told the name to call instead.
    pub(super) fn spellings(&self, id: &str, tool: &str) -> Vec<String> {
        let mut spellings = vec![self.exposed(id, tool).0];
        spellings.extend(self.home(id, tool).map(|(name, _)| name));
        spellings
    }

    fn compose(&self, id: &str, tool: &str, at_home: bool) -> (String, bool) {
        let fallback;
        let parts: &[String] = if let Some(named) = self.by_id.get(id) {
            match (&named.home, at_home) {
                (Some(home), true) => home,
                _ => &named.parts,
            }
        } else {
            fallback = [sanitize_name(id)];
            &fallback
        };
        let mut composed = String::from(capabilities_core::MCP_TOOL_PREFIX);
        for part in parts {
            composed.push_str(part);
            composed.push_str("__");
        }
        composed.push_str(&sanitize_name(tool));
        let clamped = composed.len() > MAX_TOOL_NAME_LEN;
        (clamp_tool_name(composed, MAX_TOOL_NAME_LEN), clamped)
    }

    /// The names of the servers `given` may have meant: the plugin's name, the
    /// server's name inside its plugin, the parts of its tools' names joined
    /// by `__`, or a tool's exposed name (`mcp__<parts>__<tool>`) or its start
    /// (`mcp__<parts>`), which a model pastes. Several when it fits several:
    /// the caller guesses nothing then.
    pub(super) fn guess(&self, given: &str) -> Vec<&str> {
        if let Some(rest) = given.strip_prefix(capabilities_core::MCP_TOOL_PREFIX) {
            return self.guess_from_tool_name(rest);
        }
        self.by_id
            .iter()
            .filter(|(id, named)| {
                id.split_once('/')
                    .is_some_and(|(plugin, server)| plugin == given || server == given)
                    || (named.parts.len() > 1 && named.parts.join("__") == given)
            })
            .map(|(_, named)| named.name.as_str())
            .collect()
    }

    /// The servers whose parts start `rest`, a tool's exposed name without
    /// `mcp__`: the ones with the most parts, since a tool's name holds no
    /// `__` and `p__s__t` is the tool `t` of `p/s`, never the tool `s__t`
    /// of `p`.
    fn guess_from_tool_name(&self, rest: &str) -> Vec<&str> {
        let starts = |named: &NamedServer| {
            let joined = named.parts.join("__");
            rest == joined
                || rest
                    .strip_prefix(joined.as_str())
                    .is_some_and(|tail| tail.starts_with("__"))
        };
        let fits: Vec<&NamedServer> = self.by_id.values().filter(|named| starts(named)).collect();
        let most = fits.iter().map(|named| named.parts.len()).max();
        fits.into_iter()
            .filter(|named| Some(named.parts.len()) == most)
            .map(|named| named.name.as_str())
            .collect()
    }
}
