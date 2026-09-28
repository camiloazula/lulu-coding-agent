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

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum BuiltinHandler {
    Browser,
    Capabilities,
    Clear,
    Compact,
    Context,
    Copy,
    Ddg,
    Exa,
    Exit,
    Help,
    Logger,
    Mcp,
    Model,
    Permissions,
    Profile,
    Retry,
    Session,
    Status,
    Telemetry,
    Thinking,
    Tavily,
}

impl BuiltinHandler {
    /// The catalog name of the command this handler backs. Panels label the
    /// notices they raise with it so a selection renders exactly like the
    /// typed `/name value` form.
    pub(crate) fn command_name(self) -> &'static str {
        COMMANDS
            .iter()
            .find(|command| command.handler == self)
            .map_or("command", |command| command.name)
    }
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

    fn matches_query(&self, query: &str) -> bool {
        self.name.starts_with(query) || self.aliases.iter().any(|alias| alias.starts_with(query))
    }
}

/// Sorted alphabetically so the palette renders in stable order.
pub(crate) const COMMANDS: &[BuiltinCommand] = &[
    BuiltinCommand {
        name: "browser",
        desc: "Configure the browser (headless, window size, Chrome path)",
        usage: "",
        aliases: &[],
        handler: BuiltinHandler::Browser,
    },
    BuiltinCommand {
        name: "capabilities",
        desc: "Configure capabilities (io and web-search backends, on/off toggles)",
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
        desc: "Configure DuckDuckGo web-search result limit",
        usage: "",
        aliases: &["duckduckgo"],
        handler: BuiltinHandler::Ddg,
    },
    BuiltinCommand {
        name: "exa",
        desc: "Configure Exa web-search API key",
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
        name: "help",
        desc: "List available commands",
        usage: "",
        aliases: &[],
        handler: BuiltinHandler::Help,
    },
    BuiltinCommand {
        name: "logger",
        desc: "Configure the daily log file",
        usage: "",
        aliases: &[],
        handler: BuiltinHandler::Logger,
    },
    BuiltinCommand {
        name: "mcp",
        desc: "Inspect and reload MCP server connections",
        usage: "",
        aliases: &[],
        handler: BuiltinHandler::Mcp,
    },
    BuiltinCommand {
        name: "model",
        desc: "Switch model · per-model sampling · provider keys",
        usage: "provider:model",
        aliases: &[],
        handler: BuiltinHandler::Model,
    },
    BuiltinCommand {
        name: "permissions",
        desc: "Show / set this session's permission mode",
        usage: "default | auto | bypass | cycle [--save]",
        aliases: &[],
        handler: BuiltinHandler::Permissions,
    },
    BuiltinCommand {
        name: "profile",
        desc: "Show / set this session's convention profile",
        usage: "agents | claude [--save]",
        aliases: &[],
        handler: BuiltinHandler::Profile,
    },
    BuiltinCommand {
        name: "retry",
        desc: "Run the last question again from scratch",
        usage: "",
        aliases: &[],
        handler: BuiltinHandler::Retry,
    },
    BuiltinCommand {
        name: "session",
        desc: "Browse, load, or delete saved sessions",
        usage: "list | load <id> | delete <id>",
        aliases: &[],
        handler: BuiltinHandler::Session,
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
        desc: "Configure Tavily web-search API key",
        usage: "",
        aliases: &[],
        handler: BuiltinHandler::Tavily,
    },
    BuiltinCommand {
        name: "telemetry",
        desc: "Configure OpenTelemetry export",
        usage: "",
        aliases: &[],
        handler: BuiltinHandler::Telemetry,
    },
    BuiltinCommand {
        name: "thinking",
        desc: "Show / set this session's reasoning effort",
        usage: "reasoning level [--save]",
        aliases: &[],
        handler: BuiltinHandler::Thinking,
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

pub(crate) fn cmd_matches(app: &App) -> Vec<Cmd> {
    let text = &app.composer.input_buf;
    if !text.starts_with('/') || app.lists_closed() {
        return vec![];
    }
    let query = text[1..]
        .split_whitespace()
        .next()
        .unwrap_or("")
        .to_lowercase();
    if text.len() > 1 && text[1..].chars().any(char::is_whitespace) {
        return vec![];
    }
    palette(app)
        .into_iter()
        .filter(|command| command.matches_query(&query))
        .collect()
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
