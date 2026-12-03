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

use super::dynamic_tools::{clamp_tool_name, sanitize_name};
use super::{ServerConfig, MAX_TOOL_NAME_LEN};

/// One server: the name the model is shown and the parts its tools' names are
/// made of.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Named {
    name: String,
    parts: Vec<String>,
}

/// The names of the servers configured, by id.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct ServerNames {
    by_id: BTreeMap<String, Named>,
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
        let user_has = |name: &str| {
            entries
                .iter()
                .any(|(id, plugin)| plugin.is_none() && *id == name)
        };
        let mut names = Self::default();
        for (id, plugin) in &entries {
            let named = match plugin {
                None => Named {
                    name: (*id).to_owned(),
                    parts: vec![sanitize_name(id)],
                },
                Some(plugin) => {
                    let server = id
                        .strip_prefix(*plugin)
                        .and_then(|rest| rest.strip_prefix('/'))
                        .unwrap_or(id);
                    if server == *plugin && !user_has(plugin) {
                        Named {
                            name: (*plugin).to_owned(),
                            parts: vec![sanitize_name(plugin)],
                        }
                    } else {
                        Named {
                            name: (*id).to_owned(),
                            parts: vec![sanitize_name(plugin), sanitize_name(server)],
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
    pub(super) fn tool_name(&self, id: &str, tool: &str) -> String {
        let fallback;
        let parts: &[String] = if let Some(named) = self.by_id.get(id) {
            &named.parts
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
        clamp_tool_name(composed, MAX_TOOL_NAME_LEN)
    }

    /// The names of the servers `given` may have meant: the plugin's name, the
    /// server's name inside its plugin, or the parts of its tools' names
    /// joined by `__`. Several when it fits several: the caller guesses
    /// nothing then.
    pub(super) fn guess(&self, given: &str) -> Vec<&str> {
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
}
