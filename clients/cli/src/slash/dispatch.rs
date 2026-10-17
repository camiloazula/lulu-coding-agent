//! Slash-command parsing and dispatch.

use agent::capabilities_core::SlashOutcome;
use agent::AgentOp;
use tokio::sync::mpsc;

use crate::app::App;
use crate::events::pending_reply::{self, PendingReplySender};
use crate::panels::{self, SettingsTab};

use super::catalog::{agent_command_for_verb, builtin_for_verb, is_builtin_verb, BuiltinHandler};
use super::feedback::{error_msg, sys_msg};
use super::{aside, compact, context, info, permissions, profile, session, status};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SlashAction {
    Continue,
    Quit,
    ClearScreen,
}

pub(crate) fn command_parts(command: &str) -> (&str, &str) {
    let command = command.trim();
    if let Some(split_at) = command.find(char::is_whitespace) {
        (&command[..split_at], command[split_at..].trim())
    } else {
        (command, "")
    }
}

pub(crate) async fn handle_slash(
    app: &mut App,
    op_tx: &mpsc::Sender<AgentOp>,
    pending_tx: &PendingReplySender,
    cmd: &str,
) -> SlashAction {
    // `cmd` is as typed, so a paste can never be the verb (§9.1); the
    // arguments get their pastes back here, and `/aside` alone also keeps
    // what was typed, for its card (§9.17).
    let (verb, typed_arg) = command_parts(cmd);
    let expanded = app.expand_pastes(typed_arg);
    let arg = expanded.trim();
    let verb = verb.to_lowercase();
    let bare = verb.trim_start_matches('/');

    if !is_builtin_verb(bare) {
        if let Some(command) = agent_command_for_verb(app, bare) {
            let canonical = command.name.clone();
            run_agent_slash(app, op_tx, &canonical, arg).await;
            return SlashAction::Continue;
        }
    }

    if let Some(command) = builtin_for_verb(&verb) {
        dispatch_builtin(command.handler, app, op_tx, pending_tx, arg, typed_arg).await
    } else {
        error_msg(
            app,
            format!("Unknown command: {verb}. Type /keys to see every command."),
        );
        SlashAction::Continue
    }
}

/// `/skills [text]`: the Skills sheet, its filter holding `text` (§10), so
/// `/skills reload` lands on Reload and a skill's name on its row.
pub(super) fn handle_skills_cli(app: &mut App, arg: &str) {
    let sheet = panels::SkillsSheet::new(
        &app.settings.config,
        app.profile(),
        app.settings.workspace_dirs.clone(),
    );
    app.panel = panels::ActivePanel::Skills(sheet.filtered(arg.trim()));
}

async fn run_agent_slash(app: &mut App, op_tx: &mpsc::Sender<AgentOp>, verb: &str, arg: &str) {
    let (reply, response) = tokio::sync::oneshot::channel();
    if op_tx
        .send(AgentOp::Slash {
            session_id: app.conversation_id(),
            verb: verb.to_string(),
            arg: arg.to_string(),
            reply,
        })
        .await
        .is_err()
    {
        error_msg(app, "Command failed because the agent is unavailable.");
        return;
    }
    match response.await {
        Ok(Ok(outcome)) => {
            refresh_agent_commands(app, op_tx).await;
            apply_outcome(app, op_tx, verb, outcome).await;
        }
        Ok(Err(error)) => error_msg(app, error),
        Err(_) => error_msg(app, "Command failed because the agent stopped responding."),
    }
}

/// Replace the palette's agent commands with the current session's: its
/// skills follow its profile.
pub(super) async fn refresh_agent_commands(app: &mut App, op_tx: &mpsc::Sender<AgentOp>) {
    let (reply, response) = tokio::sync::oneshot::channel();
    let session_id = app.conversation_id();
    if op_tx
        .send(AgentOp::SlashCommands { session_id, reply })
        .await
        .is_ok()
    {
        if let Ok(commands) = response.await {
            app.settings.slash_commands = commands;
        }
    }
}

async fn dispatch_builtin(
    handler: BuiltinHandler,
    app: &mut App,
    op_tx: &mpsc::Sender<AgentOp>,
    pending_tx: &PendingReplySender,
    arg: &str,
    typed_arg: &str,
) -> SlashAction {
    match handler {
        BuiltinHandler::Aside => aside::aside(app, pending_tx, typed_arg),
        BuiltinHandler::Browser => info::browser(app),
        BuiltinHandler::Capabilities => info::capabilities(app),
        BuiltinHandler::Clear => {
            session::clear(app, op_tx).await;
            return SlashAction::ClearScreen;
        }
        BuiltinHandler::Compact => compact::compact(app, op_tx, pending_tx).await,
        BuiltinHandler::Context => context::context(app, op_tx, pending_tx).await,
        BuiltinHandler::Copy => session::copy(app),
        BuiltinHandler::Effort => permissions::effort(app, op_tx, arg).await,
        BuiltinHandler::Exit => return SlashAction::Quit,
        BuiltinHandler::Expand => info::expand(app),
        BuiltinHandler::Keys => info::keys(app),
        BuiltinHandler::Logger => info::logger(app),
        BuiltinHandler::Mcp => info::mcp(app),
        BuiltinHandler::Skills => handle_skills_cli(app, arg),
        BuiltinHandler::Model => {
            if arg.is_empty() {
                info::open(app, SettingsTab::Model, None);
            } else {
                // `/model <id>` is a string boundary: parse strictly, once.
                match arg.parse::<agent::ModelRef>() {
                    Ok(reference) => {
                        pending_reply::start_model_change(app, op_tx, pending_tx, reference).await;
                    }
                    Err(error) => error_msg(app, error.to_string()),
                }
            }
        }
        BuiltinHandler::Mode => permissions::mode(app, op_tx, arg).await,
        BuiltinHandler::Profile => profile::profile(app, op_tx, arg).await,
        BuiltinHandler::Provider => info::providers(app),
        BuiltinHandler::Retry => session::retry(app, op_tx).await,
        BuiltinHandler::Resume => session::resume(app, op_tx, pending_tx, arg).await,
        BuiltinHandler::Settings => info::settings(app),
        BuiltinHandler::Status => status::status(app, op_tx).await,
        BuiltinHandler::Telemetry => info::telemetry(app),
        BuiltinHandler::Thinking => permissions::thinking(app, op_tx, arg).await,
        BuiltinHandler::Websearch => info::websearch(app),
    }
    SlashAction::Continue
}

pub(super) async fn apply_outcome(
    app: &mut App,
    op_tx: &mpsc::Sender<AgentOp>,
    verb: &str,
    outcome: SlashOutcome,
) {
    match outcome {
        SlashOutcome::SysMsg(text) => sys_msg(app, text),
        SlashOutcome::Chat(text) => {
            // Reserved before the turn starts: the agent answers only when idle.
            let session_id = app.session_for_turn(op_tx).await;
            app.start_stream();
            if op_tx
                .send(AgentOp::Chat {
                    session_id,
                    text,
                    images: Vec::new(),
                })
                .await
                .is_err()
            {
                app.finish_stream();
                error_msg(
                    app,
                    "Command could not start a turn because the agent is unavailable.",
                );
            }
        }
        SlashOutcome::Unhandled => error_msg(
            app,
            format!("Capability did not handle {verb}. Type /keys to see every command."),
        ),
    }
}
