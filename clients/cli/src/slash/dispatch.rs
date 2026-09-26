//! Slash-command parsing and dispatch.

use agent::AgentOp;
use capabilities_core::SlashOutcome;
use tokio::sync::mpsc;

use crate::app::App;
use crate::events::pending_reply::{self, PendingReplySender};
use crate::panels::{self, CommandResultTone};

use super::catalog::{agent_command_for_verb, builtin_for_verb, is_builtin_verb, BuiltinHandler};
use super::feedback::command_output;
use super::{compact, context, info, model, permissions, session, status};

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
    let (verb, arg) = command_parts(cmd);
    let verb = verb.to_lowercase();
    let bare = verb.trim_start_matches('/');

    if bare == "skills" && arg.is_empty() {
        handle_skills_cli(app);
        return SlashAction::Continue;
    }
    if bare == "profile" {
        handle_profile(app, op_tx, pending_tx, arg).await;
        return SlashAction::Continue;
    }
    if !is_builtin_verb(bare) {
        if let Some(command) = agent_command_for_verb(app, bare) {
            let canonical = command.name.clone();
            run_agent_slash(app, op_tx, &canonical, arg).await;
            return SlashAction::Continue;
        }
    }

    if let Some(command) = builtin_for_verb(&verb) {
        dispatch_builtin(command.handler, app, op_tx, pending_tx, arg).await
    } else if let Some(command) = agent_command_for_verb(app, bare) {
        let canonical = command.name.clone();
        run_agent_slash(app, op_tx, &canonical, arg).await;
        SlashAction::Continue
    } else {
        command_output(
            app,
            "command",
            Some(&verb),
            CommandResultTone::Error,
            format!("Unknown command: {verb}. Type /help to see available commands."),
        );
        SlashAction::Continue
    }
}

pub(super) fn handle_skills_cli(app: &mut App) {
    app.panel = panels::ActivePanel::Skills(panels::SkillsPanel::new(
        &app.settings.config,
        app.settings.workspace_dirs.clone(),
    ));
}

async fn handle_profile(
    app: &mut App,
    op_tx: &mpsc::Sender<AgentOp>,
    pending_tx: &PendingReplySender,
    arg: &str,
) {
    if arg.trim().is_empty() {
        app.panel = panels::ActivePanel::Profile(panels::ProfilePanel::new(&app.settings.config));
        return;
    }
    let Some(profile) = capability_profile::Profile::parse(arg) else {
        let names = capability_profile::Profile::ALL
            .iter()
            .map(|profile| profile.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        command_output(
            app,
            "profile",
            Some(arg),
            CommandResultTone::Error,
            format!("Unknown profile: {arg}. Use one of: {names}"),
        );
        return;
    };
    let _ = pending_reply::start_profile_change(app, op_tx, pending_tx, profile).await;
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
        command_output(
            app,
            verb,
            None,
            CommandResultTone::Error,
            "Command failed because the agent is unavailable.",
        );
        return;
    }
    match response.await {
        Ok(Ok(outcome)) => {
            refresh_agent_commands(app, op_tx).await;
            apply_outcome(app, op_tx, verb, outcome).await;
        }
        Ok(Err(error)) => command_output(app, verb, None, CommandResultTone::Error, error),
        Err(_) => command_output(
            app,
            verb,
            None,
            CommandResultTone::Error,
            "Command failed because the agent stopped responding.",
        ),
    }
}

async fn refresh_agent_commands(app: &mut App, op_tx: &mpsc::Sender<AgentOp>) {
    let (reply, response) = tokio::sync::oneshot::channel();
    if op_tx.send(AgentOp::SlashCommands { reply }).await.is_ok() {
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
        BuiltinHandler::Exa => info::exa(app),
        BuiltinHandler::Exit => return SlashAction::Quit,
        BuiltinHandler::Help => info::help(app),
        BuiltinHandler::Logger => info::logger(app),
        BuiltinHandler::Mcp => {
            app.panel = panels::ActivePanel::Mcp(panels::McpPanel::new(
                app.settings.capabilities.mcp.clone(),
            ));
        }
        BuiltinHandler::Model => {
            if arg.is_empty() {
                model::model(app);
            } else {
                // `/model <id>` is a string boundary: parse strictly, once.
                match arg.parse::<::model::ModelRef>() {
                    Ok(reference) => {
                        pending_reply::start_model_change(app, op_tx, pending_tx, reference).await;
                    }
                    Err(error) => command_output(
                        app,
                        "model",
                        Some(arg),
                        CommandResultTone::Error,
                        error.to_string(),
                    ),
                }
            }
        }
        BuiltinHandler::Permissions => permissions::permissions(app, op_tx, arg).await,
        BuiltinHandler::Retry => session::retry(app, op_tx).await,
        BuiltinHandler::Session => session::session(app, op_tx, pending_tx, arg).await,
        BuiltinHandler::Status => status::status(app, op_tx).await,
        BuiltinHandler::Tavily => info::tavily(app),
        BuiltinHandler::Telemetry => info::telemetry(app),
        BuiltinHandler::Thinking => permissions::thinking(app, op_tx, arg).await,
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
        SlashOutcome::SysMsg(text) => command_output(
            app,
            verb.trim_start_matches('/'),
            None,
            CommandResultTone::Info,
            text,
        ),
        SlashOutcome::Chat(text) => {
            app.start_stream();
            let session_id = app.session_for_turn().await;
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
                command_output(
                    app,
                    verb.trim_start_matches('/'),
                    None,
                    CommandResultTone::Error,
                    "Command could not start a turn because the agent is unavailable.",
                );
            }
        }
        SlashOutcome::Unhandled => command_output(
            app,
            verb.trim_start_matches('/'),
            None,
            CommandResultTone::Error,
            format!("Capability did not handle {verb}. Type /help to see available commands."),
        ),
    }
}
