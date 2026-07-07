//! Slash commands and the command palette.
//!
//! `COMMANDS` is the alphabetised built-in command table. It owns palette text,
//! aliases, and dispatch target so those views cannot drift. Capability-owned
//! commands are appended at runtime.

use capabilities_core::{CapabilityContext, SlashOutcome};
use engine::EngineOp;
use tokio::sync::mpsc;

use crate::app::App;
use crate::events::pending_reply::PendingReplySender;
use crate::panels;
use crate::turn::TurnBlock;

pub(crate) mod compact;
pub(crate) mod context;
pub(crate) mod doctor;
pub(crate) mod info;
pub(crate) mod model;
pub(crate) mod permissions;
pub(crate) mod prompt;
pub(crate) mod session;

// ── slash commands ────────────────────────────────────────────────────────────

#[derive(Clone)]
pub(crate) struct Cmd {
    pub(crate) name: String,
    pub(crate) desc: String,
}

#[derive(Clone, Copy)]
pub(crate) struct BuiltinCommand {
    pub(crate) name: &'static str,
    pub(crate) desc: &'static str,
    pub(crate) aliases: &'static [&'static str],
    handler: BuiltinHandler,
}

#[derive(Clone, Copy)]
enum BuiltinHandler {
    Browser,
    Capabilities,
    Clear,
    Compact,
    Context,
    Copy,
    Ddg,
    Doctor,
    Exa,
    Exit,
    Help,
    Logger,
    Mcp,
    Model,
    Permissions,
    Prompt,
    Session,
    Telemetry,
    Thinking,
    Tavily,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SlashAction {
    Continue,
    Quit,
    ClearScreen,
}

impl BuiltinCommand {
    fn palette_cmd(self) -> Cmd {
        Cmd {
            name: self.name.to_string(),
            desc: self.desc.to_string(),
        }
    }

    fn matches(self, verb: &str) -> bool {
        self.name == verb || self.aliases.contains(&verb)
    }
}

// Sorted alphabetically so the palette renders in stable order.
pub(crate) const COMMANDS: &[BuiltinCommand] = &[
    BuiltinCommand {
        name: "browser",
        desc: "Configure the browser (headless, window size, Chrome path)",
        aliases: &[],
        handler: BuiltinHandler::Browser,
    },
    BuiltinCommand {
        name: "capabilities",
        desc: "Configure capabilities (sandbox/web backend, on/off toggles)",
        aliases: &[],
        handler: BuiltinHandler::Capabilities,
    },
    BuiltinCommand {
        name: "clear",
        desc: "Clear conversation history",
        aliases: &[],
        handler: BuiltinHandler::Clear,
    },
    BuiltinCommand {
        name: "compact",
        desc: "Compact the conversation history",
        aliases: &[],
        handler: BuiltinHandler::Compact,
    },
    BuiltinCommand {
        name: "context",
        desc: "View context-window usage",
        aliases: &[],
        handler: BuiltinHandler::Context,
    },
    BuiltinCommand {
        name: "copy",
        desc: "Copy last response to clipboard",
        aliases: &[],
        handler: BuiltinHandler::Copy,
    },
    BuiltinCommand {
        name: "ddg",
        desc: "Configure DuckDuckGo web-search result limit",
        aliases: &["duckduckgo"],
        handler: BuiltinHandler::Ddg,
    },
    BuiltinCommand {
        name: "doctor",
        desc: "Check the active model's config for weak-model issues",
        aliases: &[],
        handler: BuiltinHandler::Doctor,
    },
    BuiltinCommand {
        name: "exa",
        desc: "Configure Exa web-search API key",
        aliases: &[],
        handler: BuiltinHandler::Exa,
    },
    BuiltinCommand {
        name: "exit",
        desc: "Exit",
        aliases: &["quit"],
        handler: BuiltinHandler::Exit,
    },
    BuiltinCommand {
        name: "help",
        desc: "Show this command list",
        aliases: &[],
        handler: BuiltinHandler::Help,
    },
    BuiltinCommand {
        name: "logger",
        desc: "Configure the daily log file",
        aliases: &[],
        handler: BuiltinHandler::Logger,
    },
    BuiltinCommand {
        name: "mcp",
        desc: "Inspect and reload MCP server connections",
        aliases: &[],
        handler: BuiltinHandler::Mcp,
    },
    BuiltinCommand {
        name: "model",
        desc: "Switch model · per-model sampling · provider keys",
        aliases: &[],
        handler: BuiltinHandler::Model,
    },
    BuiltinCommand {
        name: "permissions",
        desc: "Show / set permission mode",
        aliases: &[],
        handler: BuiltinHandler::Permissions,
    },
    BuiltinCommand {
        name: "prompt",
        desc: "View / edit / reset system prompt",
        aliases: &[],
        handler: BuiltinHandler::Prompt,
    },
    BuiltinCommand {
        name: "session",
        desc: "Browse, load, or delete saved sessions",
        aliases: &[],
        handler: BuiltinHandler::Session,
    },
    BuiltinCommand {
        name: "tavily",
        desc: "Configure Tavily web-search API key",
        aliases: &["tabily"],
        handler: BuiltinHandler::Tavily,
    },
    BuiltinCommand {
        name: "telemetry",
        desc: "Configure OpenTelemetry export",
        aliases: &[],
        handler: BuiltinHandler::Telemetry,
    },
    BuiltinCommand {
        name: "thinking",
        desc: "Set thinking level",
        aliases: &[],
        handler: BuiltinHandler::Thinking,
    },
];

/// Full palette = built-in commands ++ each loaded capability's
/// contributions, sorted alphabetically by name.
pub(crate) fn palette(app: &App) -> Vec<Cmd> {
    let mut out: Vec<Cmd> = COMMANDS
        .iter()
        .copied()
        .map(BuiltinCommand::palette_cmd)
        .collect();
    for cap in &app.slash_caps {
        for c in &cap.commands {
            out.push(Cmd {
                name: c.name.to_string(),
                desc: c.desc.to_string(),
            });
        }
    }
    for skill in skill_commands(app) {
        out.push(skill);
    }
    out.sort_by(|left, right| left.name.cmp(&right.name));
    out
}

/// Whether `verb` is a built-in slash verb the dispatcher handles — a
/// [`COMMANDS`] entry or one of its aliases. Leading `/` optional,
/// case-insensitive (mirrors `handle_slash`'s `verb.to_lowercase()`).
/// App-independent half of [`is_known_verb`], so it can be unit-tested against
/// the real `COMMANDS` without constructing an `App`.
pub(crate) fn is_builtin_verb(verb: &str) -> bool {
    builtin_for_verb(verb).is_some()
}

fn builtin_for_verb(verb: &str) -> Option<&'static BuiltinCommand> {
    let v = verb.trim().trim_start_matches('/').to_lowercase();
    if v.is_empty() {
        return None;
    }
    COMMANDS.iter().find(|cmd| cmd.matches(v.as_str()))
}

/// Whether `verb` is a slash command lulu will actually dispatch: a built-in
/// (incl. aliases) or a capability-contributed verb. Single source of truth for
/// "command vs. bare path/text" so [`handle_slash`]'s dispatch and
/// `handle_submit`'s routing can't drift — a leading-`/` file path
/// (`/Users/me/shot.png`) is NOT a command and must fall through to chat.
/// Case-insensitive; leading `/` optional.
pub(crate) fn is_known_verb(app: &App, verb: &str) -> bool {
    if is_builtin_verb(verb) {
        return true;
    }
    let v = verb.trim().trim_start_matches('/').to_lowercase();
    !v.is_empty() && (is_capability_verb(app, &v) || skill_for_verb(app, &v).is_some())
}

pub(crate) fn cmd_matches(app: &App) -> Vec<Cmd> {
    let text = &app.input_buf;
    if !text.starts_with('/') {
        return vec![];
    }
    let query = text[1..]
        .split_whitespace()
        .next()
        .unwrap_or("")
        .to_lowercase();
    if text.len() > 1 && text[1..].contains(' ') {
        return vec![];
    } // already completed verb
    palette(app)
        .into_iter()
        .filter(|c| c.name.starts_with(&query))
        .collect()
}

fn is_capability_verb(app: &App, verb: &str) -> bool {
    app.slash_caps
        .iter()
        .any(|cap| cap.commands.iter().any(|c| c.name == verb))
}

fn skill_commands(app: &App) -> Vec<Cmd> {
    if !skills_capability_active(app) {
        return Vec::new();
    }
    capability_skills::discover_current()
        .into_iter()
        .filter(|skill| {
            !is_builtin_verb(&skill.name) && !is_capability_verb(app, skill.name.as_str())
        })
        .map(|skill| Cmd {
            name: skill.name,
            desc: skill.description,
        })
        .collect()
}

fn skill_for_verb(app: &App, verb: &str) -> Option<capability_skills::Skill> {
    if !skills_capability_active(app) {
        return None;
    }
    if is_builtin_verb(verb) || is_capability_verb(app, verb) {
        return None;
    }
    capability_skills::discover_current()
        .into_iter()
        .find(|skill| skill.name == verb)
}

fn skills_capability_active(app: &App) -> bool {
    is_capability_verb(app, "skills")
}

/// Append a System block to the app's pending scrollback. The joiner
/// in `flush_pending` handles inter-cell spacing.
pub(crate) fn sys_msg(app: &mut App, text: impl Into<String>) {
    app.pending_blocks
        .push(TurnBlock::System { text: text.into() });
}

pub(crate) async fn handle_slash(
    app: &mut App,
    op_tx: &mpsc::Sender<EngineOp>,
    pending_tx: &PendingReplySender,
    cmd: &str,
) -> SlashAction {
    let parts: Vec<&str> = cmd.splitn(2, ' ').collect();
    let verb = parts[0].to_lowercase();
    let arg = parts.get(1).copied().unwrap_or("").trim();

    // Capability-owned verbs take precedence — a capability claims a
    // verb via `slash_commands()` and handles it via `handle_slash()`.
    let bare = verb.trim_start_matches('/');
    if bare == "skills" {
        handle_skills_cli(app, op_tx, arg);
        return SlashAction::Continue;
    }
    let cap_match = app
        .slash_caps
        .iter()
        .find(|c| c.commands.iter().any(|cmd| cmd.name == bare))
        .map(|c| c.instance.clone());
    if let Some(instance) = cap_match {
        let ctx = CapabilityContext::detached();
        let outcome = instance.handle_slash(bare, arg, &ctx).await;
        apply_outcome(app, op_tx, &verb, outcome).await;
        return SlashAction::Continue;
    }

    if let Some(skill) = skill_for_verb(app, bare) {
        handle_skill_invocation(app, op_tx, &skill.name, arg).await;
        return SlashAction::Continue;
    }

    if let Some(command) = builtin_for_verb(&verb) {
        dispatch_builtin(command.handler, app, op_tx, pending_tx, arg).await
    } else {
        sys_msg(
            app,
            format!("Unknown command: {verb}. Type /help to see available commands."),
        );
        SlashAction::Continue
    }
}

fn handle_skills_cli(app: &mut App, _op_tx: &mpsc::Sender<EngineOp>, arg: &str) {
    if !arg.trim().is_empty() {
        sys_msg(app, "Use /skills to open the interactive skills panel.");
    }
    app.panel = panels::ActivePanel::Skills(panels::SkillsPanel::new(&app.config));
}

async fn handle_skill_invocation(
    app: &mut App,
    op_tx: &mpsc::Sender<EngineOp>,
    skill_name: &str,
    arg: &str,
) {
    let text = skill_invocation_prompt(skill_name, arg);
    app.start_stream();
    op_tx
        .send(EngineOp::Chat {
            text,
            images: Vec::new(),
        })
        .await
        .ok();
}

fn skill_invocation_prompt(skill_name: &str, arg: &str) -> String {
    let arg = arg.trim();
    if arg.is_empty() {
        format!("Use the `{skill_name}` skill.")
    } else {
        format!("Use the `{skill_name}` skill with these arguments:\n\n{arg}")
    }
}

async fn dispatch_builtin(
    handler: BuiltinHandler,
    app: &mut App,
    op_tx: &mpsc::Sender<EngineOp>,
    pending_tx: &PendingReplySender,
    arg: &str,
) -> SlashAction {
    match handler {
        BuiltinHandler::Browser => info::browser(app),
        BuiltinHandler::Capabilities => info::capabilities(app),
        BuiltinHandler::Clear => {
            session::clear(app, op_tx).await;
            return SlashAction::ClearScreen;
        }
        BuiltinHandler::Compact => compact::compact(app, op_tx, pending_tx).await,
        BuiltinHandler::Context => context::context(app, op_tx, pending_tx).await,
        BuiltinHandler::Copy => session::copy(app),
        BuiltinHandler::Ddg => info::ddg(app),
        BuiltinHandler::Doctor => doctor::doctor(app),
        BuiltinHandler::Exa => info::exa(app),
        BuiltinHandler::Exit => return SlashAction::Quit,
        BuiltinHandler::Help => info::help(app),
        BuiltinHandler::Logger => info::logger(app),
        BuiltinHandler::Mcp => {
            app.panel = panels::ActivePanel::Mcp(panels::McpPanel::new());
        }
        BuiltinHandler::Model => model::model(app),
        BuiltinHandler::Permissions => permissions::permissions(app, arg),
        BuiltinHandler::Prompt => prompt::prompt(app, arg),
        BuiltinHandler::Session => session::session(app, op_tx, pending_tx, arg).await,
        BuiltinHandler::Tavily => info::tavily(app),
        BuiltinHandler::Telemetry => info::telemetry(app),
        BuiltinHandler::Thinking => permissions::thinking(app, arg),
    }
    SlashAction::Continue
}

async fn apply_outcome(
    app: &mut App,
    op_tx: &mpsc::Sender<EngineOp>,
    verb: &str,
    outcome: SlashOutcome,
) {
    match outcome {
        SlashOutcome::SysMsg(text) => sys_msg(app, text),
        SlashOutcome::Chat(text) => {
            // `handle_submit` already echoed the original `/`-command as a
            // UserBar before dispatching here, so we must NOT push a second
            // (reconstructed) bar — that rendered the command twice. Just
            // kick the engine.
            app.start_stream();
            op_tx
                .send(EngineOp::Chat {
                    text,
                    images: Vec::new(),
                })
                .await
                .ok();
        }
        SlashOutcome::Unhandled => sys_msg(
            app,
            format!("Capability did not handle {verb}. Type /help to see available commands."),
        ),
    }
}

#[cfg(test)]
mod tests;
