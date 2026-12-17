use std::sync::Arc;

use agent::commands::plan;
use agent::commands::Builtin;
use agent::present::{self, SessionSetting};

use super::super::{
    current_model_label, format_capabilities, format_command_help, format_logger,
    format_profiles_markdown, format_providers, format_telemetry, format_web_search,
    markdown_table, merge_command_lists, oneshot, AcpState, AgentOp, Content, ContentBlock, Mode,
    PermissionOption, PermissionOptionKind, RequestPermissionOutcome, RequestPermissionRequest,
    Result, SessionId, SessionUpdate, SlashOutcome, StopReason, TextContent, ToolCallContent,
    ToolCallStatus, ToolCallUpdate, ToolCallUpdateFields, ToolKind,
};
use super::{Answering, CommandReply, FollowUp};
use crate::prompts::Running;
use crate::settings::{EffortRefusal, ThinkingRefusal};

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

/// `/resume`: the table, a load, or a delete the editor confirms first
/// (§9.11). A thread that moved runs in a conversation at the configured
/// default now: a loaded one, or a fresh one after a delete; its commands
/// follow the configured profile.
async fn resume_reply(answering: &Answering<'_>, arg: &str) -> Result<CommandReply> {
    let state = answering.state;
    let (text, reset) = match resume_command(state, arg).await {
        Resume::Done(text, reset) => (text, reset),
        // Every destructive action asks (§9.11).
        Resume::ConfirmDelete(id) => {
            if confirm_delete(answering, &id).await? {
                // Where it ran, read before it is gone.
                let ran_in = state
                    .memory
                    .session_meta(&id)
                    .await
                    .map(|meta| std::path::PathBuf::from(meta.cwd));
                let (mut text, reset, deleted) = delete_session(state, &id).await;
                if let (true, Some(ran_in)) = (deleted, ran_in) {
                    if let Some(said) = leave_worktree(answering, &id, &ran_in).await {
                        text = format!("{text}\n\n{said}");
                    }
                }
                (text, reset)
            } else {
                (String::new(), false)
            }
        }
    };
    let reply = CommandReply {
        text: (!text.is_empty()).then_some(text),
        then: Vec::new(),
    };
    Ok(if reset {
        reply.followed_by(MOVED)
    } else {
        reply
    })
}

/// What follows a command that moved the thread to another conversation:
/// the new one's mode, then its commands.
const MOVED: &[FollowUp] = &[FollowUp::Moved, FollowUp::Mode, FollowUp::Commands];

/// `/profile [profile]` for the thread whose conversation is
/// `conversation`: list the profiles with its current one, or switch it
/// (the next model request reads the new profile's instruction files and
/// skills, mid-turn included) and save it as the configured default, as
/// the TUI's does. A change is followed by the thread's commands and
/// options.
pub(crate) async fn profile_command(
    state: &AcpState,
    conversation: &str,
    arg: &str,
) -> CommandReply {
    let current = state.session_profile(conversation);
    let words: Vec<&str> = arg.split_whitespace().collect();
    let profile = match words.as_slice() {
        [] => return CommandReply::said(format_profiles_markdown(current)),
        [word] => agent::config::Profile::parse(word),
        _ => None,
    };
    let Some(profile) = profile else {
        return CommandReply::said(command_failure(format!(
            "{}\n\n{}",
            present::unknown_setting(
                SessionSetting::Profile,
                &words.join(" "),
                None,
                &agent::config::Profile::ALL
                    .iter()
                    .map(|profile| profile.as_str())
                    .collect::<Vec<_>>(),
            ),
            format_profiles_markdown(current)
        )));
    };
    if let Err(error) = state.apply_profile(conversation, profile).await {
        return CommandReply::said(command_failure(format!("Profile unchanged: {error}")));
    }
    let notice = present::saved_as_default(SessionSetting::Profile, profile.as_str(), None);
    // What the profile reads, as the TUI's notice says it.
    CommandReply::said(format!("{notice}; {}", present::profile_reads(profile)))
        .followed_by(&[FollowUp::Commands, FollowUp::Options])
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

/// `/settings`: the thread's settings as the `/status` table shows
/// facts, a row each: the model, the permission mode, the effort and
/// the profile, then the model's engine and limits in the words `/model`
/// and `/status` use (`present::model_fact_rows`).
fn settings_table(state: &AcpState, conversation: &str) -> String {
    let mut table = settings_rows_table(state, conversation);
    if let Some(model) = state.current_model() {
        let facts = agent::model_facts::ModelFacts::for_model(&model, &state.current_config());
        let rows: Vec<Vec<String>> = present::model_fact_rows(&facts)
            .into_iter()
            .map(|row| vec![row.field, row.value])
            .collect();
        table.push_str("\n\n");
        table.push_str(&markdown_table(&["Field", "Value"], &rows));
    }
    table
}

fn settings_rows_table(state: &AcpState, conversation: &str) -> String {
    let mut rows = vec![
        vec![
            "Model".to_string(),
            current_model_label(state.current_model()),
        ],
        vec![
            SessionSetting::Mode.label().to_string(),
            state.session_mode(conversation).as_str().to_string(),
        ],
    ];
    // Thinking and effort in the words every frontend shows them in.
    if let Some(words) = state.reasoning_words(conversation) {
        rows.push(vec!["Reasoning".to_string(), words]);
    }
    rows.push(vec![
        SessionSetting::Profile.label().to_string(),
        state.session_profile(conversation).as_str().to_string(),
    ]);
    markdown_table(&["Setting", "Value"], &rows)
}

pub(crate) async fn model_command(state: &AcpState, arg: &str) -> String {
    let requested = arg.trim();
    if requested.is_empty() {
        let cfg = state.current_config();
        let models = state.configured_models(&cfg, state.current_model().as_ref());
        let mut lines = vec![
            markdown_table(
                &["Field", "Value"],
                &[vec![
                    "active".to_string(),
                    current_model_label(state.current_model()),
                ]],
            ),
            String::new(),
            "## Configured Models".to_string(),
            String::new(),
        ];
        if models.is_empty() {
            lines.push("No models configured.".to_string());
        } else {
            // Grouped under the provider's name, as the TUI's Model tab
            // is; each model is the `provider:id` string `/model` takes.
            let mut group: Option<&agent::ProviderName> = None;
            for model in &models {
                if group != Some(&model.provider) {
                    group = Some(&model.provider);
                    if lines.last().is_some_and(|line| line.starts_with('-')) {
                        lines.push(String::new());
                    }
                    lines.push(format!("### {}", model.provider));
                    lines.push(String::new());
                }
                lines.push(format!("- `{model}`"));
            }
        }
        lines.extend([
            String::new(),
            "Use `/model provider:model` or the ACP model selector to switch models.".to_string(),
        ]);
        return lines.join("\n");
    }

    // Slash-command text is another string boundary: parse once, here.
    let reference = match requested.parse::<agent::ModelRef>() {
        Ok(reference) => reference,
        Err(error) => return command_failure(error.to_string()),
    };
    match state.switch_model(reference).await {
        Ok(resolved) => format!("Model set to `{resolved}`."),
        Err(error) => command_failure(format!("Model switch failed: {error}.")),
    }
}

/// `/mode [mode]` (alias `/permissions`) for the thread whose
/// conversation is `conversation`: show its mode, or switch it and save it
/// as the configured default, as the TUI's does. A change is followed by
/// the mode.
pub(crate) async fn mode_command(state: &AcpState, conversation: &str, arg: &str) -> CommandReply {
    let current = state.session_mode(conversation);
    let words: Vec<&str> = arg.split_whitespace().collect();
    let mode = match words.as_slice() {
        [] => {
            return CommandReply::said(format!(
                "{}\n\nUse `/mode manual|auto|bypass` or the ACP mode selector to change it.",
                markdown_table(
                    &["Field", "Value"],
                    &[vec!["mode".to_string(), current.as_str().to_string()]]
                )
            ));
        }
        [word] => Mode::parse(word),
        _ => None,
    };
    let Some(mode) = mode else {
        return CommandReply::said(command_failure({
            let names: Vec<&str> = Mode::ALL.iter().map(|mode| mode.as_str()).collect();
            present::unknown_setting(SessionSetting::Mode, &words.join(" "), None, &names)
        }));
    };
    if let Err(error) = state.apply_permission_mode(conversation, mode).await {
        return CommandReply::said(command_failure(format!(
            "Permission mode unchanged: {error}"
        )));
    }
    CommandReply::said(present::saved_as_default(
        SessionSetting::Mode,
        mode.as_str(),
        None,
    ))
    .followed_by(&[FollowUp::Mode])
}

/// `/resume` (aliases `/session`, `/sessions`): `list` (or nothing),
/// `load <id>` (or the id alone, as the TUI's `/resume <id>`), or
/// `delete <id>`, which asks first: the caller confirms, then
/// [`Self::delete_session`]. A finished command's text says whether the
/// active thread now runs in a conversation reset to the configured
/// defaults (a load), so the caller can tell the editor its mode.
pub(crate) async fn resume_command(state: &AcpState, arg: &str) -> Resume {
    // What `/resume` takes is read once for every frontend; the table is
    // ACP's own, so the picker's limit is not used.
    match plan::resume(arg) {
        // Archived sessions are left out; `--archived` lists those alone.
        plan::Resume::Pick { .. } => session_list(state, false).await,
        plan::Resume::PickArchived { .. } => session_list(state, true).await,
        plan::Resume::Load(id) => load_session(state, &id).await,
        plan::Resume::Delete(id) => Resume::ConfirmDelete(id),
        plan::Resume::Usage(words) => Resume::Done(command_failure(words), false),
    }
}

/// The table `/resume list` answers with: the saved sessions, the pinned
/// ones first and marked `pinned`, or with `archived` the archived ones
/// alone, each marked `archived`. The `State` column appears when a row
/// has a mark.
async fn session_list(state: &AcpState, archived: bool) -> Resume {
    let sessions = if archived {
        agent::sessions::listed(state.memory.as_ref(), 20, true).await
    } else {
        agent::sessions::pinned_first(state.memory.as_ref(), 20).await
    };
    if sessions.is_empty() {
        let none = if archived {
            "No archived sessions found."
        } else {
            "No saved sessions found."
        };
        return Resume::Done(none.to_string(), false);
    }
    let marked = archived || sessions.iter().any(|session| session.pinned.is_some());
    let rows = sessions
        .into_iter()
        .map(|session| {
            let state = if session.archived {
                "archived"
            } else if session.pinned.is_some() {
                "pinned"
            } else {
                ""
            };
            vec![
                session.id,
                session.turns.to_string(),
                session.timestamp,
                session.model,
                state.to_string(),
            ]
        })
        .collect::<Vec<_>>();
    let (headers, rows): (&[&str], _) = if marked {
        (&["Session", "Turns", "Saved", "Model", "State"], rows)
    } else {
        (
            &["Session", "Turns", "Saved", "Model"],
            rows.into_iter().map(|row| row[..4].to_vec()).collect(),
        )
    };
    Resume::Done(markdown_table(headers, &rows), false)
}

/// `/archive`: put the thread's conversation away and continue the thread
/// in a new one (the thread keeps its id, as after `/clear`; the archived
/// conversation is kept, so the next prompt does not write over it).
/// A thread that moved is followed by its new conversation's mode and
/// commands.
pub(crate) async fn archive_command(state: &AcpState, conversation: &str) -> CommandReply {
    // `/archive` is itself a prompt and holds the lock every turn takes,
    // so no turn runs in the conversation.
    let archived =
        agent::sessions::archive_current(state.memory.as_ref(), Some(conversation), false).await;
    match archived {
        agent::sessions::SessionChange::Archived(said) => {
            let (text, moved) = move_thread_on(state, conversation, &said).await;
            let reply = CommandReply::said(text);
            if moved {
                reply.followed_by(MOVED)
            } else {
                reply
            }
        }
        agent::sessions::SessionChange::Failed(said) => CommandReply::said(command_failure(said)),
        other => CommandReply::said(other.words().to_string()),
    }
}

/// Point the active thread at the saved session `id`; an archived one is
/// restored by it.
async fn load_session(state: &AcpState, id: &str) -> Resume {
    match state.load_agent_session(id).await {
        Ok(restored) => {
            // The load resets the conversation it opens, not the one the
            // thread leaves: its state would
            // stay for the agent's life, so its boundary runs now. No
            // turn runs in it: `/session` is itself a prompt and holds the
            // lock every turn takes.
            if let Some(left) = state.switch_conversation(id) {
                if let Err(error) = state.reset_agent_session(&left).await {
                    tracing::warn!(%error, session = %left, "could not end the conversation left");
                }
            }
            let mut loaded = format!("Session loaded: `{id}`. {}", present::SAVED_KEEPS);
            if let Some(restored) = restored {
                loaded.push_str("\n\n");
                loaded.push_str(&restored);
            }
            Resume::Done(loaded, true)
        }
        Err(error) => Resume::Done(
            command_failure(format!("Session load failed: {error}")),
            false,
        ),
    }
}

/// Ask the editor before deleting session `id`, as the TUI's
/// confirmation does (§9.11, `⊘ Delete session 3fa2c1?`): a permission
/// request with `Delete` and `Keep`. Only `Delete` deletes; `Keep`, a
/// cancel or any other answer keeps it.
async fn confirm_delete(answering: &Answering<'_>, id: &str) -> Result<bool> {
    ask_to_delete(
        answering,
        format!("{}?", present::delete_session(id)),
        None,
        "Delete",
    )
    .await
}

/// `/skills <form>` for thread `session_id`, whose conversation is
/// `conversation`: what each form does and says is the skills
/// capability's (`capability_skills::ops::run`), as in the TUI and the
/// app. The skills are the ones the thread's profile finds in the
/// agent's own workspace folders; a change is saved to the config and the
/// agent rebuilt from it (`save_default`), so its skills, index and
/// commands follow. A removal asks the editor first, and removes the skill
/// the question named, by its folder.
/// `/sandbox` (`agent::commands::sandbox`): an editor has no Settings
/// sheet, so the bare command says the sandbox's state; a switch is saved
/// as the default, which every session's next command runs under.
/// `/websearch [name]`: the choices as a table, or choose the one web
/// search uses from the next turn by its name (`lulu-tavily`),
/// through the agent's one flow
/// (`agent::capability_rows::apply_web_search_choice`, the TUI's `enter`):
/// saved to the config as the default and the agent rebuilt from it.
pub(crate) async fn websearch_command(
    state: &AcpState,
    session_id: &SessionId,
    conversation: &str,
    arg: &str,
) -> String {
    use agent::capability_rows::{apply_web_search_choice, web_search_ask, WebSearchAsk};
    let folders = state.skills_folders(session_id);
    match web_search_ask(&state.current_config(), &state.registry, &folders, arg) {
        WebSearchAsk::Open => format_web_search(&state.current_config(), &state.registry, &folders),
        WebSearchAsk::Choose { id, said } => {
            let registry = Arc::clone(&state.registry);
            state
                .save_default(conversation, |cfg| {
                    apply_web_search_choice(cfg, &registry, &folders, &id);
                })
                .await;
            said
        }
        WebSearchAsk::Say(words) => words,
        WebSearchAsk::Error(words) => command_failure(words),
    }
}

/// The Security page as Markdown: what an editor, which has no tabs,
/// shows for `/security` and the bare `/sandbox`. The permission mode is
/// the thread's own.
fn security_report(state: &AcpState, session_id: &SessionId, conversation: &str) -> String {
    use agent::commands::security;
    let config = state.current_config();
    let folders = state.skills_folders(session_id);
    let permission = capability_permission::facts(state.session_mode(conversation));
    security::page(&security::Place {
        cfg: &config,
        registry: Some(&state.registry),
        permission: &permission,
        workspace_dirs: &folders,
    })
    .to_markdown()
}

/// `/security`: the page, or `keys keyring|env`, which saves where provider
/// keys are kept in the user's own config (it applies at the next start, so
/// nothing is rebuilt).
async fn security_command(
    state: &AcpState,
    session_id: &SessionId,
    conversation: &str,
    arg: &str,
) -> String {
    use agent::commands::security::{self, SecurityAsk};
    match security::parse(arg) {
        SecurityAsk::Open => security_report(state, session_id, conversation),
        SecurityAsk::SetKeyStore { store, said } => {
            match state.save_key_store(conversation, store).await {
                Ok(()) => said,
                Err(error) => command_failure(format!(
                    "Could not save where provider keys are kept: {error}. Nothing was changed."
                )),
            }
        }
        SecurityAsk::Error(words) => command_failure(words),
    }
}

async fn sandbox_command(
    state: &AcpState,
    session_id: &SessionId,
    conversation: &str,
    arg: &str,
) -> String {
    use agent::commands::sandbox::{self, SandboxAsk};
    match sandbox::parse(arg, &state.current_config()) {
        SandboxAsk::Open => format!(
            "{}\n{}",
            security_report(state, session_id, conversation),
            sandbox::USAGE
        ),
        SandboxAsk::Set { key, on, said } => {
            state
                .save_default(conversation, |cfg| sandbox::apply(cfg, key, on))
                .await;
            said
        }
        SandboxAsk::Say(words) => words,
        SandboxAsk::Error(words) => command_failure(words),
    }
}

async fn skills_command(
    answering: &Answering<'_>,
    conversation: &str,
    arg: &str,
) -> Result<String> {
    let (state, session_id) = (answering.state, answering.session_id);
    use capability_skills::ops::{self, Command, Place, SkillFormNext};

    let workspace_dirs = state.skills_folders(session_id);
    let config = state.current_config();
    let profile = state.session_profile(conversation);
    let plugin_roots = capability_plugins::session_skill_roots(&config, &workspace_dirs);
    let place = Place {
        config: &config,
        profile,
        workspace_dirs: &workspace_dirs,
        plugin_roots: &plugin_roots,
    };
    let step = match ops::parse(arg) {
        // The sheet is the TUI's and the app's; an editor has none.
        Command::Open(_) => SkillFormNext::Refuse(ops::USAGE.to_string()),
        command => ops::run(command, &place),
    };
    let step = match step {
        SkillFormNext::Ask(removal) => {
            if !ask_to_delete(answering, removal.question.clone(), None, "Remove").await? {
                return Ok(format!("Kept skill {}.", removal.name));
            }
            let config = state.current_config();
            let plugin_roots = capability_plugins::session_skill_roots(&config, &workspace_dirs);
            removal.confirm(&Place {
                config: &config,
                profile,
                workspace_dirs: &workspace_dirs,
                plugin_roots: &plugin_roots,
            })
        }
        step => step,
    };
    Ok(match step {
        SkillFormNext::Save(saved) => {
            state
                .save_default(conversation, |cfg| {
                    for change in &saved.changes {
                        change.apply(cfg);
                    }
                })
                .await;
            saved.words
        }
        SkillFormNext::Refuse(words) => command_failure(words),
        SkillFormNext::Open(_) | SkillFormNext::Ask(_) => command_failure(ops::USAGE.to_string()),
    })
}

/// `/plugins <form>` for thread `session_id`, whose conversation is
/// `conversation`: what each form does and says is the plugins
/// capability's (`capability_plugins::ops::run`), as in the TUI and the
/// app. A change is saved to the config and the agent rebuilt from it
/// (`save_default`), so the plugin's hooks, skills and servers follow. A
/// removal asks the editor first, and removes the plugin the question
/// named, by its folder.
async fn plugins_command(
    answering: &Answering<'_>,
    conversation: &str,
    arg: &str,
) -> Result<String> {
    let (state, session_id) = (answering.state, answering.session_id);
    use capability_plugins::ops::{self, Command, Place, PluginFormNext};

    let workspace_dirs = state.skills_folders(session_id);
    let profile = state.session_profile(conversation);
    let config = state.current_config();
    let step = match ops::parse(arg) {
        // The list is the rows every sheet draws, as text.
        // Each plugin also lists the keys its servers are owed, in the
        // words `/status` prints: a missing one is said under it.
        Command::Open(text) => {
            let mut entries = capability_plugins::sheet::entries(&config, &workspace_dirs);
            state.add_plugin_key_notes(&mut entries).await;
            return Ok(capability_plugins::sheet::listing(&entries, &text));
        }
        command => ops::run(
            command,
            &Place {
                config: &config,
                profile,
                workspace_dirs: &workspace_dirs,
                skill_names: Some(capability_skills::skill_names),
            },
        ),
    };
    let step = match step {
        PluginFormNext::Ask(removal) => {
            if !ask_to_delete(answering, removal.question.clone(), None, "Remove").await? {
                return Ok(format!("Kept plugin {}.", removal.name));
            }
            let config = state.current_config();
            removal.confirm(&Place {
                config: &config,
                profile,
                workspace_dirs: &workspace_dirs,
                skill_names: Some(capability_skills::skill_names),
            })
        }
        step => step,
    };
    Ok(match step {
        PluginFormNext::Save(saved) => {
            state
                .save_default(conversation, |cfg| {
                    for change in &saved.changes {
                        change.apply(cfg);
                    }
                })
                .await;
            saved.words
        }
        PluginFormNext::Refuse(words) => command_failure(words),
        PluginFormNext::Open(_) | PluginFormNext::Ask(_) => command_failure(ops::USAGE.to_string()),
    })
}

/// Ask the editor `question` before something is deleted: a permission
/// request with `yes` and `Keep`, and `detail` (what would be lost) as the
/// question's content when there is some. Only `yes` goes ahead; `Keep`, a
/// cancel or any other answer keeps it.
async fn ask_to_delete(
    answering: &Answering<'_>,
    question: String,
    detail: Option<String>,
    yes: &str,
) -> Result<bool> {
    let (state, cx, session_id) = (answering.state, answering.cx, answering.session_id);
    let call_id = state.next_tool_call_id("delete");
    let mut fields = ToolCallUpdateFields::new()
        .title(question)
        .kind(ToolKind::Delete)
        .status(ToolCallStatus::Pending);
    if let Some(detail) = detail {
        fields = fields.content(vec![ToolCallContent::Content(Content::new(
            ContentBlock::Text(TextContent::new(detail)),
        ))]);
    }
    let question = ToolCallUpdate::new(call_id.clone(), fields);
    let options = vec![
        PermissionOption::new(DELETE, yes.to_string(), PermissionOptionKind::AllowOnce),
        PermissionOption::new(KEEP, "Keep", PermissionOptionKind::RejectOnce),
    ];
    let answer = cx
        .send_request(RequestPermissionRequest::new(
            session_id.clone(),
            question,
            options,
        ))
        .block_task()
        .await;
    let answer = match answer {
        Ok(answer) => answer,
        Err(error) => {
            // The editor failed the question: its entry must not stay
            // pending either. Best effort; the error is what is returned.
            let _ = state.chunk(
                cx,
                session_id,
                SessionUpdate::ToolCallUpdate(ToolCallUpdate::new(
                    call_id,
                    ToolCallUpdateFields::new().status(ToolCallStatus::Failed),
                )),
            );
            return Err(error);
        }
    };
    let delete = matches!(
        answer.outcome,
        RequestPermissionOutcome::Selected(choice) if choice.option_id.0.as_ref() == DELETE
    );
    // Settle the question's call, so the editor's entry does not stay
    // pending: done on `Delete`, failed on `Keep` or a cancel, as a
    // denied call is.
    let status = if delete {
        ToolCallStatus::Completed
    } else {
        ToolCallStatus::Failed
    };
    state.chunk(
        cx,
        session_id,
        SessionUpdate::ToolCallUpdate(ToolCallUpdate::new(
            call_id,
            ToolCallUpdateFields::new().status(status),
        )),
    )?;
    Ok(delete)
}

/// Delete session `id`, confirmed. Returns the text, whether the
/// active thread moved to a fresh conversation (it was the one
/// deleted), and whether the session was deleted at all.
pub(crate) async fn delete_session(state: &AcpState, id: &str) -> (String, bool, bool) {
    match state.memory.delete_session(id).await {
        Ok(true) if id == state.active_conversation() => {
            let (text, moved) = replace_active_conversation(state, id).await;
            (text, moved, true)
        }
        Ok(true) => (format!("Session deleted: `{id}`."), false, true),
        Ok(false) => (
            command_failure(format!("Session not found: `{id}`.")),
            false,
            false,
        ),
        // Another lulu process writes it: left alone, and said so.
        Err(agent::capabilities_core::MemoryError::Busy(_)) => (
            command_failure(present::session_open_elsewhere().to_string()),
            false,
            false,
        ),
        Err(error) => (
            command_failure(format!("Session delete failed: {error}")),
            false,
            false,
        ),
    }
}

/// A deleted session `id` ran in `ran_in`: when that is a worktree of its
/// own, leave it by the rule every frontend shares (`agent::worktree`).
/// Returns what is to be said, when something is. A clean worktree is
/// removed without a word; one with files not committed asks the editor
/// (the files are the question's content); one this server or another saved
/// session works in stays and says so.
///
/// This server works in a worktree when a folder it holds is in it: the
/// agent's workspace folders and the folder of each thread an editor
/// opened, the active thread's among them (a deleted active session leaves
/// it continuing in a fresh conversation in the same folder).
///
/// The session is deleted already, so a question the editor fails to
/// answer is a `Keep`: the worktree stays and the command goes on.
async fn leave_worktree(
    answering: &Answering<'_>,
    id: &str,
    ran_in: &std::path::Path,
) -> Option<String> {
    let state = answering.state;
    use agent::worktree::{discard, leaving, LeaveOutcome, Leaving, Plan, WorktreeRefusal};
    let Leaving {
        workspace,
        name,
        plan,
    } = leaving(state.memory.as_ref(), ran_in, &state.working_folders()).await?;
    let outcome = match plan {
        Plan::Remove | Plan::Gone => {
            tokio::task::spawn_blocking(move || discard(&workspace, &name, false, false)).await
        }
        Plan::Ask(changes) => {
            let asked = ask_to_delete(
                answering,
                present::worktree_delete_question(id),
                Some(present::worktree_uncommitted(&changes)),
                "Remove",
            )
            .await;
            match asked {
                Ok(true) => {}
                Ok(false) => return None,
                Err(error) => {
                    tracing::warn!(%error, "the worktree question failed; the worktree is kept");
                    return None;
                }
            }
            tokio::task::spawn_blocking(move || discard(&workspace, &name, true, true)).await
        }
        Plan::InUse => Ok(LeaveOutcome::InUse),
        Plan::Failed(refusal) => Ok(LeaveOutcome::Failed(refusal)),
    };
    let done = outcome
        .unwrap_or_else(|failed| LeaveOutcome::Failed(WorktreeRefusal::Failed(failed.to_string())));
    match done {
        LeaveOutcome::Failed(_) => done.words().map(command_failure),
        _ => done.words(),
    }
}

/// After the active thread's conversation `deleted` is gone, point the
/// thread at a fresh one: every turn saves under the id it names, so the
/// next prompt would otherwise recreate the deleted session. The agent's
/// session boundary for `deleted` drops the capability state kept under
/// it; other threads keep theirs. Returns the text and whether the
/// thread moved.
///
/// No turn can be running in the deleted conversation here. `/session`
/// is itself a prompt, so it holds the `prompt` lock that serializes
/// every turn, and the agent saves a turn before the terminal event that
/// releases that lock.
async fn replace_active_conversation(state: &AcpState, deleted: &str) -> (String, bool) {
    move_thread_on(state, deleted, &format!("Session deleted: `{deleted}`")).await
}

/// End the active thread's conversation `left` (its session boundary
/// drops the capability state kept under it; other threads keep theirs)
/// and continue the thread in a fresh one, saying `said` and where it
/// went. Returns the text and whether the thread moved. Shared by the
/// delete and the archive, which both leave `left` for good: the next
/// prompt saves under the new id, not over it.
async fn move_thread_on(state: &AcpState, left: &str, said: &str) -> (String, bool) {
    if let Err(error) = state.reset_agent_session(left).await {
        return (
            command_failure(format!("{said}, but the agent is unavailable: {error}")),
            false,
        );
    }
    let cwd = state.active_cwd().unwrap_or_default();
    let fresh = state.mint_conversation_id(&cwd).await;
    let _ = state.switch_conversation(&fresh);
    (
        format!("{said}. This thread continues in a new session: `{fresh}`."),
        true,
    )
}

/// `/thinking [on|off]` for the thread whose conversation is
/// `conversation`: show whether it thinks, or turn thinking on or off (the
/// next model request carries it, mid-turn included; the effort level is
/// kept and applies when thinking is on) and save it as the provider's
/// configured default. Where the engine has no independent thinking
/// switch it says so. A change is followed by the thread's options.
pub(crate) async fn thinking_command(
    state: &AcpState,
    conversation: &str,
    arg: &str,
) -> CommandReply {
    let Some(model) = state.current_model() else {
        return CommandReply::said(command_failure(
            "Assign a model first with /model before turning thinking on or off.",
        ));
    };
    let provider = model.provider;
    let words: Vec<&str> = arg.split_whitespace().collect();
    let current = state.session_thinking(conversation, &provider);
    let requested = match words.as_slice() {
        [] => {
            let Some(current) = current else {
                return CommandReply::said(command_failure(present::THINKING_UNSUPPORTED));
            };
            let text = format!(
                "{}\n\nUse `/thinking on|off` or the ACP thinking selector to change it; the effort level is kept while thinking is off.",
                markdown_table(
                    &["Field", "Value"],
                    &[
                        vec!["current".to_string(), current],
                        vec!["provider".to_string(), provider.as_str().to_string()],
                    ]
                ),
            );
            return CommandReply::said(text);
        }
        [word] => (*word).to_string(),
        _ => words.join(" "),
    };
    match state.apply_thinking(conversation, &requested).await {
        Ok((provider, thinking)) => CommandReply::said(present::saved_as_default(
            SessionSetting::Thinking,
            &thinking,
            Some(provider.as_str()),
        ))
        .followed_by(&[FollowUp::Options]),
        Err(ThinkingRefusal::NoModel) => CommandReply::said(command_failure(
            "Assign a model first with /model before turning thinking on or off.",
        )),
        Err(ThinkingRefusal::Unsupported) => {
            CommandReply::said(command_failure(present::THINKING_UNSUPPORTED))
        }
        Err(ThinkingRefusal::Unknown) => CommandReply::said(command_failure(
            present::unknown_setting(SessionSetting::Thinking, &requested, None, &["on", "off"]),
        )),
        Err(ThinkingRefusal::Agent(error)) => {
            CommandReply::said(command_failure(format!("Thinking unchanged: {error}")))
        }
    }
}

/// `/effort [level]` for the thread whose conversation is
/// `conversation`: show its reasoning effort for the active provider, or
/// switch it (the next model request carries it, mid-turn included) and
/// save it as the provider's configured default, as the TUI's does.
/// A change is followed by the thread's options.
pub(crate) async fn effort_command(
    state: &AcpState,
    conversation: &str,
    arg: &str,
) -> CommandReply {
    let Some(model) = state.current_model() else {
        return CommandReply::said(command_failure(
            "Assign a model first with /model before setting an effort.",
        ));
    };
    // The selection already carries its provider; nothing to parse.
    let provider = model.provider.clone();
    if let Some(reason) = agent::effort_unavailable(&state.current_config(), &model) {
        return CommandReply::said(command_failure(reason.notice()));
    }
    let levels = agent::effort_levels_for(&state.current_config(), &model);
    let words: Vec<&str> = arg.split_whitespace().collect();
    let current = state.shown_effort(conversation, &model);
    let requested = match words.as_slice() {
        [] => {
            let text = format!(
                "{}\n\nAvailable levels: {}\n\nUse `/effort <level>` or the ACP reasoning-effort selector to change it.",
                markdown_table(
                    &["Field", "Value"],
                    &[
                        vec!["current".to_string(), current],
                        vec!["provider".to_string(), provider.as_str().to_string()],
                    ]
                ),
                levels
                    .iter()
                    .map(|level| format!("`{level}`"))
                    .collect::<Vec<_>>()
                    .join(", ")
            );
            return CommandReply::said(text);
        }
        [word] => (*word).to_string(),
        _ => words.join(" "),
    };
    // Validated by `apply_effort` against the provider it holds under the
    // settings lock: a model switch in flight may change it.
    match state.apply_effort(conversation, &requested).await {
        // The provider the agent filed the level under: a model switch in
        // flight may have changed it since `current_model` above.
        Ok((provider, level)) => {
            let text =
                present::saved_as_default(SessionSetting::Effort, &level, Some(provider.as_str()));
            // Stored while thinking is off, and used again when it is on.
            let text = if state.session_thinking(conversation, &provider).as_deref() == Some("off")
            {
                present::applies_when_thinking_is_on(&text)
            } else {
                text
            };
            CommandReply::said(text).followed_by(&[FollowUp::Options])
        }
        Err(EffortRefusal::NoModel) => CommandReply::said(command_failure(
            "Assign a model first with /model before setting an effort.",
        )),
        Err(EffortRefusal::Unavailable(reason)) => {
            CommandReply::said(command_failure(reason.notice()))
        }
        Err(EffortRefusal::Unknown { provider, levels }) => {
            CommandReply::said(command_failure(present::unknown_setting(
                SessionSetting::Effort,
                &requested,
                Some(provider.as_str()),
                &levels,
            )))
        }
        Err(EffortRefusal::Agent(error)) => {
            CommandReply::said(command_failure(format!("Effort unchanged: {error}")))
        }
    }
}

/// What `/resume` came to: done, with its text and whether the thread
/// moved, or a delete to confirm first.
pub(crate) enum Resume {
    Done(String, bool),
    ConfirmDelete(String),
}

/// The delete confirmation's option ids (`docs/design/acp.md` §10).
const DELETE: &str = "delete";
const KEEP: &str = "keep";

/// A command's error in the problem shape without keys (§9.9): `✗` and
/// its words.
fn command_failure(message: impl Into<String>) -> String {
    let message = message.into();
    format!("{} {message}", present::glyph::FAILED)
}
