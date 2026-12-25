//! What a plugin is made of, listed for a person to agree to, and what differs
//! between two of them: its parts ([`PartsListing`]) and its files
//! ([`FileDigests`]).
//!
//! Every word of a plugin's own (a hook's command, a server's name, its `why`,
//! a file's name) is cleaned as the sheet cleans it before it is shown, and
//! holds no `·` of its own: that mark separates what lulu says of a server, so
//! a command cannot write one of lulu's words after itself.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::Path;

use capabilities_core::PluginMcpTransport;
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

use crate::plugin::Plugin;
use crate::sheet::{one_line, server_row, ServerRow, LINE_CHARS};
use crate::source::without_credentials;
use crate::trust::{hex, walk, Content};

/// The most file names one `files:` line holds.
const MAX_NAMED_FILES: usize = 20;
/// The variables lulu itself gives every server.
const OWN_VARIABLES: [&str; 2] = ["PLUGIN_ROOT", "PLUGIN_DATA"];

/// A plugin's words, whole: no character a terminal would obey, one line, and
/// no `·`.
fn plugin_words(text: &str) -> String {
    capabilities_core::sanitize_text(text)
        .chars()
        .map(|ch| match ch {
            '·' => '.',
            ch if ch.is_whitespace() => ' ',
            ch => ch,
        })
        .collect()
}

/// One hook.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HookPart {
    /// The hook point (`before_tool`).
    pub point: String,
    /// The program and its arguments.
    pub command: String,
    pub is_async: bool,
}

impl HookPart {
    fn words(&self) -> String {
        let mark = if self.is_async { "  (async)" } else { "" };
        format!("{}  {}{mark}", self.point, one_line(&self.command))
    }
}

/// One server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerPart {
    pub name: String,
    /// Its command line, or its address without credentials.
    pub starts: String,
    /// lulu guards what it sends.
    pub guarded: bool,
    /// The names of the variables `mcp.json` sets for it, never a value.
    pub env: Vec<String>,
    /// The names of the headers sent to it, never a value.
    pub headers: Vec<String>,
}

impl ServerPart {
    fn words(&self) -> String {
        let mut line = format!("{} · {}", one_line(&self.name), one_line(&self.starts));
        if self.guarded {
            line.push_str(" · ");
            line.push_str(ServerRow::GUARDED);
        }
        for (label, names) in [("env", &self.env), ("headers", &self.headers)] {
            if !names.is_empty() {
                line.push_str(" · ");
                line.push_str(label);
                line.push_str(": ");
                line.push_str(&one_line(&names.join(", ")));
            }
        }
        line
    }
}

/// A server that runs outside the OS sandbox.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutsidePart {
    pub server: String,
    /// Why, in the plugin's words.
    pub why: String,
}

impl OutsidePart {
    fn words(&self) -> String {
        format!(
            "{} · the plugin says: {}",
            one_line(&self.server),
            one_line(&self.why)
        )
    }
}

/// The parts of a plugin that run or are asked for.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PartsListing {
    pub hooks: Vec<HookPart>,
    pub servers: Vec<ServerPart>,
    pub outside_sandbox: Vec<OutsidePart>,
    pub skills: Vec<String>,
    /// Each server's keys, as `<plugin>/<server>: BRAVE_API_KEY (label)`.
    pub secrets: Vec<String>,
}

impl PartsListing {
    /// The parts of `plugin`. Nothing of it is run.
    #[must_use]
    pub fn of(plugin: &Plugin) -> Self {
        let guarded = plugin
            .hooks
            .egress_proxy
            .as_ref()
            .map(|stanza| stanza.server.as_str());
        let servers = plugin
            .mcp_servers
            .iter()
            .map(|server| {
                let row = server_row(server, guarded == Some(server.name.as_str()), None);
                let (starts, env, headers) = match &server.transport {
                    PluginMcpTransport::Stdio { env, .. } => (
                        row.starts,
                        env.keys()
                            .filter(|name| !OWN_VARIABLES.contains(&name.as_str()))
                            .map(|name| plugin_words(name))
                            .collect(),
                        Vec::new(),
                    ),
                    PluginMcpTransport::Http { headers, .. } => (
                        without_credentials(&row.starts),
                        Vec::new(),
                        headers.keys().map(|name| plugin_words(name)).collect(),
                    ),
                };
                ServerPart {
                    name: plugin_words(&row.name),
                    starts: plugin_words(&starts),
                    guarded: row.guarded,
                    env,
                    headers,
                }
            })
            .collect();
        let outside_sandbox = plugin
            .hooks
            .outside_sandbox
            .iter()
            .filter(|declared| {
                plugin
                    .mcp_servers
                    .iter()
                    .any(|server| server.name == declared.server)
            })
            .map(|declared| OutsidePart {
                server: plugin_words(&declared.server),
                why: plugin_words(&declared.why),
            })
            .collect();
        Self {
            hooks: plugin
                .hooks
                .entries
                .iter()
                .map(|(point, spec)| HookPart {
                    point: point.as_str().to_owned(),
                    command: plugin_words(&spec.command.join(" ")),
                    is_async: spec.is_async,
                })
                .collect(),
            servers,
            outside_sandbox,
            skills: plugin
                .skills
                .iter()
                .map(|name| plugin_words(name))
                .collect(),
            secrets: plugin
                .server_secrets()
                .iter()
                .map(|secrets| plugin_words(&secrets.asks_for()))
                .collect(),
        }
    }

    /// The listing, a line for each part and `none` where there is none.
    #[must_use]
    pub fn lines(&self) -> Vec<String> {
        let mut lines = Vec::new();
        let mut part = |label: &str, words: Vec<String>| {
            if words.is_empty() {
                lines.push(format!("  {label}: none"));
            } else {
                lines.extend(words.iter().map(|words| format!("  {label}: {words}")));
            }
        };
        part("hooks", self.hooks.iter().map(HookPart::words).collect());
        part(
            "servers",
            self.servers.iter().map(ServerPart::words).collect(),
        );
        part(
            "outside the OS sandbox",
            self.outside_sandbox
                .iter()
                .map(OutsidePart::words)
                .collect(),
        );
        let skills = (!self.skills.is_empty()).then(|| one_line(&self.skills.join(", ")));
        part("skills", skills.into_iter().collect());
        part(
            "asks for a key",
            self.secrets.iter().map(|asked| one_line(asked)).collect(),
        );
        lines
    }

    /// Whether a command is too long for [`Self::lines`] to show whole.
    #[must_use]
    pub fn cuts_a_command(&self) -> bool {
        let long = |text: &str| text.chars().count() > LINE_CHARS;
        self.hooks.iter().any(|hook| long(&hook.command))
            || self.servers.iter().any(|server| long(&server.starts))
    }

    /// What is in this listing and not in `earlier`, and the other way round.
    #[must_use]
    pub fn changes_from(&self, earlier: &Self) -> Vec<String> {
        let mut changes = Vec::new();
        added_and_removed(
            &mut changes,
            (&self.hooks, &earlier.hooks),
            ("new hook", "removed hook"),
            HookPart::words,
        );
        added_and_removed(
            &mut changes,
            (&self.servers, &earlier.servers),
            ("new server", "removed server"),
            ServerPart::words,
        );
        added_and_removed(
            &mut changes,
            (&self.outside_sandbox, &earlier.outside_sandbox),
            (
                "now outside the OS sandbox",
                "no longer outside the OS sandbox",
            ),
            OutsidePart::words,
        );
        added_and_removed(
            &mut changes,
            (&self.skills, &earlier.skills),
            ("new skill", "removed skill"),
            |name| one_line(name),
        );
        added_and_removed(
            &mut changes,
            (&self.secrets, &earlier.secrets),
            ("asks for a new key", "no longer asks for a key"),
            |asked| one_line(asked),
        );
        changes
    }
}

/// Push to `changes` what `lists.0` holds and `lists.1` does not, as
/// `words.0`, then the other way round, as `words.1`.
fn added_and_removed<T: PartialEq>(
    changes: &mut Vec<String>,
    lists: (&[T], &[T]),
    words: (&str, &str),
    say: impl Fn(&T) -> String,
) {
    let (now, earlier) = lists;
    for part in now.iter().filter(|part| !earlier.contains(part)) {
        changes.push(format!("{}: {}", words.0, say(part)));
    }
    for part in earlier.iter().filter(|part| !now.contains(part)) {
        changes.push(format!("{}: {}", words.1, say(part)));
    }
}

/// The hash of each file of a folder, by its path from the folder with `/`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileDigests(pub BTreeMap<String, String>);

impl FileDigests {
    /// The files under `dir`, a link by the path it holds. `None` where
    /// [`crate::content_hash`] is: the same folders, under the same caps.
    #[must_use]
    pub fn of(dir: &Path) -> Option<Self> {
        let mut files = BTreeMap::new();
        walk(dir, |relative, content| {
            let digest = match content {
                Content::Folder => return,
                Content::File { bytes } => hex(&Sha256::digest(bytes)),
                Content::Link { target } => {
                    let held = target.as_os_str().as_encoded_bytes();
                    format!("link:{}", hex(&Sha256::digest(held)))
                }
            };
            let name = capabilities_core::workspace_fs::slash_spelled(relative);
            files.insert(name, digest);
        })?;
        Some(Self(files))
    }

    /// The files that differ from `earlier`.
    #[must_use]
    pub fn changes_from(&self, earlier: &Self) -> FileChanges {
        let mut changes = FileChanges::default();
        let names: BTreeSet<&String> = self.0.keys().chain(earlier.0.keys()).collect();
        for name in names {
            match (earlier.0.get(name), self.0.get(name)) {
                (Some(before), Some(now)) if before == now => continue,
                (Some(_), Some(_)) => changes.changed += 1,
                (None, _) => changes.added += 1,
                (_, None) => changes.removed += 1,
            }
            changes.names.push(name.clone());
        }
        changes
    }
}

/// How two folders' files differ.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FileChanges {
    pub changed: usize,
    pub added: usize,
    pub removed: usize,
    /// Every file that differs, by name.
    pub names: Vec<String>,
}

impl FileChanges {
    /// `2 changed, 1 added, 0 removed: mcp.json, …`, the first twenty names.
    #[must_use]
    pub fn words(&self) -> String {
        let mut words = format!(
            "{} changed, {} added, {} removed",
            self.changed, self.added, self.removed
        );
        let named: Vec<String> = self
            .names
            .iter()
            .take(MAX_NAMED_FILES)
            .map(|name| one_line(name))
            .collect();
        if !named.is_empty() {
            words.push_str(": ");
            words.push_str(&named.join(", "));
        }
        let more = self.names.len().saturating_sub(MAX_NAMED_FILES);
        if more > 0 {
            let _ = write!(words, ", and {more} more");
        }
        words
    }
}

#[cfg(test)]
mod tests;
