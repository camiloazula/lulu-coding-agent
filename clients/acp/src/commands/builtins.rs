use std::sync::Arc;

use agent::commands::Builtin;
use agent::present::{self};

use super::super::{
    format_capabilities, format_command_help, format_logger, format_providers, format_telemetry,
    merge_command_lists, oneshot, AcpState, AgentOp, Result, SlashOutcome, StopReason,
};
use super::capability_commands::{
    plugins_command, sandbox_command, security_command, skills_command, websearch_command,
};
use super::choice_commands::{
    effort_command, mode_command, model_command, profile_command, settings_table, thinking_command,
};
use super::session_commands::{archive_command, resume_reply};
use super::{Answering, CommandReply, FollowUp};
use crate::prompts::Running;

/// Execute an advertised slash command headlessly (via `AgentOp::Slash`)
/// and stream its text back as agent output. Ends the turn. A builtin ACP
/// answers itself is a function that makes its [`CommandReply`], which is
/// sent here: its text, then what follows it, in its order.
pub(crate) async fn run_command(
    answering: &Answering<'_>,
    verb: String,
    arg: String,
) -> Result<StopReason> {
    let state = answering.state;
    let session_id = answering.session_id;
    let builtin = Builtin::for_verb(&verb);
    let conversation = state.conversation_for(session_id);
    let reply = match builtin {
        // An editor has no lulu keys: `/keys` (and its alias `/help`)
        // lists the commands.
        Some(Builtin::Keys) => CommandReply::said(command_help(state)),
        Some(Builtin::Aside) => {
            // A `session/cancel` drops the aside: no text, `Cancelled`.
            let Some(text) = aside_command(state, answering.running, &conversation, &arg).await
            else {
                return Ok(StopReason::Cancelled);
            };
            CommandReply::said(text)
        }
        // `/skills new`, `remove`, `trust`, `untrust`, `on` and `off`
        // are answered here, as the TUI does; `/skills` and `/skills
        // <text>` go on to the agent (its list and reload).
        Some(Builtin::Skills)
            if !matches!(
                capability_skills::ops::parse(&arg),
                capability_skills::ops::Command::Open(_)
            ) =>
        {
            CommandReply::said(skills_command(answering, &conversation, &arg).await?)
                .followed_by(&[FollowUp::Commands])
        }
        // The same for `/plugins reload`, `on`, `off`, `trust`, `untrust`
        // and `remove`; `/plugins` and `/plugins <text>` list the rows the
        // sheets draw (`capability_plugins::sheet`). A plugin added or
        // removed adds or drops the keys its servers are owed among the
        // config options, and its skills come and go with it.
        Some(Builtin::Plugins) => {
            CommandReply::said(plugins_command(answering, &conversation, &arg).await?)
                .followed_by(&[FollowUp::ServerKeys, FollowUp::Options, FollowUp::Commands])
        }
        Some(Builtin::Websearch) => {
            CommandReply::said(websearch_command(state, session_id, &conversation, &arg).await)
        }
        Some(Builtin::Sandbox) => {
            CommandReply::said(sandbox_command(state, session_id, &conversation, &arg).await)
        }
        Some(Builtin::Security) => {
            CommandReply::said(security_command(state, session_id, &conversation, &arg).await)
        }
        Some(Builtin::Settings) => CommandReply::said(settings_table(state, &conversation)),
        Some(Builtin::Profile) => profile_command(state, &conversation, &arg).await,
        Some(Builtin::Retry) => {
            // A turn like any other, over the thread's last question.
            return state
                .run_agent_turn(
                    answering.running,
                    session_id,
                    answering.cx,
                    AgentOp::Retry {
                        session_id: conversation,
                    },
                )
                .await;
        }
        Some(Builtin::Mode) => mode_command(state, &conversation, &arg).await,
        Some(Builtin::Effort) => effort_command(state, &conversation, &arg).await,
        Some(Builtin::Thinking) => thinking_command(state, &conversation, &arg).await,
        Some(Builtin::Title) => title_command(state, &conversation, &arg).await,
        Some(Builtin::Archive) => archive_command(state, &conversation).await,
        Some(Builtin::Resume) => resume_reply(answering, &arg).await?,
        _ => match run_local_command(state, builtin, &arg).await {
            Some(text) => CommandReply::said(text),
            None => return run_agent_command(answering, builtin, verb, arg, conversation).await,
        },
    };
    answering.send(reply, &conversation).await?;
    Ok(StopReason::EndTurn)
}

/// A command the agent answers (`AgentOp::Slash`): its text, a chat turn
/// it asks for, or that it was not handled.
async fn run_agent_command(
    answering: &Answering<'_>,
    builtin: Option<Builtin>,
    verb: String,
    arg: String,
    conversation: String,
) -> Result<StopReason> {
    let (state, cx, session_id) = (answering.state, answering.cx, answering.session_id);
    let running = answering.running;
    // Every agent op names the thread's conversation. The agent's
    // `/clear` deletes what is saved under it and runs that session's
    // boundary, so a cleared thread keeps its id, its next turn starts
    // empty, and its mode is back at the configured default.
    let clear = builtin == Some(Builtin::Clear);
    let order = clear.then(|| state.session_settings.order(&conversation));
    let order_guard = match order {
        Some(order) => Some(order.lock_owned().await),
        None => None,
    };
    let (tx, rx) = oneshot::channel();
    // The room on the agent's queue first, then the op as the first step
    // (see `run_agent_turn`): a cancel that came in before it ends the
    // prompt here, before a compaction runs or a conversation is cleared.
    let Ok(room) = state.op_tx.reserve().await else {
        return state.agent_gone_turn(cx, session_id);
    };
    let slash = AgentOp::Slash {
        session_id: conversation.clone(),
        verb: verb.clone(),
        arg: arg.clone(),
        reply: tx,
    };
    if running.begin_step(|_| room.send(slash)).is_none() {
        return Ok(StopReason::Cancelled);
    }
    let outcome = match rx.await {
        Ok(Ok(outcome)) => outcome,
        Ok(Err(error)) => {
            answering.say(command_failure(error.to_string()))?;
            return Ok(StopReason::EndTurn);
        }
        Err(_) => return state.agent_gone_turn(cx, session_id),
    };
    if clear {
        state.session_settings.boundary(&conversation);
        drop(order_guard);
        answering.announce_mode(&conversation)?;
    }
    // A reload finds new skills; a clear returns the thread to the
    // configured profile's.
    if builtin == Some(Builtin::Skills) || clear {
        let commands = state.refresh_commands(&conversation).await;
        answering.advertise(commands)?;
    }
    match outcome {
        SlashOutcome::SysMsg(text) => {
            answering.say(text)?;
            Ok(StopReason::EndTurn)
        }
        SlashOutcome::Chat(text) => {
            state
                .run_agent_chat(running, session_id, cx, text, Vec::new())
                .await
        }
        SlashOutcome::Unhandled => {
            answering.say(command_failure(format!("Command /{verb} was not handled.")))?;
            Ok(StopReason::EndTurn)
        }
    }
}

/// `/title [title]`: the words and the outcome are the SDK's; the thread's
/// conversation is the session named.
async fn title_command(state: &AcpState, conversation: &str, arg: &str) -> CommandReply {
    let text = match agent::title::set(state.memory.as_ref(), Some(conversation), arg).await {
        Ok(said) => said,
        Err(why) => command_failure(why.to_string()),
    };
    CommandReply::said(text)
}

fn command_help(state: &AcpState) -> String {
    let commands = state
        .commands
        .known
        .lock()
        .map_or_else(|_| merge_command_lists(Vec::new()), |cmds| cmds.clone());
    format_command_help(&commands)
}

/// The builtins ACP answers itself with text: the settings it can only
/// show (a sheet in the TUI), and `/model`.
async fn run_local_command(
    state: &AcpState,
    builtin: Option<Builtin>,
    arg: &str,
) -> Option<String> {
    match builtin? {
        Builtin::Capabilities => Some(format_capabilities(&state.current_config(), &state.registry)),
        Builtin::Copy => Some(
            "Copy is handled by the editor in ACP. Select response text and use the editor copy command."
                .to_string(),
        ),
        Builtin::Exit => Some(
            "ACP sessions are owned by the editor. Close the chat/session from the editor UI, or stop the lulu ACP process."
                .to_string(),
        ),
        Builtin::Logger => Some(format_logger(&state.current_config())),
        Builtin::Mcp => Some(
            "ACP uses the MCP capability when configured. Use the TUI MCP panel to add, reload, or inspect servers."
                .to_string(),
        ),
        Builtin::Model => Some(model_command(state, arg).await),
        Builtin::Provider => Some(format_providers(&state.current_config())),
        Builtin::Telemetry => Some(format_telemetry(&state.current_config())),
        _ => None,
    }
}

/// `/aside <question>` (§9.17): the side agent's answer, after the
/// TUI's notice (`→ Aside · <question>`), as one message; a failure in
/// the problem shape without keys. The side agent is a second,
/// tool-less agent on the stateless path (`agent::aside`) over the
/// thread's saved conversation: it never enters the session's op queue
/// and records nothing. `None` when the editor cancelled the prompt
/// first (`session/cancel`): the answer is dropped, as the TUI's `esc`
/// drops the card.
pub(crate) async fn aside_command(
    state: &AcpState,
    running: &Running,
    conversation: &str,
    question: &str,
) -> Option<String> {
    let question = question.trim();
    if question.is_empty() {
        return Some(command_failure(present::ASIDE_NEEDS_QUESTION));
    }
    let mut cancelled = running.begin_step(|_| state.queue.cancel_watch())?;
    let side = agent::aside::builder(&state.current_config(), capability_sanitizer::register());
    let ask = agent::aside::ask(
        side,
        state.current_model(),
        Arc::clone(&state.memory),
        conversation,
        question,
    );
    let answer = tokio::select! {
        answer = ask => answer,
        () = &mut cancelled => return None,
    };
    Some(match answer {
        Ok(answer) => format!(
            "{}\n\n{answer}",
            present::notice(&present::aside_notice(question))
        ),
        Err(reason) => command_failure(reason.to_string()),
    })
}

/// A command's error in the problem shape without keys (§9.9): `✗` and
/// its words.
pub(super) fn command_failure(message: impl Into<String>) -> String {
    let message = message.into();
    format!("{} {message}", present::glyph::FAILED)
}
