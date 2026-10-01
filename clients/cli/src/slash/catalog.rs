//! Authoritative slash-command metadata and lookup.

use agent::{CommandScope, SlashCommandSpec};

use crate::app::App;
use crate::keymap::Binding;

/// A command as the palette and the keys sheet list it: a builtin or one
/// the agent offers (a skill).
#[derive(Clone)]
pub(crate) struct Cmd {
    pub(crate) name: String,
    pub(crate) desc: String,
    pub(crate) usage: String,
    pub(crate) aliases: Vec<String>,
    /// The key that does the same, from the keymap (`ctrl+o` for `/expand`).
    pub(crate) shortcut: Option<Binding>,
    /// Words the `ctrl+k` palette also finds it by, besides its
    /// description's; never names it runs under (those are aliases).
    pub(crate) keywords: Vec<String>,
}

#[derive(Clone, Copy)]
pub(crate) struct BuiltinCommand {
    pub(crate) name: &'static str,
    pub(crate) desc: &'static str,
    pub(crate) usage: &'static str,
    pub(crate) aliases: &'static [&'static str],
    /// The key that does the same; the palette and the keys sheet show it.
    pub(crate) shortcut: Option<Binding>,
    /// Words the `ctrl+k` palette also finds it by ([`Cmd::keywords`]).
    pub(crate) keywords: &'static [&'static str],
    /// The frontends that offer it: [`CommandScope::Tui`] for a command
    /// that acts on what the terminal draws, which ACP never advertises.
    pub(crate) scope: CommandScope,
    pub(super) handler: BuiltinHandler,
}

/// What a builtin command does; `dispatch_builtin` runs it.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum BuiltinHandler {
    Aside,
    Browser,
    Capabilities,
    Clear,
    Compact,
    Context,
    Copy,
    Effort,
    Exit,
    Expand,
    Keys,
    Logger,
    Mcp,
    Mode,
    Model,
    Profile,
    Resume,
    Retry,
    Settings,
    Skills,
    Status,
    Telemetry,
    Websearch,
}

impl BuiltinCommand {
    /// `/name`: `desc`, run by `handler`, with no argument, alias, key or
    /// keyword, offered by every frontend.
    const fn new(name: &'static str, desc: &'static str, handler: BuiltinHandler) -> Self {
        Self {
            name,
            desc,
            usage: "",
            aliases: &[],
            shortcut: None,
            keywords: &[],
            scope: CommandScope::Every,
            handler,
        }
    }

    /// What it takes after its name.
    const fn usage(mut self, usage: &'static str) -> Self {
        self.usage = usage;
        self
    }

    /// The old names it keeps.
    const fn aliases(mut self, aliases: &'static [&'static str]) -> Self {
        self.aliases = aliases;
        self
    }

    /// The key that does the same.
    const fn shortcut(mut self, binding: Binding) -> Self {
        self.shortcut = Some(binding);
        self
    }

    /// Words the palette also finds it by.
    const fn keywords(mut self, keywords: &'static [&'static str]) -> Self {
        self.keywords = keywords;
        self
    }

    /// Offered by the terminal UI alone.
    const fn tui_only(mut self) -> Self {
        self.scope = CommandScope::Tui;
        self
    }

    /// The command as every frontend's metadata states it, its scope too.
    pub(crate) fn spec(self) -> SlashCommandSpec {
        let mut spec = SlashCommandSpec::new(self.name, self.desc).aliases(self.aliases.to_vec());
        if !self.usage.is_empty() {
            spec = spec.input_hint(self.usage);
        }
        if self.scope == CommandScope::Tui {
            spec = spec.tui_only();
        }
        spec
    }

    fn palette_cmd(self) -> Cmd {
        Cmd {
            shortcut: self.shortcut,
            keywords: self.keywords.iter().map(ToString::to_string).collect(),
            ..Cmd::from(&self.spec())
        }
    }

    fn matches(self, verb: &str) -> bool {
        self.name == verb || self.aliases.contains(&verb)
    }
}

impl From<&SlashCommandSpec> for Cmd {
    fn from(spec: &SlashCommandSpec) -> Self {
        Self {
            name: spec.name.clone(),
            desc: spec.description.clone(),
            usage: spec.input_hint.clone().unwrap_or_default(),
            aliases: spec.aliases.clone(),
            shortcut: None,
            keywords: Vec::new(),
        }
    }
}

impl Cmd {
    pub(crate) fn syntax(&self) -> String {
        if self.usage.is_empty() {
            format!("/{}", self.name)
        } else {
            format!("/{} [{}]", self.name, self.usage)
        }
    }

    /// The description as the palette and the keys sheet list it: the
    /// words, then the key that does the same, then the other names, each
    /// after ` · ` (`Open the last step in full… · ctrl+o`, `Every key and
    /// command · alias: /help`).
    pub(crate) fn listed_description(&self) -> String {
        let mut parts = vec![self.desc.clone()];
        parts.extend(self.shortcut.map(Binding::label));
        if !self.aliases.is_empty() {
            let aliases = self
                .aliases
                .iter()
                .map(|alias| format!("/{alias}"))
                .collect::<Vec<_>>()
                .join(", ");
            parts.push(format!("alias: {aliases}"));
        }
        parts.join(crate::format::FACT_SEPARATOR)
    }

    /// What the `ctrl+k` palette finds it by besides its names: the words
    /// of its description, then its keywords.
    pub(crate) fn search_words(&self) -> String {
        std::iter::once(self.desc.as_str())
            .chain(self.keywords.iter().map(String::as_str))
            .collect::<Vec<_>>()
            .join(" ")
    }
}

/// The builtin commands under their canonical names (§10), each with the
/// old names it keeps as aliases. Sorted alphabetically so the palette
/// renders in stable order. A command is a place or an action, never a
/// provider: a slot with alternatives (web search) has one command.
/// `slash/tests.rs` fails on a command that names one of them.
pub(crate) const COMMANDS: &[BuiltinCommand] = &[
    // A card in the live area (§9.17), so no editor lists it.
    BuiltinCommand::new(
        "aside",
        "Ask a side question; the answer is not saved",
        BuiltinHandler::Aside,
    )
    .usage("question")
    .keywords(&["btw", "question"])
    .tui_only(),
    BuiltinCommand::new(
        "browser",
        "The browser: headless, window size, Chrome path (Integrations tab)",
        BuiltinHandler::Browser,
    ),
    BuiltinCommand::new(
        "capabilities",
        "Turn capabilities on or off (Capabilities tab)",
        BuiltinHandler::Capabilities,
    ),
    BuiltinCommand::new(
        "clear",
        "Clear the conversation history",
        BuiltinHandler::Clear,
    ),
    BuiltinCommand::new(
        "compact",
        "Compact the conversation to free up context",
        BuiltinHandler::Compact,
    ),
    BuiltinCommand::new(
        "context",
        "Show context-window usage",
        BuiltinHandler::Context,
    ),
    BuiltinCommand::new(
        "copy",
        "Copy last response to clipboard",
        BuiltinHandler::Copy,
    ),
    BuiltinCommand::new(
        "effort",
        "This session's reasoning effort (Effort tab)",
        BuiltinHandler::Effort,
    )
    .usage("level [--save]")
    .aliases(&["thinking"]),
    BuiltinCommand::new("exit", "Exit", BuiltinHandler::Exit).aliases(&["quit"]),
    // The detail view `ctrl+o` opens (§9.15). It acts on what the terminal
    // draws, so no editor lists it.
    BuiltinCommand::new(
        "expand",
        "Open the last step in full: output, diff, reasoning",
        BuiltinHandler::Expand,
    )
    .shortcut(crate::keymap::DETAIL)
    .keywords(&["detail", "inspect"])
    .tui_only(),
    BuiltinCommand::new("keys", "Every key and command", BuiltinHandler::Keys)
        .shortcut(crate::keymap::KEYS_SHEET)
        .aliases(&["help"]),
    BuiltinCommand::new(
        "logger",
        "The daily log files (Logs tab)",
        BuiltinHandler::Logger,
    ),
    BuiltinCommand::new(
        "mcp",
        "MCP servers: edit, reload, disconnect (Integrations tab)",
        BuiltinHandler::Mcp,
    ),
    BuiltinCommand::new(
        "mode",
        "This session's permission mode (Permissions tab)",
        BuiltinHandler::Mode,
    )
    .usage("default | auto | bypass | cycle [--save]")
    .aliases(&["permissions"]),
    BuiltinCommand::new(
        "model",
        "Switch model · per-model sampling · provider keys (Model tab)",
        BuiltinHandler::Model,
    )
    .usage("provider:model"),
    BuiltinCommand::new(
        "profile",
        "This session's convention profile (Profile tab)",
        BuiltinHandler::Profile,
    )
    .usage("agents | claude [--save]"),
    BuiltinCommand::new(
        "resume",
        "Load or delete a saved session",
        BuiltinHandler::Resume,
    )
    .usage("id")
    .aliases(&["session", "sessions"]),
    BuiltinCommand::new(
        "retry",
        "Run the last question again from scratch",
        BuiltinHandler::Retry,
    ),
    BuiltinCommand::new(
        "settings",
        "Every setting, one tab each (the tab last used)",
        BuiltinHandler::Settings,
    ),
    BuiltinCommand::new(
        "skills",
        "Agent Skills: trust a project skill, reload",
        BuiltinHandler::Skills,
    ),
    BuiltinCommand::new(
        "status",
        "Show workspace, model, and configuration status",
        BuiltinHandler::Status,
    ),
    BuiltinCommand::new(
        "telemetry",
        "OpenTelemetry span export (Logs tab)",
        BuiltinHandler::Telemetry,
    ),
    BuiltinCommand::new(
        "websearch",
        "Web search: the provider it uses and each one's key (Integrations tab)",
        BuiltinHandler::Websearch,
    ),
];

pub(crate) fn palette(app: &App) -> Vec<Cmd> {
    let mut out: Vec<Cmd> = COMMANDS
        .iter()
        .copied()
        .map(BuiltinCommand::palette_cmd)
        .collect();
    for command in &app.settings.slash_commands {
        if is_builtin_verb(&command.name) {
            continue;
        }
        out.push(Cmd::from(command));
    }
    out.sort_by(|left, right| left.name.cmp(&right.name));
    out
}

pub(crate) fn is_builtin_verb(verb: &str) -> bool {
    builtin_for_verb(verb).is_some()
}

pub(super) fn builtin_for_verb(verb: &str) -> Option<&'static BuiltinCommand> {
    let normalized = verb.trim().trim_start_matches('/').to_lowercase();
    if normalized.is_empty() {
        return None;
    }
    COMMANDS
        .iter()
        .find(|command| command.matches(normalized.as_str()))
}

pub(crate) fn is_known_verb(app: &App, verb: &str) -> bool {
    if is_builtin_verb(verb) {
        return true;
    }
    let normalized = verb.trim().trim_start_matches('/').to_lowercase();
    !normalized.is_empty() && agent_command_for_verb(app, &normalized).is_some()
}

pub(crate) fn is_agent_verb(app: &App, verb: &str) -> bool {
    if is_builtin_verb(verb) {
        return false;
    }
    let normalized = verb.trim().trim_start_matches('/').to_lowercase();
    !normalized.is_empty() && agent_command_for_verb(app, &normalized).is_some()
}

pub(crate) fn requires_idle(app: &App, verb: &str) -> bool {
    let normalized = verb.trim().trim_start_matches('/').to_lowercase();
    // `/retry` starts a model turn, so it waits for the one in flight.
    matches!(normalized.as_str(), "mcp" | "retry") || is_agent_verb(app, &normalized)
}

/// What the `/` palette lists (§9.13): with the input starting with `/`
/// and no space yet, the commands then the skills that the word after the
/// slash matches, best first ([`crate::panels::palette::matching`]).
/// Nothing while `esc` has closed the list at this text, or a sheet is
/// open over the input.
pub(crate) fn cmd_matches(app: &App) -> Vec<Cmd> {
    cmd_focus(app).0
}

/// [`cmd_matches`], and the index of the focused one: the input's
/// `palette_idx` counts the moves from where the focus starts, on the
/// command the word names exactly, else the best match
/// ([`crate::panels::palette::matching_focused`]).
pub(crate) fn cmd_focus(app: &App) -> (Vec<Cmd>, usize) {
    let Some(query) = command_query(app) else {
        return (vec![], 0);
    };
    let commands = palette(app);
    let entries = crate::panels::palette::command_entries(&commands, true);
    let (rows, first) = crate::panels::palette::matching_focused(&entries, query);
    let matches: Vec<Cmd> = rows
        .iter()
        .filter_map(|row| {
            commands
                .iter()
                .find(|command| row.id.strip_prefix('/') == Some(command.name.as_str()))
        })
        .cloned()
        .collect();
    let focus = crate::panels::palette::moved_focus(first, app.composer.palette_idx, matches.len());
    (matches, focus)
}

/// The word the `/` palette matches: what follows the slash, while the
/// input starts with one, holds no space and nothing hides the list.
pub(crate) fn command_query(app: &App) -> Option<&str> {
    let query = app.composer.input_buf.strip_prefix('/')?;
    if query.chars().any(char::is_whitespace) || app.lists_closed() || app.panel.is_open() {
        return None;
    }
    Some(query)
}

pub(super) fn agent_command_for_verb<'a>(app: &'a App, verb: &str) -> Option<&'a SlashCommandSpec> {
    app.settings
        .slash_commands
        .iter()
        .find(|command| command.matches(verb))
}
