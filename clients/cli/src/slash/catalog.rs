//! Authoritative slash-command metadata and lookup.

use crate::app::App;

#[derive(Clone)]
pub(crate) struct Cmd {
    pub(crate) name: String,
    pub(crate) desc: String,
    pub(crate) usage: String,
    pub(crate) aliases: Vec<String>,
}

#[derive(Clone, Copy)]
pub(crate) struct BuiltinCommand {
    pub(crate) name: &'static str,
    pub(crate) desc: &'static str,
    pub(crate) usage: &'static str,
    pub(crate) aliases: &'static [&'static str],
    pub(super) handler: BuiltinHandler,
}

/// What a builtin command does; `dispatch_builtin` runs it.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum BuiltinHandler {
    Browser,
    Capabilities,
    Clear,
    Compact,
    Context,
    Copy,
    Ddg,
    Effort,
    Exa,
    Exit,
    Keys,
    Logger,
    Mcp,
    Mode,
    Model,
    Profile,
    Resume,
    Retry,
    Settings,
    Status,
    Telemetry,
    Tavily,
}

impl BuiltinCommand {
    fn palette_cmd(self) -> Cmd {
        Cmd {
            name: self.name.to_string(),
            desc: self.desc.to_string(),
            usage: self.usage.to_string(),
            aliases: self.aliases.iter().map(ToString::to_string).collect(),
        }
    }

    fn matches(self, verb: &str) -> bool {
        self.name == verb || self.aliases.contains(&verb)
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

    pub(crate) fn description_with_aliases(&self) -> String {
        if self.aliases.is_empty() {
            return self.desc.clone();
        }
        let aliases = self
            .aliases
            .iter()
            .map(|alias| format!("/{alias}"))
            .collect::<Vec<_>>()
            .join(", ");
        format!("{} · alias: {aliases}", self.desc)
    }
}

/// Sorted alphabetically so the palette renders in stable order.
/// The builtin commands under their canonical names (§10), each with the
/// old names it keeps as aliases. Sorted alphabetically so the palette
/// renders in stable order.
pub(crate) const COMMANDS: &[BuiltinCommand] = &[
    BuiltinCommand {
        name: "browser",
        desc: "The browser: headless, window size, Chrome path (Integrations tab)",
        usage: "",
        aliases: &[],
        handler: BuiltinHandler::Browser,
    },
    BuiltinCommand {
        name: "capabilities",
        desc: "Turn capabilities on or off (Capabilities tab)",
        usage: "",
        aliases: &[],
        handler: BuiltinHandler::Capabilities,
    },
    BuiltinCommand {
        name: "clear",
        desc: "Clear the conversation history",
        usage: "",
        aliases: &[],
        handler: BuiltinHandler::Clear,
    },
    BuiltinCommand {
        name: "compact",
        desc: "Compact the conversation to free up context",
        usage: "",
        aliases: &[],
        handler: BuiltinHandler::Compact,
    },
    BuiltinCommand {
        name: "context",
        desc: "Show context-window usage",
        usage: "",
        aliases: &[],
        handler: BuiltinHandler::Context,
    },
    BuiltinCommand {
        name: "copy",
        desc: "Copy last response to clipboard",
        usage: "",
        aliases: &[],
        handler: BuiltinHandler::Copy,
    },
    BuiltinCommand {
        name: "ddg",
        desc: "DuckDuckGo web search (Integrations tab)",
        usage: "",
        aliases: &["duckduckgo"],
        handler: BuiltinHandler::Ddg,
    },
    BuiltinCommand {
        name: "effort",
        desc: "This session's reasoning effort (Effort tab)",
        usage: "level [--save]",
        aliases: &["thinking"],
        handler: BuiltinHandler::Effort,
    },
    BuiltinCommand {
        name: "exa",
        desc: "Exa web search (Integrations tab)",
        usage: "",
        aliases: &[],
        handler: BuiltinHandler::Exa,
    },
    BuiltinCommand {
        name: "exit",
        desc: "Exit",
        usage: "",
        aliases: &["quit"],
        handler: BuiltinHandler::Exit,
    },
    BuiltinCommand {
        name: "keys",
        desc: "Every key and command",
        usage: "",
        aliases: &["help"],
        handler: BuiltinHandler::Keys,
    },
    BuiltinCommand {
        name: "logger",
        desc: "The daily log files (Logs tab)",
        usage: "",
        aliases: &[],
        handler: BuiltinHandler::Logger,
    },
    BuiltinCommand {
        name: "mcp",
        desc: "MCP servers: edit, reload, disconnect (Integrations tab)",
        usage: "",
        aliases: &[],
        handler: BuiltinHandler::Mcp,
    },
    BuiltinCommand {
        name: "mode",
        desc: "This session's permission mode (Permissions tab)",
        usage: "default | auto | bypass | cycle [--save]",
        aliases: &["permissions"],
        handler: BuiltinHandler::Mode,
    },
    BuiltinCommand {
        name: "model",
        desc: "Switch model · per-model sampling · provider keys (Model tab)",
        usage: "provider:model",
        aliases: &[],
        handler: BuiltinHandler::Model,
    },
    BuiltinCommand {
        name: "profile",
        desc: "This session's convention profile (Profile tab)",
        usage: "agents | claude [--save]",
        aliases: &[],
        handler: BuiltinHandler::Profile,
    },
    BuiltinCommand {
        name: "resume",
        desc: "Load or delete a saved session",
        usage: "id",
        aliases: &["session", "sessions"],
        handler: BuiltinHandler::Resume,
    },
    BuiltinCommand {
        name: "retry",
        desc: "Run the last question again from scratch",
        usage: "",
        aliases: &[],
        handler: BuiltinHandler::Retry,
    },
    BuiltinCommand {
        name: "settings",
        desc: "Every setting, one tab each (the tab last used)",
        usage: "",
        aliases: &[],
        handler: BuiltinHandler::Settings,
    },
    BuiltinCommand {
        name: "status",
        desc: "Show workspace, model, and configuration status",
        usage: "",
        aliases: &[],
        handler: BuiltinHandler::Status,
    },
    BuiltinCommand {
        name: "tavily",
        desc: "Tavily web search (Integrations tab)",
        usage: "",
        aliases: &[],
        handler: BuiltinHandler::Tavily,
    },
    BuiltinCommand {
        name: "telemetry",
        desc: "OpenTelemetry span export (Logs tab)",
        usage: "",
        aliases: &[],
        handler: BuiltinHandler::Telemetry,
    },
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
        out.push(Cmd {
            name: command.name.clone(),
            desc: command.description.clone(),
            usage: command.input_hint.clone().unwrap_or_default(),
            aliases: command.aliases.clone(),
        });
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

pub(super) fn agent_command_for_verb<'a>(
    app: &'a App,
    verb: &str,
) -> Option<&'a agent::SlashCommandSpec> {
    app.settings
        .slash_commands
        .iter()
        .find(|command| command.matches(verb))
}
