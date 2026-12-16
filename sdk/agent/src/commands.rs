//! The builtin commands, one table for every frontend (design spec §10):
//! each one's canonical name, the old names it keeps as aliases, its
//! description, what it takes, the words a palette also finds it by, which
//! frontends offer it, and whether it waits for the turn in flight. A
//! frontend maps a variant to what it does (the TUI to what it runs and,
//! for `/expand` and `/keys`, a key) and keeps no copy of these words, so an
//! editor and the terminal list the same commands. The enum is the single
//! source of its variants: [`Builtin::ALL`] lists each once, and its tests
//! pin every name and alias unique.
//!
//! The group also holds what the commands do that every frontend shares: the
//! side agent of `/aside`, your own shell command (`shell`), the `/context` and
//! `/status` reports, and which project a folder is (`project`).

use capabilities_core::{CommandScope, SlashCommandSpec};

pub mod aside;
pub mod context_report;
pub mod fuzzy;
pub mod plan;
pub mod project;
pub mod sandbox;
pub mod security;
pub mod shell;
pub mod status_report;

/// A command line split at its first whitespace: the verb and the rest,
/// trimmed (`"/mode  auto"` is `("/mode", "auto")`).
#[must_use]
pub fn command_parts(command: &str) -> (&str, &str) {
    let command = command.trim();
    if let Some(split_at) = command.find(char::is_whitespace) {
        (&command[..split_at], command[split_at..].trim())
    } else {
        (command, "")
    }
}

/// The command word being typed, which a frontend's `/` list matches: what
/// follows the slash while the text starts with one and holds no whitespace
/// yet (`"/mo"` is `"mo"`, `"/"` is `""`; `"/mode auto"` and `"a/b"` are
/// none).
#[must_use]
pub fn typed_verb(text: &str) -> Option<&str> {
    let verb = text.strip_prefix('/')?;
    (!verb.contains(char::is_whitespace)).then_some(verb)
}

/// The command word the caret is in: what follows the leading slash up to
/// the first whitespace, while the caret (a byte offset) is within it, after
/// the slash. `"/as why"` with the caret at 3 is `"as"`; at 4 or later, in
/// what follows, none. A window's `/` list reads it, so a command can be
/// put before words already written.
#[must_use]
pub fn verb_at(text: &str, caret: usize) -> Option<&str> {
    let rest = text.strip_prefix('/')?;
    let end = 1 + rest.find(char::is_whitespace).unwrap_or(rest.len());
    (1..=end).contains(&caret).then(|| &text[1..end])
}

/// A builtin command under its canonical name (§10), in alphabetical order.
/// A command is a place or an action, never a provider: a slot with
/// alternatives (web search) has one command.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Builtin {
    /// `/archive`: put this session away, out of the session lists.
    Archive,
    /// `/aside`: a side question (§9.17); not saved.
    Aside,
    /// `/capabilities`: Settings › Capabilities.
    Capabilities,
    /// `/clear`: a fresh conversation.
    Clear,
    /// `/compact`: compact the conversation.
    Compact,
    /// `/context`: the context-window sheet.
    Context,
    /// `/copy`: the last answer to the clipboard.
    Copy,
    /// `/effort`: Settings › Effort, the reasoning effort level.
    Effort,
    /// `/exit`: leave; alias `/quit`.
    Exit,
    /// `/expand`: the detail view on the last step (§9.15); terminal only.
    Expand,
    /// `/keys`: the keys sheet; alias `/help`.
    Keys,
    /// `/logger`: Settings › Logs, the log files.
    Logger,
    /// `/mcp`: Settings › Integrations, the MCP row.
    Mcp,
    /// `/mode`: Settings › Permissions; alias `/permissions`.
    Mode,
    /// `/model`: Settings › Model.
    Model,
    /// `/plugins`: the plugins: list, switch, trust, remove, reload.
    Plugins,
    /// `/profile`: Settings › Profile.
    Profile,
    /// `/project`: the project's name and folders; the terminal edits them,
    /// the app opens its dialog. Not offered over ACP.
    Project,
    /// `/provider`: Settings › Providers; alias `/providers`.
    Provider,
    /// `/resume`: the sessions sheet; aliases `/session`, `/sessions`.
    Resume,
    /// `/retry`: the last question again from scratch.
    Retry,
    /// `/sandbox`: the OS sandbox under the model's commands, and its
    /// switches (Settings › Security).
    Sandbox,
    /// `/security`: Settings › Security: the sandbox, the permission mode,
    /// the guards, the protected places and where keys are kept.
    Security,
    /// `/settings`: Settings, on the tab last shown.
    Settings,
    /// `/skills`: the skills sheet.
    Skills,
    /// `/status`: the status sheet.
    Status,
    /// `/telemetry`: Settings › Logs, span export.
    Telemetry,
    /// `/thinking`: Settings › Effort, thinking on or off.
    Thinking,
    /// `/title`: name this session.
    Title,
    /// `/websearch`: Settings › Integrations, the web search section.
    Websearch,
}

/// One row of the table: what every frontend states about a command.
#[derive(Clone, Copy)]
struct Entry {
    name: &'static str,
    description: &'static str,
    usage: Option<&'static str>,
    aliases: &'static [&'static str],
    keywords: &'static [&'static str],
    scope: CommandScope,
    waits: bool,
}

impl Entry {
    /// `/name`: `description`, with no argument, alias or keyword, offered
    /// by every frontend and run at once.
    const fn new(name: &'static str, description: &'static str) -> Self {
        Self {
            name,
            description,
            usage: None,
            aliases: &[],
            keywords: &[],
            scope: CommandScope::Every,
            waits: false,
        }
    }

    /// What it takes after its name.
    const fn usage(mut self, usage: &'static str) -> Self {
        self.usage = Some(usage);
        self
    }

    /// The old names it keeps.
    const fn aliases(mut self, aliases: &'static [&'static str]) -> Self {
        self.aliases = aliases;
        self
    }

    /// Words a palette also finds it by.
    const fn keywords(mut self, keywords: &'static [&'static str]) -> Self {
        self.keywords = keywords;
        self
    }

    /// Offered by the terminal UI alone: it acts on what the terminal draws.
    const fn tui_only(mut self) -> Self {
        self.scope = CommandScope::Tui;
        self
    }

    /// Offered by the terminal UI and the desktop app, never over ACP: an
    /// editor manages its own open folders.
    const fn tui_and_app(mut self) -> Self {
        self.scope = CommandScope::TuiAndApp;
        self
    }

    /// Waits for the turn in flight instead of running at once.
    const fn waits(mut self) -> Self {
        self.waits = true;
        self
    }
}

impl Builtin {
    /// Every builtin once, in the order a list shows them (alphabetical).
    pub const ALL: [Self; 30] = [
        Self::Archive,
        Self::Aside,
        Self::Capabilities,
        Self::Clear,
        Self::Compact,
        Self::Context,
        Self::Copy,
        Self::Effort,
        Self::Exit,
        Self::Expand,
        Self::Keys,
        Self::Logger,
        Self::Mcp,
        Self::Mode,
        Self::Model,
        Self::Plugins,
        Self::Profile,
        Self::Project,
        Self::Provider,
        Self::Resume,
        Self::Retry,
        Self::Sandbox,
        Self::Security,
        Self::Settings,
        Self::Skills,
        Self::Status,
        Self::Telemetry,
        Self::Thinking,
        Self::Title,
        Self::Websearch,
    ];

    /// The table: one row per variant, each the data of §10.
    const fn entry(self) -> Entry {
        match self {
            // Kept with the session (`SessionMemory::set_archived`); the
            // session lists leave it out and `/resume --archived` finds it.
            Self::Archive => Entry::new(
                "archive",
                "Put this session away: out of the session list, kept and restorable",
            )
            .keywords(&["hide", "put away"]),
            // A card in the TUI's live area (§9.17), a notice and the
            // answer in an editor; never saved.
            Self::Aside => Entry::new("aside", "Ask a side question; the answer is not saved")
                .usage("question")
                .keywords(&["btw", "question"]),
            Self::Capabilities => Entry::new(
                "capabilities",
                "Turn capabilities on or off (Capabilities tab)",
            ),
            Self::Clear => Entry::new("clear", "Clear the conversation history"),
            Self::Compact => Entry::new("compact", "Compact the conversation to free up context"),
            Self::Context => Entry::new("context", "Show context-window usage"),
            Self::Copy => Entry::new("copy", "Copy last response to clipboard").usage("[n]"),
            Self::Effort => Entry::new(
                "effort",
                "The reasoning effort level, kept for new sessions (Effort tab)",
            )
            .usage("level"),
            Self::Exit => Entry::new("exit", "Exit").aliases(&["quit"]),
            // The detail view `ctrl+o` opens (§9.15). It acts on what the
            // terminal draws, so no editor lists it.
            Self::Expand => Entry::new(
                "expand",
                "Open the last step in full: output, diff, reasoning",
            )
            .keywords(&["detail", "inspect"])
            .tui_only(),
            Self::Keys => Entry::new("keys", "Every key and command").aliases(&["help"]),
            Self::Logger => Entry::new("logger", "The daily log files (Logs tab)"),
            // Reconnecting a server mid-turn would pull a tool from under it.
            Self::Mcp => Entry::new(
                "mcp",
                "MCP servers: edit, reload, disconnect (Integrations tab)",
            )
            .waits(),
            Self::Mode => Entry::new(
                "mode",
                "The permission mode, kept for new sessions (Permissions tab)",
            )
            .usage("manual | auto | bypass")
            .aliases(&["permissions"]),
            Self::Model => Entry::new(
                "model",
                "Switch model · per-model sampling · provider keys (Model tab)",
            )
            .usage("provider:model"),
            Self::Profile => Entry::new(
                "profile",
                "The convention profile, kept for new sessions (Profile tab)",
            )
            .usage("agents | claude | off"),
            // The project's record is the user's own, kept in their config
            // (`docs/design/projects.md`): the terminal edits it with
            // arguments, the app opens its dialog, and an editor, which
            // manages the folders it opens itself, never lists it.
            Self::Project => Entry::new(
                "project",
                "Show or change this project's folders: add or remove one, or make a new project",
            )
            .usage("[add <path> | remove <path> | new <name>]")
            .keywords(&["folders", "sources", "folder"])
            .tui_and_app(),
            Self::Provider => Entry::new(
                "provider",
                "The providers lulu talks to: add, edit or remove one (Providers tab)",
            )
            .aliases(&["providers"]),
            Self::Resume => Entry::new("resume", "Load or delete a saved session")
                .usage("id | --archived")
                .aliases(&["session", "sessions"]),
            // It starts a model turn, so it waits for the one in flight.
            Self::Retry => Entry::new("retry", "Run the last question again from scratch").waits(),
            // Global, not per session: the words say so (`commands::sandbox`).
            Self::Sandbox => Entry::new(
                "sandbox",
                "The OS sandbox for shell commands: on, off and its switches (Security tab)",
            )
            .usage("[on | off | network on|off | secrets on|off | processes on|off]")
            .keywords(&["seatbelt", "landlock", "isolation"])
            // A turn in flight runs under the settings it started with; the
            // change applies from the next one, so it waits for it to end.
            .waits(),
            // A page that shows, with the sandbox's and the mode's switches on
            // it: the guards and the protected places have none to turn.
            Self::Security => Entry::new(
                "security",
                "The sandbox, permissions, guards and where keys are kept (Security tab)",
            )
            .usage("[keys keyring|env]")
            .keywords(&["guards", "protected", "keyring", "safety"]),
            Self::Settings => Entry::new(
                "settings",
                "Every setting, one tab each (the tab last used)",
            ),
            Self::Plugins => {
                Entry::new("plugins", "Plugins: turn on or off, trust, remove, reload")
                    .usage("[text | reload | on | off | trust | untrust | remove <name>]")
            }
            Self::Skills => Entry::new(
                "skills",
                "Agent Skills: turn on or off, trust, add, remove, reload",
            )
            .usage(
                "[text | new <name> [--project] | remove | trust | untrust | on | off <name> | folder add | remove | on | off <path>]",
            ),
            Self::Status => Entry::new("status", "Show project, model, and configuration status"),
            Self::Telemetry => Entry::new("telemetry", "OpenTelemetry span export (Logs tab)"),
            Self::Thinking => Entry::new(
                "thinking",
                "Turn thinking on or off; the effort level is kept (Effort tab)",
            )
            .usage("on | off"),
            // The name a session list shows instead of its first message;
            // saved with the session (`SessionMemory::set_title`).
            Self::Title => Entry::new("title", "Name this session in the session list")
                .usage("words | --clear")
                .keywords(&["rename", "name"]),
            Self::Websearch => Entry::new(
                "websearch",
                "Web search: the plugin or provider it uses, or choose one (Integrations tab)",
            )
            .usage("name"),
        }
    }

    /// The canonical name, without the slash.
    #[must_use]
    pub const fn name(self) -> &'static str {
        self.entry().name
    }

    /// What it does, as a list shows it.
    #[must_use]
    pub const fn description(self) -> &'static str {
        self.entry().description
    }

    /// What it takes after its name, when it takes something.
    #[must_use]
    pub const fn usage(self) -> Option<&'static str> {
        self.entry().usage
    }

    /// The old names it keeps; it runs under each.
    #[must_use]
    pub const fn aliases(self) -> &'static [&'static str] {
        self.entry().aliases
    }

    /// Words a palette also finds it by, besides its description's; never
    /// names it runs under (those are aliases).
    #[must_use]
    pub const fn keywords(self) -> &'static [&'static str] {
        self.entry().keywords
    }

    /// The frontends that offer it: [`CommandScope::Tui`] for a command
    /// that acts on what the terminal draws, [`CommandScope::TuiAndApp`] for
    /// one that acts on the folders lulu itself opens; an editor lists
    /// neither.
    #[must_use]
    pub const fn scope(self) -> CommandScope {
        self.entry().scope
    }

    /// Whether it waits for the turn in flight (`/retry` starts a model
    /// turn, `/mcp` touches a connection the turn may use) instead of
    /// running at once like a sheet.
    #[must_use]
    pub const fn waits(self) -> bool {
        self.entry().waits
    }

    /// The command as a frontend advertises it: name, description, usage,
    /// aliases and scope.
    #[must_use]
    pub fn spec(self) -> SlashCommandSpec {
        let mut spec = SlashCommandSpec::new(self.name(), self.description())
            .aliases(self.aliases().iter().copied());
        if let Some(usage) = self.usage() {
            spec = spec.input_hint(usage);
        }
        spec = match self.scope() {
            CommandScope::Every => spec,
            CommandScope::Tui => spec.tui_only(),
            CommandScope::TuiAndApp => spec.tui_and_app(),
        };
        spec
    }

    /// Whether `verb`, a bare lowercase word, is its name or one of its
    /// aliases.
    #[must_use]
    pub fn matches(self, verb: &str) -> bool {
        self.name() == verb || self.aliases().contains(&verb)
    }

    /// The builtin `verb` names, by its name or an alias, with or without
    /// the slash and in any case.
    #[must_use]
    pub fn for_verb(verb: &str) -> Option<Self> {
        let normalized = verb.trim().trim_start_matches('/').to_lowercase();
        if normalized.is_empty() {
            return None;
        }
        Self::ALL
            .into_iter()
            .find(|builtin| builtin.matches(&normalized))
    }
}

#[cfg(test)]
mod tests;
