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

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::path::PathBuf;
use std::time::Duration;

use capabilities_core::plugin_wire::HookPoint;
use capabilities_core::{PluginMcpServer, PluginMcpTransport};
use config::Config;

use crate::check::{CheckRecord, CheckState};
use crate::config_access::PluginsConfigExt as _;
use crate::discovery::{discover, Roots};
use crate::hooks::{is_gate, HookSpec};
use crate::ops::{self, Command};
use crate::plugin::{Found, Outcome, Plugin, Scope};
use crate::skill_roots::{session_mcp_servers, session_skill_roots};
use crate::status::{state_of, PluginState};
use crate::trust::hash_pinned;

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
/// character a terminal or a reader would obey removed, line breaks and tabs
/// made spaces, and at most [`LINE_CHARS`] characters, the rest an ellipsis.
#[must_use]
pub fn one_line(text: &str) -> String {
    let clean = capabilities_core::sanitize_text(text);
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
    /// Whether the switch does anything: a shadowed or rejected plugin has
    /// nothing to switch.
    pub can_switch: bool,
    /// Whether its trust is a choice: a loaded project plugin.
    pub can_trust: bool,
    /// Whether the config pins it to its current content.
    pub pinned: bool,
    /// Whether the plugins capability is on: with it off the agent loads no
    /// plugin, whatever this one's switch and trust say.
    pub capability_on: bool,
    /// Whether lulu may remove it: a real folder directly under a plugin root.
    pub removable: bool,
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
}

impl Entry {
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
        self.can_trust.then(|| Command::Trust {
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
        self.removable.then(|| Command::Remove(self.name.clone()))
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

/// Every plugin the session in `workspace_dirs` finds under `cfg`: global
/// ones, then project ones, each by name. A frontend draws them in this order.
#[must_use]
pub fn entries(cfg: &Config, workspace_dirs: &[PathBuf]) -> Vec<Entry> {
    let roots = Roots::lulu(workspace_dirs);
    let off = cfg.plugins_off();
    let pins = cfg.plugins_trusted_pins();
    let mut found = discover(&roots);
    hash_pinned(&mut found, &pins);
    let capability_on = cfg.capability_enabled(crate::config_access::CAPABILITY_ID);
    let skill_roots: HashSet<PathBuf> = session_skill_roots(cfg, workspace_dirs)
        .into_iter()
        .map(|root| root.plugin_dir)
        .collect();
    let mut servers: HashMap<String, usize> = HashMap::new();
    for server in session_mcp_servers(cfg, workspace_dirs) {
        *servers.entry(server.plugin).or_default() += 1;
    }
    let claims = crate::tool_claims::claims_of(
        &found,
        &off,
        &pins,
        &capabilities_core::CanonicalTool::switched_off_in(cfg),
    );
    found
        .iter()
        .map(|entry| {
            let state = state_of(entry, &off, &pins);
            let loaded_servers =
                servers.get(&entry.name).copied().unwrap_or(0) > 0 && state == PluginState::On;
            let mut row = row(
                entry,
                state,
                &roots,
                &off,
                &pins,
                skill_roots.contains(&entry.dir),
                loaded_servers,
            );
            row.capability_on = capability_on;
            // A claim another plugin owns: the name it would serve, and who
            // serves it instead.
            let key = entry.switch_key();
            for (_, claim) in claims.iter().filter(|(of, _)| *of == key) {
                if matches!(
                    claim.state,
                    capabilities_core::ClaimState::Shadowed { .. }
                        | capabilities_core::ClaimState::SwitchedOff
                ) {
                    if let Some(words) = claim.state.words() {
                        row.notes.push(format!("{}: {words}", claim.tool.as_str()));
                    }
                }
            }
            row
        })
        .collect()
}

/// One plugin the registry lists that is not installed yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AvailableRow {
    pub name: String,
    pub description: String,
    /// The greatest released version, when the registry lists one.
    pub version: Option<String>,
}

/// The plugins `index` lists that none of `installed` carries the name of
/// (in either scope, whatever state), by name. A frontend draws them with an
/// install button and installs through [`crate::install::add`].
#[must_use]
pub fn available(installed: &[Entry], index: &crate::registry::Index) -> Vec<AvailableRow> {
    index
        .plugins
        .iter()
        .filter(|(name, _)| !installed.iter().any(|entry| &entry.name == *name))
        .map(|(name, entry)| AvailableRow {
            name: name.clone(),
            description: one_line(&entry.description),
            version: entry.latest().map(str::to_owned),
        })
        .collect()
}

/// The entry named `name`: the one that runs when a global plugin shadows a
/// project one of the same name.
#[must_use]
pub fn find<'a>(entries: &'a [Entry], name: &str) -> Option<&'a Entry> {
    entries
        .iter()
        .filter(|entry| entry.name == name)
        .find(|entry| entry.state != PluginState::Shadowed)
        .or_else(|| entries.iter().find(|entry| entry.name == name))
}

#[expect(clippy::too_many_arguments, reason = "over the 6-parameter limit")]
fn row(
    found: &Found,
    state: PluginState,
    roots: &Roots,
    off: &HashSet<String>,
    pins: &HashMap<String, String>,
    skills_loaded: bool,
    servers_loaded: bool,
) -> Entry {
    let root_label = ops::folder_label(&found.dir, found.scope);
    let mut entry = Entry {
        name: found.name.clone(),
        description: String::new(),
        scope: found.scope,
        state,
        dir: found.dir.clone(),
        folder: format!("{root_label}/{}", found.name),
        detail: String::new(),
        on: false,
        can_switch: false,
        can_trust: false,
        pinned: false,
        capability_on: false,
        removable: ops::Removal::of(found, roots).is_ok(),
        hooks: Vec::new(),
        refused: Vec::new(),
        skills: Parts::default(),
        servers: Parts::default(),
        server_rows: Vec::new(),
        secrets: Vec::new(),
        other_clients: 0,
        notes: Vec::new(),
    };
    match &found.outcome {
        Outcome::Rejected(rejection) => entry.description.clone_from(&rejection.reason),
        Outcome::Shadowed => {}
        Outcome::Loaded(plugin) => {
            fill(&mut entry, found, plugin, roots);
            entry.on = !off.contains(&found.switch_key());
            entry.can_switch = true;
            entry.can_trust = found.scope == Scope::Project && found.trust_key().is_some();
            entry.pinned = found.trust_key().is_some_and(|key| {
                plugin.content_hash.is_some() && pins.get(&key) == plugin.content_hash.as_ref()
            });
            entry.skills = Parts {
                count: plugin.skills.len(),
                loaded: skills_loaded,
            };
            entry.servers = Parts {
                count: plugin.mcp_servers.len(),
                loaded: servers_loaded,
            };
        }
    }
    entry.detail = format!("{} · {root_label}", entry.state_words());
    entry
}

/// The parts of a row only a loaded plugin has.
fn fill(entry: &mut Entry, found: &Found, plugin: &Plugin, roots: &Roots) {
    entry.description = one_line(plugin.manifest.description.as_deref().unwrap_or_default());
    // A plugin changed since its check reads as not checked.
    let record = CheckRecord::read(&roots.checks_root, &found.switch_key())
        .filter(|record| record.holds_for(&found.dir, plugin.content_hash.as_deref()));
    entry.hooks = plugin
        .hooks
        .entries
        .iter()
        .map(|(point, spec)| hook_row(*point, spec, plugin, record.as_ref()))
        .collect();
    for refused in &plugin.hooks.refused {
        entry.refused.push(RefusedRow {
            point: refused.point.as_str().to_owned(),
            reason: refused.reason.clone(),
            denies: is_gate(refused.point),
        });
    }
    // A gate refused without an entry to blame (the whole declaration was
    // invalid) still denies: say so once per phase.
    for phase in crate::hooks::GATES {
        if let Some(refusal) = plugin.gate_refusal(phase) {
            if !entry.refused.iter().any(|row| row.point == phase.as_str()) {
                entry.refused.push(RefusedRow {
                    point: phase.as_str().to_owned(),
                    reason: refusal.to_owned(),
                    denies: true,
                });
            }
        }
    }
    let guarded = plugin
        .hooks
        .egress_proxy
        .as_ref()
        .map(|stanza| stanza.server.as_str());
    entry.server_rows = plugin
        .mcp_servers
        .iter()
        .map(|server| {
            let outside = plugin
                .hooks
                .outside_sandbox
                .iter()
                .find(|declared| declared.server == server.name)
                .map(|declared| declared.why.as_str());
            server_row(server, guarded == Some(server.name.as_str()), outside)
        })
        .collect();
    entry.secrets = plugin.server_secrets();
    entry.other_clients = plugin.other_namespaces.len();
    entry.notes = plugin
        .findings
        .iter()
        .filter(|finding| {
            !matches!(
                finding.component,
                crate::plugin::Component::Hooks | crate::plugin::Component::Namespace
            )
        })
        .map(|finding| format!("{}: {}", finding.rung.as_str(), finding.message))
        .collect();
    // A `tools` entry the loader refused is skipped alone, and says why.
    entry
        .notes
        .extend(plugin.hooks.refused_tools.iter().map(|refused| {
            format!(
                "{}: {}",
                crate::plugin::Rung::Skipped.as_str(),
                refused.words()
            )
        }));
}

/// How a bundled server starts, as a row: its name, then its command line as
/// `mcp.json` wrote it (the plugin's folders as `${PLUGIN_ROOT}` and
/// `${PLUGIN_DATA}`), that lulu guards it when `guarded` (the plugin's
/// `egress_proxy` names it), and that it runs outside the OS sandbox, and why,
/// when `outside` (the plugin's `outside_sandbox` names it).
/// Environment values are not shown. A remote server shows its address, and
/// starts nothing here to guard.
#[must_use]
pub fn server_row(server: &PluginMcpServer, guarded: bool, outside: Option<&str>) -> ServerRow {
    match &server.transport {
        PluginMcpTransport::Stdio {
            command,
            args,
            root,
            data,
            ..
        } => {
            let (root, data) = (root.to_string_lossy(), data.to_string_lossy());
            // The data folder may sit inside the root's text, so it goes first.
            let shorten = |text: &str| {
                text.replace(data.as_ref(), "${PLUGIN_DATA}")
                    .replace(root.as_ref(), "${PLUGIN_ROOT}")
            };
            let mut starts = shorten(command);
            for arg in args {
                starts.push(' ');
                starts.push_str(&shorten(arg));
            }
            ServerRow {
                name: server.name.clone(),
                starts,
                guarded,
                outside: outside.map(str::to_owned),
            }
        }
        PluginMcpTransport::Http { url, .. } => ServerRow {
            name: server.name.clone(),
            starts: url.clone(),
            guarded: false,
            outside: None,
        },
    }
}

fn hook_row(
    point: HookPoint,
    spec: &HookSpec,
    plugin: &Plugin,
    record: Option<&CheckRecord>,
) -> HookRow {
    let matcher = point.is_tool_hook().then(|| {
        match spec.matcher.as_ref().map(|matcher| matcher.source().trim()) {
            None | Some("" | "*") => "every tool".to_owned(),
            Some(source) => source.to_owned(),
        }
    });
    HookRow {
        point: point.as_str().to_owned(),
        matcher,
        is_async: spec.is_async,
        timeout: spec.timeout,
        runs: spec.runs(),
        status_message: spec.status_message.clone(),
        check: record.map_or(CheckState::NotChecked, |record| {
            record.state_of(point.as_str())
        }),
        notes: plugin
            .hooks
            .noted
            .iter()
            .filter(|note| note.point == point)
            .map(|note| note.message.clone())
            .collect(),
    }
}

/// The rows as text, for a frontend with no sheet to draw (an editor over ACP):
/// the same words the sheets use, one block per plugin. `filter` keeps the
/// plugins whose name holds the text.
#[must_use]
pub fn listing(entries: &[Entry], filter: &str) -> String {
    let filter = filter.trim().to_lowercase();
    let shown: Vec<&Entry> = entries
        .iter()
        .filter(|entry| filter.is_empty() || entry.name.to_lowercase().contains(&filter))
        .collect();
    if shown.is_empty() {
        return if entries.is_empty() {
            "No plugins found.".to_owned()
        } else {
            format!("No plugin has {filter:?} in its name.")
        };
    }
    let mut out = String::new();
    for entry in shown {
        let _ = writeln!(out, "### {}\n", entry.name);
        if !entry.description.is_empty() && entry.state != PluginState::Unsupported {
            let _ = writeln!(out, "{}\n", entry.description);
        }
        let _ = writeln!(out, "{} · {}", entry.state_words(), entry.folder);
        let parts = entry.parts_words();
        if !parts.is_empty() {
            let _ = writeln!(out, "\n{parts}");
        }
        let lines = entry.hook_lines();
        if !lines.is_empty() {
            out.push('\n');
            for line in lines {
                let _ = writeln!(out, "- {line}");
            }
        }
        if !entry.server_rows.is_empty() {
            out.push('\n');
            for server in &entry.server_rows {
                let _ = writeln!(out, "- runs {}", server.words());
            }
        }
        for note in &entry.notes {
            let _ = writeln!(out, "\n{note}");
        }
        out.push('\n');
    }
    out.push_str(NOTE);
    out.push('\n');
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::registry::Index;

    fn entry(name: &str, state: PluginState) -> Entry {
        Entry {
            name: name.to_owned(),
            description: String::new(),
            scope: Scope::Global,
            state,
            dir: PathBuf::from(name),
            folder: name.to_owned(),
            detail: String::new(),
            on: state == PluginState::On,
            can_switch: true,
            can_trust: false,
            pinned: false,
            capability_on: true,
            removable: true,
            hooks: Vec::new(),
            refused: Vec::new(),
            skills: Parts::default(),
            servers: Parts::default(),
            server_rows: Vec::new(),
            secrets: Vec::new(),
            other_clients: 0,
            notes: Vec::new(),
        }
    }

    #[test]
    fn a_pill_names_the_one_state_the_switch_cannot_say() {
        let pill = |state, needs_key| {
            entry("a", state)
                .pill(needs_key)
                .map(|pill| (pill.text, pill.tone))
        };
        // On and off are the switch's to say.
        assert_eq!(pill(PluginState::On, false), None);
        assert_eq!(pill(PluginState::Off, false), None);
        assert_eq!(
            pill(PluginState::Untrusted, false),
            Some(("Asks before it loads", PillTone::Attention))
        );
        assert_eq!(
            pill(PluginState::Shadowed, false),
            Some(("Shadowed", PillTone::Quiet))
        );
        // A missing key waits quietly while the plugin is off, and behind
        // the question of trust: a key is of no use to a plugin that does not
        // load. A plugin with no switch has no key to miss.
        assert_eq!(
            pill(PluginState::On, true),
            Some((NEEDS_KEY, PillTone::Attention))
        );
        assert_eq!(
            pill(PluginState::Untrusted, true),
            Some(("Asks before it loads", PillTone::Attention))
        );
        assert_eq!(
            pill(PluginState::Off, true),
            Some((NEEDS_KEY, PillTone::Quiet))
        );
        assert_eq!(
            pill(PluginState::Shadowed, true),
            Some(("Shadowed", PillTone::Quiet))
        );
        let mut failing = entry("a", PluginState::On);
        failing.hooks.push(HookRow {
            point: "before_tool".to_owned(),
            matcher: None,
            is_async: false,
            timeout: Duration::from_secs(1),
            runs: true,
            status_message: None,
            check: CheckState::Failed {
                step: "Spawn".to_owned(),
                message: "no".to_owned(),
            },
            notes: Vec::new(),
        });
        // A failed check is said before a missing key.
        for needs_key in [false, true] {
            assert_eq!(
                failing.pill(needs_key),
                Some(Pill {
                    text: "Check failed",
                    tone: PillTone::Failed
                })
            );
        }
    }

    #[test]
    fn parts_say_once_what_would_load_them_and_promise_nothing_they_cannot_keep() {
        let parts = |state, capability_on, skills_loaded, servers_loaded| {
            let mut entry = entry("a", state);
            entry.capability_on = capability_on;
            entry.skills = Parts {
                count: 2,
                loaded: skills_loaded,
            };
            entry.servers = Parts {
                count: 1,
                loaded: servers_loaded,
            };
            entry.parts_words()
        };
        assert_eq!(
            parts(PluginState::On, true, true, true),
            "2 skills · 1 server"
        );
        // The agent reads some: the part it does not read is marked alone.
        assert_eq!(
            parts(PluginState::On, true, true, false),
            "2 skills · 1 server (not loaded)"
        );
        assert_eq!(
            parts(PluginState::On, true, false, true),
            "2 skills (not loaded) · 1 server"
        );
        // It reads none: said once, with what would load them.
        assert_eq!(
            parts(PluginState::Off, true, false, false),
            "2 skills · 1 server · loads when switched on"
        );
        assert_eq!(
            parts(PluginState::Untrusted, true, false, false),
            "2 skills · 1 server · loads once trusted"
        );
        assert_eq!(
            parts(PluginState::On, true, false, false),
            "2 skills · 1 server · not loaded"
        );
        // With the plugins capability off, neither the switch nor trust
        // would load them.
        for state in [PluginState::Off, PluginState::Untrusted, PluginState::On] {
            assert_eq!(
                parts(state, false, false, false),
                "2 skills · 1 server · not loaded",
                "{state:?}"
            );
        }
        // Other clients' namespaces are counted last, and alone when the
        // plugin has nothing else.
        let mut other = entry("a", PluginState::Off);
        other.other_clients = 1;
        assert_eq!(other.parts_words(), "1 other client");
        other.skills = Parts {
            count: 1,
            loaded: false,
        };
        assert_eq!(
            other.parts_words(),
            "1 skill · loads when switched on · 1 other client"
        );
        assert_eq!(entry("a", PluginState::On).parts_words(), "");
    }

    #[test]
    fn the_registry_rows_leave_out_what_is_installed_in_any_state() {
        let index = Index::parse(
            r#"{"version":1,"plugins":{
                "alpha":{"description":"A","versions":["0.1.0","0.2.0"]},
                "beta":{"description":"B"},
                "gamma":{"description":"C"}}}"#,
        )
        .unwrap();
        let installed = [
            entry("beta", PluginState::Off),
            entry("other", PluginState::On),
        ];
        let rows = available(&installed, &index);
        let names: Vec<&str> = rows.iter().map(|row| row.name.as_str()).collect();
        assert_eq!(names, ["alpha", "gamma"]);
        assert_eq!(rows[0].version.as_deref(), Some("0.2.0"));
        assert_eq!(rows[1].version, None);
        assert_eq!(available(&[], &Index::default()), Vec::new());
    }

    #[test]
    fn a_registry_description_is_one_bounded_line_with_no_controls() {
        let long = "x".repeat(10_000);
        let index = Index::parse(&format!(
            r#"{{"version":1,"plugins":{{
                "evil":{{"description":"line one\nline two\u001b]0;title\u0007\u202eend"}},
                "huge":{{"description":"{long}"}}}}}}"#
        ))
        .unwrap();
        let rows = available(&[], &index);
        assert_eq!(rows[0].description, "line one line two]0;titleend");
        assert_eq!(rows[1].description.chars().count(), LINE_CHARS + 1);
        assert!(rows[1].description.ends_with('…'));
        let failed = registry_failed("git said\r\nno\u{1b}[31m");
        assert!(!failed.chars().any(char::is_control), "{failed:?}");
    }
}
