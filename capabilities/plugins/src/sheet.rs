//! What the Plugins sheet lists, for every frontend that draws one (the
//! terminal's `/plugins`, the app's Settings › Plugins, ACP's listing): a row
//! per plugin, in the words the Skills sheet uses.
//!
//! A frontend never maps a plugin to a name, a state or a hook line itself: it
//! draws [`Entry`] and carries out the [`ops::Command`] a row asks for through
//! [`ops::run`]. A row holds the plugin's name and description, its folder as
//! a person reads it, its state (`Asks before it loads · .lulu/plugins`), the
//! switch, every hook it declares with its matcher, `async` mark, timeout and
//! the result of its last `check`, the entries the loader refused, and its
//! skills and servers by count.
//!
//! Which skills and servers count as loaded is not decided here a second time:
//! it is what [`session_skill_roots`] and [`session_mcp_servers`] hand the
//! agent, the one rule the hooks, the skills and the servers all follow.

use std::path::PathBuf;
use std::time::Duration;

use crate::check::CheckState;
use crate::ops::Command;
use crate::plugin::Scope;
use crate::status::PluginState;

/// The line under the sheet.
pub const NOTE: &str =
    "Project plugins ask before they load until you trust them; global plugins are always trusted.";
/// The reload row's id, label and what it says it does.
pub const RELOAD_ID: &str = "reload";
pub const RELOAD_LABEL: &str = "Reload";
pub const RELOAD_DESCRIPTION: &str = "Look for plugins again";
/// The heading the reload row sits under.
pub const ACTIONS_GROUP: &str = "Actions";
/// The headings the rows sit under.
pub const PROJECT_GROUP: &str = "Project";
pub const GLOBAL_GROUP: &str = "Global";

/// The heading the registry's plugins sit under.
pub const REGISTRY_GROUP: &str = "From the registry";
/// What the registry section says while the index is being fetched.
pub const REGISTRY_LOADING: &str = "Looking in the registry…";
/// What the page says when no plugin is installed at all.
pub const EMPTY: &str = "No plugins yet. Install one from the registry below, or with Add plugin.";
/// What the registry section says when every plugin it lists is installed.
pub const REGISTRY_NOTHING_NEW: &str = "Everything the registry lists is installed.";

/// The most characters [`one_line`] keeps.
pub const LINE_CHARS: usize = 400;

/// Text a plugin, a registry or git wrote, as one line a page can draw: every
/// character a terminal or a reader would obey, and every one that draws
/// nothing, removed, line breaks and tabs made spaces, and at most
/// [`LINE_CHARS`] characters, the rest an ellipsis.
#[must_use]
pub fn one_line(text: &str) -> String {
    let clean = capabilities_core::strip_hidden(text);
    let mut out = String::new();
    for (at, ch) in clean.chars().enumerate() {
        if at == LINE_CHARS {
            out.push('…');
            break;
        }
        out.push(if ch.is_whitespace() { ' ' } else { ch });
    }
    out
}

/// The line the registry section shows when its index could not be fetched.
#[must_use]
pub fn registry_failed(reason: &str) -> String {
    format!(
        "Could not read the registry: {}. Refresh tries again.",
        one_line(reason)
    )
}

/// One hook a plugin declares and the loader accepted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HookRow {
    /// The hook point (`before_tool`).
    pub point: String,
    /// Which tools it is asked about, for a hook about tools: `every tool`
    /// or the manifest's text. `None` for the other points.
    pub matcher: Option<String>,
    /// Observe-only: started, never awaited, no timeout.
    pub is_async: bool,
    /// How long a synchronous run may last.
    pub timeout: Duration,
    /// Whether it runs: `mode: server` is listed and does not.
    pub runs: bool,
    /// The phase word shown while it runs past 300 ms.
    pub status_message: Option<String>,
    /// The result of its last `check`.
    pub check: CheckState,
    /// What the loader noted about it (a timeout cut to 30 s).
    pub notes: Vec<String>,
}

impl HookRow {
    /// The line that says it: `before_tool · bash|write · 1 s · passed in 4 ms`.
    #[must_use]
    pub fn words(&self) -> String {
        format!("{} · {}", self.point, self.rest())
    }

    /// What the line says after the hook point: the matcher, the timeout or
    /// the `async` mark, and the last check.
    #[must_use]
    pub fn rest(&self) -> String {
        let mut parts = Vec::new();
        if let Some(matcher) = &self.matcher {
            parts.push(matcher.clone());
        }
        parts.push(if self.is_async {
            "async".to_owned()
        } else {
            duration_words(self.timeout)
        });
        if !self.runs {
            parts.push("not supported yet".to_owned());
        }
        parts.push(self.check.words());
        parts.extend(self.notes.iter().cloned());
        parts.join(" · ")
    }
}

/// An entry the loader refused: what it does to the plugin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefusedRow {
    /// The hook point.
    pub point: String,
    pub reason: String,
    /// A refused gate denies every call in its phase; any other is skipped.
    pub denies: bool,
}

impl RefusedRow {
    /// What the refusal does: `denies every call in its phase` or `skipped`.
    #[must_use]
    pub const fn outcome(&self) -> &'static str {
        if self.denies {
            "denies every call in its phase"
        } else {
            "skipped"
        }
    }

    /// `before_tool refused: why · denies every call in its phase`.
    #[must_use]
    pub fn words(&self) -> String {
        format!(
            "{} refused: {} · {}",
            self.point,
            self.reason,
            self.outcome()
        )
    }
}

/// How many of a plugin's skills or servers it has, and whether the agent
/// loads them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Parts {
    pub count: usize,
    /// The session's agent reads them: the plugin is on and trusted and the
    /// plugins capability is on.
    pub loaded: bool,
}

/// How loudly a [`Pill`] says its word.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PillTone {
    /// Nothing is wrong, or nothing is pressing: the plugin does not apply,
    /// or it is off and what it lacks can wait.
    Quiet,
    /// The person has a choice to make.
    Attention,
    /// Something failed.
    Failed,
}

/// The pill of a plugin one of whose servers is owed a key it lacks.
pub const NEEDS_KEY: &str = "Needs key";

/// The small badge beside a plugin's name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pill {
    pub text: &'static str,
    pub tone: PillTone,
}

/// One server a plugin bundles: how it starts and what lulu does around it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerRow {
    /// The server's name in `mcp.json`.
    pub name: String,
    /// How it starts: its command line as `mcp.json` wrote it (the plugin's
    /// folders as `${PLUGIN_ROOT}` and `${PLUGIN_DATA}`; environment values
    /// are not shown), or a remote server's address.
    pub starts: String,
    /// lulu guards what it sends: the plugin's `egress_proxy` names it.
    pub guarded: bool,
    /// Why it runs outside the OS sandbox, when the plugin's
    /// `outside_sandbox` names it.
    pub outside: Option<String>,
}

impl ServerRow {
    /// What a guarded server's line ends in.
    pub const GUARDED: &'static str = "through lulu's egress proxy";

    /// What is said of a server that runs outside the OS sandbox, and why:
    /// `outside the OS sandbox: Chrome runs its own sandbox`.
    #[must_use]
    pub fn outside_words(&self) -> Option<String> {
        self.outside
            .as_deref()
            .map(|why| format!("outside the OS sandbox: {why}"))
    }

    /// The row as one line: `chrome · npx -y chrome-devtools-mcp@1.12.0 … ·
    /// through lulu's egress proxy`.
    #[must_use]
    pub fn words(&self) -> String {
        let mut line = format!("{} · {}", self.name, self.starts);
        if self.guarded {
            line.push_str(" · ");
            line.push_str(Self::GUARDED);
        }
        if let Some(outside) = self.outside_words() {
            line.push_str(" · ");
            line.push_str(&outside);
        }
        line
    }
}

/// What a plugin was installed from, and whether its folder is still that.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OriginRow {
    /// The registry's plugin, the repository, or the folder copied.
    pub from: String,
    pub version: Option<String>,
    /// The commit's first twelve digits.
    pub commit: Option<String>,
    /// The folder no longer hashes to what was installed.
    pub changed: bool,
}

impl OriginRow {
    /// What the line says when nothing was recorded.
    pub const NOT_RECORDED: &'static str = "not recorded";

    /// `owner/repo#plugin · 0.4.0 · commit 98b9d7a3c991`, and
    /// ` · changed since it was installed` when it is.
    #[must_use]
    pub fn words(&self) -> String {
        let mut parts = vec![self.from.clone()];
        parts.extend(self.version.clone());
        if let Some(commit) = &self.commit {
            parts.push(format!("commit {commit}"));
        }
        if self.changed {
            parts.push("changed since it was installed".to_owned());
        }
        parts.join(" · ")
    }
}

/// What a person may do to a plugin's row.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct EntryActions {
    /// Whether the switch does anything: a shadowed or rejected plugin has
    /// nothing to switch.
    pub can_switch: bool,
    /// Whether its trust is a choice: a loaded project plugin.
    pub can_trust: bool,
    /// Whether lulu may remove it: a real folder directly under a plugin root.
    pub removable: bool,
}

/// One plugin the sheet lists.
#[derive(Debug, Clone)]
pub struct Entry {
    pub name: String,
    /// What the manifest says it is; the loader's reason for a rejected one.
    pub description: String,
    pub scope: Scope,
    pub state: PluginState,
    /// The plugin's folder.
    pub dir: PathBuf,
    /// The folder as a person reads it: `~/.lulu/plugins/<name>`,
    /// `.lulu/plugins/<name>`.
    pub folder: String,
    /// The note under the row: `Asks before it loads · .lulu/plugins`.
    pub detail: String,
    /// The switch's position: not in the config's off list.
    pub on: bool,
    /// What a person may do to it.
    pub actions: EntryActions,
    /// Whether the config pins it to its current content.
    pub pinned: bool,
    /// Whether the plugins capability is on: with it off the agent loads no
    /// plugin, whatever this one's switch and trust say.
    pub capability_on: bool,
    pub hooks: Vec<HookRow>,
    pub refused: Vec<RefusedRow>,
    pub skills: Parts,
    pub servers: Parts,
    /// One read-only row per server the plugin bundles: its command line
    /// (`chrome · npx -y chrome-devtools-mcp@1.12.0 …`). The knobs of a
    /// bundled server are its `mcp.json` `args`; to change them, copy the
    /// plugin with `lulu plugin new` and edit that file.
    pub server_rows: Vec<ServerRow>,
    /// The keys each of its servers is owed from the credential store, by
    /// server: the key rows every frontend lists under the plugin and under
    /// Settings › Integrations › MCP servers (`agent::server_keys`).
    pub secrets: Vec<capabilities_core::ServerSecrets>,
    /// Other clients' namespaces the plugin carries.
    pub other_clients: usize,
    /// What else the loader reported (a skill skipped, a server refused).
    pub notes: Vec<String>,
    /// What it was installed from; `None` when nothing was recorded.
    pub origin: Option<OriginRow>,
}

impl Entry {
    /// What the `from` line says: [`OriginRow::words`], or that nothing was
    /// recorded.
    #[must_use]
    pub fn from_words(&self) -> String {
        self.origin
            .as_ref()
            .map_or_else(|| OriginRow::NOT_RECORDED.to_owned(), OriginRow::words)
    }

    /// The row's id: its scope and its name, since a project plugin and a
    /// global one may share a name.
    #[must_use]
    pub fn id(&self) -> String {
        format!("{}:{}", self.scope.as_str(), self.name)
    }

    /// The one state word shown beside the name when it matters, the most
    /// pressing first; `None` for a plugin that is simply on or off, which its
    /// switch says. `needs_key`: a key one of its servers cannot be called
    /// without is missing (`agent::server_keys::missing_notice`). A plugin
    /// that asks before it loads says that first: its key is of no use until
    /// it is trusted.
    #[must_use]
    pub fn pill(&self, needs_key: bool) -> Option<Pill> {
        let (text, tone) = match self.state {
            PluginState::Shadowed => ("Shadowed", PillTone::Quiet),
            PluginState::Unsupported => ("Not supported", PillTone::Quiet),
            _ if self.hooks.iter().any(|hook| hook.check.failed()) => {
                ("Check failed", PillTone::Failed)
            }
            PluginState::Untrusted => ("Asks before it loads", PillTone::Attention),
            // A plugin that is off calls nothing, so its key can wait.
            PluginState::Off if needs_key => (NEEDS_KEY, PillTone::Quiet),
            PluginState::On if needs_key => (NEEDS_KEY, PillTone::Attention),
            PluginState::Off | PluginState::On => return None,
        };
        Some(Pill { text, tone })
    }

    /// The group heading it sits under.
    #[must_use]
    pub const fn group(&self) -> &'static str {
        match self.scope {
            Scope::Project => PROJECT_GROUP,
            Scope::Global => GLOBAL_GROUP,
        }
    }

    /// What the state means, in the skills sheet's words.
    #[must_use]
    pub fn state_words(&self) -> String {
        match (self.state, self.scope) {
            (PluginState::On, Scope::Global) => "Always trusted".to_owned(),
            (PluginState::On, Scope::Project) => "Trusted: loads without asking".to_owned(),
            (PluginState::Off, _) => "Off".to_owned(),
            (PluginState::Untrusted, _) => "Asks before it loads".to_owned(),
            (PluginState::Shadowed, _) => "Shadowed by a global plugin of the same name".to_owned(),
            (PluginState::Unsupported, _) => format!("Not supported: {}", self.description),
        }
    }

    /// The form that turns it on or off.
    #[must_use]
    pub fn switch_command(&self, on: bool) -> Command {
        Command::Switch {
            name: self.name.clone(),
            on,
        }
    }

    /// The form that trusts it for good (`trust`) or takes the pin away;
    /// `None` when its trust is no choice.
    #[must_use]
    pub fn trust_command(&self, trust: bool) -> Option<Command> {
        self.actions.can_trust.then(|| Command::Trust {
            name: self.name.clone(),
            trust,
        })
    }

    /// What the trust action is called: `Trust` for a project plugin that is
    /// not pinned, `Untrust` for one that is.
    #[must_use]
    pub const fn trust_label(&self) -> &'static str {
        if self.pinned {
            "Untrust"
        } else {
            "Trust"
        }
    }

    /// How a project plugin loads, said beside its trust action: by its pin.
    #[must_use]
    pub const fn trust_words(&self) -> &'static str {
        if self.pinned {
            "Loads without asking"
        } else {
            "Asks before it loads"
        }
    }

    /// What the trust action does, said under its label.
    #[must_use]
    pub const fn trust_description(&self) -> &'static str {
        if self.pinned {
            "Ask before it loads again"
        } else {
            "Load its hooks, skills and servers without asking"
        }
    }

    /// The form the trust action runs: it pins an unpinned plugin and takes
    /// the pin from a pinned one. `None` when trust is no choice.
    #[must_use]
    pub fn trust_toggle(&self) -> Option<Command> {
        self.trust_command(!self.pinned)
    }

    /// The form that removes it; it asks first.
    #[must_use]
    pub fn remove_command(&self) -> Option<Command> {
        self.actions
            .removable
            .then(|| Command::Remove(self.name.clone()))
    }

    /// `2 skills · 1 server · 1 other client`. Parts the agent does not read
    /// are said so once when it reads none of them (`1 skill · 1 server ·
    /// loads when switched on`), and each beside its count when it reads some
    /// (`2 skills · 1 server (not loaded)`). Empty when it has none.
    #[must_use]
    pub fn parts_words(&self) -> String {
        let counted = [
            (self.skills, "skill", "skills"),
            (self.servers, "server", "servers"),
        ];
        let none_loaded = counted
            .iter()
            .all(|(part, _, _)| part.count == 0 || !part.loaded);
        let mut parts = Vec::new();
        for (part, one, many) in counted {
            if part.count > 0 {
                let mut words = count(part.count, one, many);
                if !part.loaded && !none_loaded {
                    words.push_str(" (not loaded)");
                }
                parts.push(words);
            }
        }
        if none_loaded && !parts.is_empty() {
            parts.push(self.unloaded_words().to_owned());
        }
        if self.other_clients > 0 {
            parts.push(count(self.other_clients, "other client", "other clients"));
        }
        parts.join(" · ")
    }

    /// Why the agent reads none of the plugin's skills and servers: what
    /// would load them, where the plugin's own state is all that keeps them
    /// out. With the plugins capability off no switch and no trust loads
    /// them, so nothing is promised.
    const fn unloaded_words(&self) -> &'static str {
        match self.state {
            PluginState::Off if self.capability_on => "loads when switched on",
            PluginState::Untrusted if self.capability_on => "loads once trusted",
            _ => "not loaded",
        }
    }

    /// The hook lines and the refused entries as the sheet's lines, in order.
    #[must_use]
    pub fn hook_lines(&self) -> Vec<String> {
        self.hooks
            .iter()
            .map(HookRow::words)
            .chain(self.refused.iter().map(RefusedRow::words))
            .collect()
    }
}

fn count(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// `1 s`, `250 ms`, `2.5 s`.
fn duration_words(timeout: Duration) -> String {
    let ms = timeout.as_millis();
    if ms < 1000 {
        format!("{ms} ms")
    } else if ms.is_multiple_of(1000) {
        format!("{} s", ms / 1000)
    } else {
        format!("{}.{} s", ms / 1000, (ms % 1000) / 100)
    }
}

mod entries;
pub use entries::{available, entries, entries_in, find, listing, server_row, AvailableRow};

#[cfg(test)]
mod tests;
