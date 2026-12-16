//! Slash-command parsing and dispatch.

use agent::capabilities_core::SlashOutcome;
use agent::{AgentOp, Builtin};
use tokio::sync::mpsc;

use crate::app::App;
use crate::events::pending_reply::{self, PendingReplySender};
use crate::panels::SettingsTab;

use super::catalog::{agent_command_for_verb, builtin_for_verb, is_builtin_verb};
use super::feedback::{error_msg, sys_msg};
use super::{
    aside_command, command_parts, compact, context_command, info, permissions, plugins_command,
    profile_command, project, sandbox, session_commands, skills_command, status_command,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SlashAction {
    Continue,
    Quit,
    ClearScreen,
}

pub(crate) async fn run_slash(
    app: &mut App,
    op_tx: &mpsc::Sender<AgentOp>,
    pending_tx: &PendingReplySender,
    line: &str,
) -> SlashAction {
    // `line` is as typed, so a paste can never be the verb (§9.1); the
    // arguments get their pastes back here, and `/aside` alone also keeps
    // what was typed, for its card (§9.17).
    let (verb, typed_arg) = command_parts(line);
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
        dispatch_builtin(command.builtin, app, op_tx, pending_tx, arg, typed_arg).await
    } else {
        error_msg(app, agent::commands::plan::unknown_command(&verb));
        SlashAction::Continue
    }
}

pub(super) async fn run_agent_slash(
    app: &mut App,
    op_tx: &mpsc::Sender<AgentOp>,
    verb: &str,
    arg: &str,
) {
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
        Ok(Err(error)) => error_msg(app, error.to_string()),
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
    builtin: Builtin,
    app: &mut App,
    op_tx: &mpsc::Sender<AgentOp>,
    pending_tx: &PendingReplySender,
    arg: &str,
    typed_arg: &str,
) -> SlashAction {
    match builtin {
        Builtin::Archive => {
            if session_commands::archive(app, op_tx).await {
                return SlashAction::ClearScreen;
            }
        }
        Builtin::Aside => aside_command::aside(app, pending_tx, typed_arg),
        Builtin::Capabilities => info::capabilities(app),
        Builtin::Clear => {
            session_commands::clear(app, op_tx).await;
            return SlashAction::ClearScreen;
        }
        Builtin::Compact => compact::compact(app, op_tx, pending_tx).await,
        Builtin::Context => context_command::context(app, op_tx, pending_tx).await,
        Builtin::Copy => session_commands::copy(app, arg),
        Builtin::Effort => permissions::effort(app, op_tx, arg).await,
        Builtin::Exit => return SlashAction::Quit,
        Builtin::Expand => info::expand(app),
        Builtin::Keys => info::keys(app),
        Builtin::Logger => info::logger(app),
        Builtin::Mcp => info::mcp(app),
        Builtin::Skills => skills_command::skills(app, op_tx, pending_tx, arg).await,
        Builtin::Plugins => plugins_command::plugins(app, op_tx, pending_tx, arg).await,
        Builtin::Sandbox => sandbox::sandbox(app, op_tx, pending_tx, arg).await,
        Builtin::Model => {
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
        Builtin::Mode => permissions::mode(app, op_tx, arg).await,
        Builtin::Profile => profile_command::profile(app, op_tx, arg).await,
        Builtin::Project => project::project(app, arg),
        Builtin::Provider => info::providers(app),
        Builtin::Retry => session_commands::retry(app, op_tx).await,
        Builtin::Resume => session_commands::resume(app, op_tx, pending_tx, arg).await,
        Builtin::Security => info::security(app, arg),
        Builtin::Settings => info::settings(app),
        Builtin::Status => status_command::status(app, op_tx).await,
        Builtin::Telemetry => info::telemetry(app),
        Builtin::Thinking => permissions::thinking(app, op_tx, arg).await,
        Builtin::Title => session_commands::title(app, arg).await,
        Builtin::Websearch => info::websearch(app, op_tx, pending_tx, arg).await,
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
        SlashOutcome::Unhandled => {
            error_msg(app, agent::commands::plan::unhandled_command(verb));
        }
    }
}
