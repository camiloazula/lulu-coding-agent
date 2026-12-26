//! What a plugin is made of, listed for a person to agree to, and what differs
//! between two of them: its parts ([`PartsListing`]) and its files
//! ([`FileDigests`]).
//!
//! The one rule for showing a plugin's own text (a hook's command, a server's
//! name, its `why`, a file's name, its version), wherever it is shown, is
//! here ([`shown`], [`shown_version`]). A character that draws nothing or is
//! obeyed is marked, never removed, which could show another word; a line
//! break is `⏎` and a run of spaces one space; there is no `·`, the mark that
//! separates what lulu says of a part, so a command cannot write one of lulu's
//! words after itself; and a long line is cut, which lulu then says.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::Path;

use capabilities_core::PluginMcpTransport;
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

use super::semver::Version;
use crate::plugin::Plugin;
use crate::sheet::{server_row, ServerRow, LINE_CHARS};
use crate::source::without_credentials;
use crate::trust::{hex, walk, Content};

/// The most file names one `files:` line holds.
const MAX_NAMED_FILES: usize = 20;
/// The most characters of a version lulu shows.
const MAX_VERSION_CHARS: usize = 40;
/// What stands for a line break in a plugin's words.
const LINE_BREAK: char = '⏎';
/// The variables lulu itself gives every server.
const OWN_VARIABLES: [&str; 2] = ["PLUGIN_ROOT", "PLUGIN_DATA"];

/// A plugin's words, whole, as one line with nothing hidden in it and no `·`.
/// What two listings are compared by: [`shown`] is what a person reads.
fn plugin_words(text: &str) -> String {
    capabilities_core::mark_hostile(text)
        .chars()
        .map(|ch| match ch {
            '·' => '.',
            '\n' => LINE_BREAK,
            ch if ch.is_whitespace() => ' ',
            ch => ch,
        })
        .collect()
}

/// [`plugin_words`] with each run of spaces made one, so that no padding
/// pushes what follows out of sight.
fn closed_up(text: &str) -> String {
    let mut words = plugin_words(text);
    let mut after_space = false;
    words.retain(|ch| {
        let keep = ch != ' ' || !after_space;
        after_space = ch == ' ';
        keep
    });
    words
}

/// The first `most` characters of `text`, and `…` when there are more.
fn cut(mut text: String, most: usize) -> String {
    if let Some((end, _)) = text.char_indices().nth(most) {
        text.truncate(end);
        text.push('…');
    }
    text
}

/// A plugin's text as a line of a listing shows it.
pub(crate) fn shown(text: &str) -> String {
    cut(closed_up(text), LINE_CHARS)
}

/// The version as it is shown without quotes, when it may be: `plugin.json`'s
/// `version` is any string, so only a short `SemVer` cannot pass for words of
/// lulu's. A question holds no other.
pub(crate) fn bare_version(version: &str) -> Option<&str> {
    let plain = |byte: u8| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'+');
    (version.len() <= MAX_VERSION_CHARS
        && version.bytes().all(plain)
        && Version::parse(version).is_some())
    .then_some(version)
}

/// A version as a heading or a row shows it: bare, or else quoted and cut.
pub(crate) fn shown_version(version: &str) -> String {
    bare_version(version).map_or_else(
        || {
            let words = closed_up(version).replace('"', "'");
            format!("\"{}\"", cut(words, MAX_VERSION_CHARS))
        },
        str::to_owned,
    )
}

/// Whether a line cannot hold `text` whole.
fn too_long(text: &str) -> bool {
    text.chars().count() > LINE_CHARS
}

/// What a plan and a trust warn of an argument that may name a file outside the
/// plugin's folder, which no hash of the folder covers: one with a `..` part,
/// of a hook or of a server.
pub(crate) fn reaches_outside(plugin: &Plugin) -> Vec<String> {
    let parted = |ch: char| ch.is_whitespace() || "/\\=:,;\"'`()<>{}|&$".contains(ch);
    let climbs = |argument: &String| argument.split(parted).any(|part| part == "..");
    let hooks = plugin
        .hooks
        .entries
        .iter()
        .filter(|(_, spec)| spec.command.iter().any(climbs))
        .map(|(point, _)| format!("its {} hook", point.as_str()));
    let servers = plugin
        .mcp_servers
        .iter()
        .filter(|server| match &server.transport {
            PluginMcpTransport::Stdio { command, args, .. } => {
                climbs(command) || args.iter().any(climbs)
            }
            PluginMcpTransport::Http { .. } => false,
        })
        .map(|server| format!("its server {}", shown(&server.name)));
    hooks
        .chain(servers)
        .map(|part| {
            format!(
                "an argument of {part} holds `..`: it may reach outside the plugin's folder, where \
                 lulu checks nothing"
            )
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
        format!("{}  {}{mark}", self.point, shown(&self.command))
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
        let mut line = format!("{} · {}", shown(&self.name), shown(&self.starts));
        if self.guarded {
            line.push_str(" · ");
            line.push_str(ServerRow::GUARDED);
        }
        for (label, names) in [("env", &self.env), ("headers", &self.headers)] {
            if !names.is_empty() {
                line.push_str(" · ");
                line.push_str(label);
                line.push_str(": ");
                line.push_str(&shown(&names.join(", ")));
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
            shown(&self.server),
            shown(&self.why)
        )
    }
}

/// A server tool that stands behind one of lulu's own (`web_search`): the
/// model calls lulu's tool, and the plugin's server answers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolPart {
    /// lulu's tool.
    pub tool: String,
    /// The plugin's server.
    pub server: String,
    /// The tool of that server that is called.
    pub calls: String,
}

impl ToolPart {
    fn words(&self) -> String {
        format!(
            "{} · by {} · {}",
            self.tool,
            shown(&self.server),
            shown(&self.calls)
        )
    }
}

/// The parts of a plugin that run or are asked for.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PartsListing {
    pub hooks: Vec<HookPart>,
    pub servers: Vec<ServerPart>,
    /// The `tools` stanza's aliases.
    #[serde(default)]
    pub tools: Vec<ToolPart>,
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
            tools: plugin
                .hooks
                .tools
                .iter()
                .filter(|alias| {
                    plugin
                        .mcp_servers
                        .iter()
                        .any(|server| server.name == alias.server)
                })
                .map(|alias| ToolPart {
                    tool: alias.canonical.as_str().to_owned(),
                    server: plugin_words(&alias.server),
                    calls: plugin_words(&alias.tool),
                })
                .collect(),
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

    /// The listing, a line for each part and `none` where there is none; the
    /// tools of lulu's that a plugin answers for are listed only when it does.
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
        if !self.tools.is_empty() {
            part(
                "answers for lulu's tools",
                self.tools.iter().map(ToolPart::words).collect(),
            );
        }
        part(
            "outside the OS sandbox",
            self.outside_sandbox
                .iter()
                .map(OutsidePart::words)
                .collect(),
        );
        let skills = (!self.skills.is_empty()).then(|| shown(&self.skills.join(", ")));
        part("skills", skills.into_iter().collect());
        part(
            "asks for a key",
            self.secrets.iter().map(|asked| shown(asked)).collect(),
        );
        lines
    }

    /// Whether a part is too long for [`Self::lines`] to show whole.
    #[must_use]
    pub fn cuts_a_line(&self) -> bool {
        self.hooks.iter().any(|hook| too_long(&hook.command))
            || self.servers.iter().any(|server| {
                [&server.name, &server.starts]
                    .into_iter()
                    .any(|text| too_long(text))
                    || too_long(&server.env.join(", "))
                    || too_long(&server.headers.join(", "))
            })
            || self
                .tools
                .iter()
                .any(|alias| too_long(&alias.server) || too_long(&alias.calls))
            || self
                .outside_sandbox
                .iter()
                .any(|outside| too_long(&outside.server) || too_long(&outside.why))
            || too_long(&self.skills.join(", "))
            || self.secrets.iter().any(|asked| too_long(asked))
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
            (&self.tools, &earlier.tools),
            (
                "now answers for lulu's tool",
                "no longer answers for lulu's tool",
            ),
            ToolPart::words,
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
            |name| shown(name),
        );
        added_and_removed(
            &mut changes,
            (&self.secrets, &earlier.secrets),
            ("asks for a new key", "no longer asks for a key"),
            |asked| shown(asked),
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
    /// Whether a name [`Self::words`] shows is too long to show whole.
    #[must_use]
    pub fn cuts_a_name(&self) -> bool {
        self.names
            .iter()
            .take(MAX_NAMED_FILES)
            .any(|name| too_long(name))
    }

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
            .map(|name| shown(name))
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
