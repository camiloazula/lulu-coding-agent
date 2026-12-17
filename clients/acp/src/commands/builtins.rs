use std::sync::Arc;

use agent::commands::plan;
use agent::commands::Builtin;
use agent::present::{self, SessionSetting};

use super::super::{
    current_model_label, format_capabilities, format_command_help, format_logger,
    format_profiles_markdown, format_providers, format_telemetry, format_web_search,
    markdown_table, merge_command_lists, oneshot, AcpState, AgentOp, Client, ConnectionTo, Content,
    ContentBlock, Mode, PermissionOption, PermissionOptionKind, RequestPermissionOutcome,
    RequestPermissionRequest, Result, SessionId, SessionUpdate, SlashOutcome, StopReason,
    TextContent, ToolCallContent, ToolCallStatus, ToolCallUpdate, ToolCallUpdateFields, ToolKind,
};
use crate::prompts::Running;
use crate::settings::{EffortRefusal, ThinkingRefusal};

impl AcpState {
    /// Execute an advertised slash command headlessly (via `AgentOp::Slash`)
    /// and stream its text back as agent output. Ends the turn.
    #[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
    pub(crate) async fn run_command(
        &self,
        running: &Running,
        session_id: &SessionId,
        cx: &ConnectionTo<Client>,
        verb: String,
        arg: String,
    ) -> Result<StopReason> {
        let builtin = Builtin::for_verb(&verb);
        let conversation = self.conversation_for(session_id);
        match builtin {
            // An editor has no lulu keys: `/keys` (and its alias `/help`)
            // lists the commands.
            Some(Builtin::Keys) => {
                self.emit_agent_text(cx, session_id, self.command_help())?;
                return Ok(StopReason::EndTurn);
            }
            Some(Builtin::Aside) => {
                // A `session/cancel` drops the aside: no text, `Cancelled`.
                let Some(text) = self.aside_command(running, &conversation, &arg).await else {
                    return Ok(StopReason::Cancelled);
                };
                self.emit_agent_text(cx, session_id, text)?;
                return Ok(StopReason::EndTurn);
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
                let text = self
                    .skills_command(cx, session_id, &conversation, &arg)
                    .await?;
                self.emit_agent_text(cx, session_id, text)?;
                let commands = self.refresh_commands(&conversation).await;
                self.advertise_commands(cx, session_id, commands)?;
                return Ok(StopReason::EndTurn);
            }
            // The same for `/plugins reload`, `on`, `off`, `trust`, `untrust`
            // and `remove`; `/plugins` and `/plugins <text>` list the rows the
            // sheets draw (`capability_plugins::sheet`).
            Some(Builtin::Plugins) => {
                let text = self
                    .plugins_command(cx, session_id, &conversation, &arg)
                    .await?;
                self.emit_agent_text(cx, session_id, text)?;
                // A plugin added or removed adds or drops the keys its servers are
                // owed among the config options.
                self.read_server_keys().await;
                self.announce_config_options(cx, session_id, &conversation)?;
                // A plugin's skills come and go with it.
                let commands = self.refresh_commands(&conversation).await;
                self.advertise_commands(cx, session_id, commands)?;
                return Ok(StopReason::EndTurn);
            }
            Some(Builtin::Websearch) => {
                let text = self
                    .websearch_command(session_id, &conversation, &arg)
                    .await;
                self.emit_agent_text(cx, session_id, text)?;
                return Ok(StopReason::EndTurn);
            }
            Some(Builtin::Sandbox) => {
                let text = self.sandbox_command(session_id, &conversation, &arg).await;
                self.emit_agent_text(cx, session_id, text)?;
                return Ok(StopReason::EndTurn);
            }
            Some(Builtin::Security) => {
                let text = self.security_command(session_id, &conversation, &arg).await;
                self.emit_agent_text(cx, session_id, text)?;
                return Ok(StopReason::EndTurn);
            }
            Some(Builtin::Settings) => {
                self.emit_agent_text(cx, session_id, self.settings_table(&conversation))?;
                return Ok(StopReason::EndTurn);
            }
            Some(Builtin::Profile) => {
                let (text, changed) = self.profile_command(&conversation, &arg).await;
                self.emit_agent_text(cx, session_id, text)?;
                if changed {
                    // The thread's skill commands and its profile selector
                    // follow.
                    let commands = self.refresh_commands(&conversation).await;
                    self.advertise_commands(cx, session_id, commands)?;
                    self.announce_config_options(cx, session_id, &conversation)?;
                }
                return Ok(StopReason::EndTurn);
            }
            Some(Builtin::Retry) => {
                // A turn like any other, over the thread's last question.
                return self
                    .run_agent_turn(
                        running,
                        session_id,
                        cx,
                        AgentOp::Retry {
                            session_id: conversation,
                        },
                    )
                    .await;
            }
            Some(Builtin::Mode) => {
                let (text, changed) = self.mode_command(&conversation, &arg).await;
                self.emit_agent_text(cx, session_id, text)?;
                if changed {
                    self.announce_mode(cx, session_id, &conversation)?;
                }
                return Ok(StopReason::EndTurn);
            }
            Some(Builtin::Effort) => {
                let (text, changed) = self.effort_command(&conversation, &arg).await;
                self.emit_agent_text(cx, session_id, text)?;
                if changed {
                    self.announce_config_options(cx, session_id, &conversation)?;
                }
                return Ok(StopReason::EndTurn);
            }
            Some(Builtin::Thinking) => {
                let (text, changed) = self.thinking_command(&conversation, &arg).await;
                self.emit_agent_text(cx, session_id, text)?;
                if changed {
                    self.announce_config_options(cx, session_id, &conversation)?;
                }
                return Ok(StopReason::EndTurn);
            }
            Some(Builtin::Title) => {
                // The words and the outcome are the SDK's; the thread's
                // conversation is the session named.
                let text = match agent::title::set(self.memory.as_ref(), Some(&conversation), &arg)
                    .await
                {
                    Ok(said) => said,
                    Err(why) => command_failure(why.to_string()),
                };
                self.emit_agent_text(cx, session_id, text)?;
                return Ok(StopReason::EndTurn);
            }
            Some(Builtin::Archive) => {
                let (text, reset) = self.archive_command(&conversation).await;
                self.emit_agent_text(cx, session_id, text)?;
                if reset {
                    // The thread runs in a fresh conversation at the
                    // configured default, as after a delete.
                    let conversation = self.conversation_for(session_id);
                    self.announce_mode(cx, session_id, &conversation)?;
                    let commands = self.refresh_commands(&conversation).await;
                    self.advertise_commands(cx, session_id, commands)?;
                }
                return Ok(StopReason::EndTurn);
            }
            Some(Builtin::Resume) => {
                let (text, reset) = match self.resume_command(&arg).await {
                    Resume::Done(text, reset) => (text, reset),
                    // Every destructive action asks (§9.11).
                    Resume::ConfirmDelete(id) => {
                        if self.confirm_delete(cx, session_id, &id).await? {
                            // Where it ran, read before it is gone.
                            let ran_in = self
                                .memory
                                .session_meta(&id)
                                .await
                                .map(|meta| std::path::PathBuf::from(meta.cwd));
                            let (mut text, reset, deleted) = self.delete_session(&id).await;
                            if let (true, Some(ran_in)) = (deleted, ran_in) {
                                if let Some(said) =
                                    self.leave_worktree(cx, session_id, &id, &ran_in).await
                                {
                                    text = format!("{text}\n\n{said}");
                                }
                            }
                            (text, reset)
                        } else {
                            (String::new(), false)
                        }
                    }
                };
                if !text.is_empty() {
                    self.emit_agent_text(cx, session_id, text)?;
                }
                if reset {
                    // The thread runs in a conversation at the configured
                    // default now: a loaded one, or a fresh one after a
                    // delete. Its commands follow the configured profile.
                    let conversation = self.conversation_for(session_id);
                    self.announce_mode(cx, session_id, &conversation)?;
                    let commands = self.refresh_commands(&conversation).await;
                    self.advertise_commands(cx, session_id, commands)?;
                }
                return Ok(StopReason::EndTurn);
            }
            _ => {}
        }

        if let Some(text) = self.run_local_command(builtin, &arg).await {
            self.emit_agent_text(cx, session_id, text)?;
            return Ok(StopReason::EndTurn);
        }

        // Every agent op names the thread's conversation. The agent's
        // `/clear` deletes what is saved under it and runs that session's
        // boundary, so a cleared thread keeps its id, its next turn starts
        // empty, and its mode is back at the configured default.
        let clear = builtin == Some(Builtin::Clear);
        let order = clear.then(|| self.session_settings.order(&conversation));
        let order_guard = match order {
            Some(order) => Some(order.lock_owned().await),
            None => None,
        };
        let (tx, rx) = oneshot::channel();
        // The room on the agent's queue first, then the op as the first step
        // (see `run_agent_turn`): a cancel that came in before it ends the
        // prompt here, before a compaction runs or a conversation is cleared.
        let Ok(room) = self.op_tx.reserve().await else {
            return self.agent_gone_turn(cx, session_id);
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
                self.emit_agent_text(cx, session_id, command_failure(error.to_string()))?;
                return Ok(StopReason::EndTurn);
            }
            Err(_) => return self.agent_gone_turn(cx, session_id),
        };
        if clear {
            self.session_settings.boundary(&conversation);
            drop(order_guard);
            self.announce_mode(cx, session_id, &conversation)?;
        }
        // A reload finds new skills; a clear returns the thread to the
        // configured profile's.
        if builtin == Some(Builtin::Skills) || clear {
            let commands = self.refresh_commands(&conversation).await;
            self.advertise_commands(cx, session_id, commands)?;
        }
        match outcome {
            SlashOutcome::SysMsg(text) => {
                self.emit_agent_text(cx, session_id, text)?;
                Ok(StopReason::EndTurn)
            }
            SlashOutcome::Chat(text) => {
                self.run_agent_chat(running, session_id, cx, text, Vec::new())
                    .await
            }
            SlashOutcome::Unhandled => {
                self.emit_agent_text(
                    cx,
                    session_id,
                    command_failure(format!("Command /{verb} was not handled.")),
                )?;
                Ok(StopReason::EndTurn)
            }
        }
    }

    /// `/profile [profile]` for the thread whose conversation is
    /// `conversation`: list the profiles with its current one, or switch it
    /// (the next model request reads the new profile's instruction files and
    /// skills, mid-turn included) and save it as the configured default, as
    /// the TUI's does. Returns the text and whether the profile changed.
    pub(crate) async fn profile_command(&self, conversation: &str, arg: &str) -> (String, bool) {
        let current = self.session_profile(conversation);
        let words: Vec<&str> = arg.split_whitespace().collect();
        let profile = match words.as_slice() {
            [] => return (format_profiles_markdown(current), false),
            [word] => agent::config::Profile::parse(word),
            _ => None,
        };
        let Some(profile) = profile else {
            return (
                command_failure(format!(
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
                )),
                false,
            );
        };
        if let Err(error) = self.apply_profile(conversation, profile).await {
            return (
                command_failure(format!("Profile unchanged: {error}")),
                false,
            );
        }
        let notice = present::saved_as_default(SessionSetting::Profile, profile.as_str(), None);
        // What the profile reads, as the TUI's notice says it.
        (
            format!("{notice}; {}", present::profile_reads(profile)),
            true,
        )
    }

    fn command_help(&self) -> String {
        let commands = self
            .commands
            .known
            .lock()
            .map_or_else(|_| merge_command_lists(Vec::new()), |cmds| cmds.clone());
        format_command_help(&commands)
    }

    /// The builtins ACP answers itself with text: the settings it can only
    /// show (a sheet in the TUI), and `/model`.
    async fn run_local_command(&self, builtin: Option<Builtin>, arg: &str) -> Option<String> {
        match builtin? {
            Builtin::Capabilities => Some(format_capabilities(&self.current_config(), &self.registry)),
            Builtin::Copy => Some(
                "Copy is handled by the editor in ACP. Select response text and use the editor copy command."
                    .to_string(),
            ),
            Builtin::Exit => Some(
                "ACP sessions are owned by the editor. Close the chat/session from the editor UI, or stop the lulu ACP process."
                    .to_string(),
            ),
            Builtin::Logger => Some(format_logger(&self.current_config())),
            Builtin::Mcp => Some(
                "ACP uses the MCP capability when configured. Use the TUI MCP panel to add, reload, or inspect servers."
                    .to_string(),
            ),
            Builtin::Model => Some(self.model_command(arg).await),
            Builtin::Provider => Some(format_providers(&self.current_config())),
            Builtin::Telemetry => Some(format_telemetry(&self.current_config())),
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
        &self,
        running: &Running,
        conversation: &str,
        question: &str,
    ) -> Option<String> {
        let question = question.trim();
        if question.is_empty() {
            return Some(command_failure(present::ASIDE_NEEDS_QUESTION));
        }
        let mut cancelled = running.begin_step(|_| self.queue.cancel_watch())?;
        let side = agent::aside::builder(&self.current_config(), capability_sanitizer::register());
        let ask = agent::aside::ask(
            side,
            self.current_model(),
            Arc::clone(&self.memory),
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
    fn settings_table(&self, conversation: &str) -> String {
        let mut table = self.settings_rows_table(conversation);
        if let Some(model) = self.current_model() {
            let facts = agent::model_facts::ModelFacts::for_model(&model, &self.current_config());
            let rows: Vec<Vec<String>> = present::model_fact_rows(&facts)
                .into_iter()
                .map(|row| vec![row.field, row.value])
                .collect();
            table.push_str("\n\n");
            table.push_str(&markdown_table(&["Field", "Value"], &rows));
        }
        table
    }

    fn settings_rows_table(&self, conversation: &str) -> String {
        let mut rows = vec![
            vec![
                "Model".to_string(),
                current_model_label(self.current_model()),
            ],
            vec![
                SessionSetting::Mode.label().to_string(),
                self.session_mode(conversation).as_str().to_string(),
            ],
        ];
        // Thinking and effort in the words every frontend shows them in.
        if let Some(words) = self.reasoning_words(conversation) {
            rows.push(vec!["Reasoning".to_string(), words]);
        }
        rows.push(vec![
            SessionSetting::Profile.label().to_string(),
            self.session_profile(conversation).as_str().to_string(),
        ]);
        markdown_table(&["Setting", "Value"], &rows)
    }

    pub(crate) async fn model_command(&self, arg: &str) -> String {
        let requested = arg.trim();
        if requested.is_empty() {
            let cfg = self.current_config();
            let models = self.configured_models(&cfg, self.current_model().as_ref());
            let mut lines = vec![
                markdown_table(
                    &["Field", "Value"],
                    &[vec![
                        "active".to_string(),
                        current_model_label(self.current_model()),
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
                "Use `/model provider:model` or the ACP model selector to switch models."
                    .to_string(),
            ]);
            return lines.join("\n");
        }

        // Slash-command text is another string boundary: parse once, here.
        let reference = match requested.parse::<agent::ModelRef>() {
            Ok(reference) => reference,
            Err(error) => return command_failure(error.to_string()),
        };
        match self.switch_model(reference).await {
            Ok(resolved) => format!("Model set to `{resolved}`."),
            Err(error) => command_failure(format!("Model switch failed: {error}.")),
        }
    }

    /// `/mode [mode]` (alias `/permissions`) for the thread whose
    /// conversation is `conversation`: show its mode, or switch it and save it
    /// as the configured default, as the TUI's does. Returns the text and
    /// whether the mode changed.
    pub(crate) async fn mode_command(&self, conversation: &str, arg: &str) -> (String, bool) {
        let current = self.session_mode(conversation);
        let words: Vec<&str> = arg.split_whitespace().collect();
        let mode = match words.as_slice() {
            [] => {
                return (
                    format!(
                        "{}\n\nUse `/mode manual|auto|bypass` or the ACP mode selector to change it.",
                        markdown_table(
                            &["Field", "Value"],
                            &[vec!["mode".to_string(), current.as_str().to_string()]]
                        )
                    ),
                    false,
                );
            }
            [word] => Mode::parse(word),
            _ => None,
        };
        let Some(mode) = mode else {
            return (
                command_failure({
                    let names: Vec<&str> = Mode::ALL.iter().map(|mode| mode.as_str()).collect();
                    present::unknown_setting(SessionSetting::Mode, &words.join(" "), None, &names)
                }),
                false,
            );
        };
        if let Err(error) = self.apply_permission_mode(conversation, mode).await {
            return (
                command_failure(format!("Permission mode unchanged: {error}")),
                false,
            );
        }
        (
            present::saved_as_default(SessionSetting::Mode, mode.as_str(), None),
            true,
        )
    }

    /// `/resume` (aliases `/session`, `/sessions`): `list` (or nothing),
    /// `load <id>` (or the id alone, as the TUI's `/resume <id>`), or
    /// `delete <id>`, which asks first: the caller confirms, then
    /// [`Self::delete_session`]. A finished command's text says whether the
    /// active thread now runs in a conversation reset to the configured
    /// defaults (a load), so the caller can tell the editor its mode.
    pub(crate) async fn resume_command(&self, arg: &str) -> Resume {
        // What `/resume` takes is read once for every frontend; the table is
        // ACP's own, so the picker's limit is not used.
        match plan::resume(arg) {
            // Archived sessions are left out; `--archived` lists those alone.
            plan::Resume::Pick { .. } => self.session_list(false).await,
            plan::Resume::PickArchived { .. } => self.session_list(true).await,
            plan::Resume::Load(id) => self.load_session(&id).await,
            plan::Resume::Delete(id) => Resume::ConfirmDelete(id),
            plan::Resume::Usage(words) => Resume::Done(command_failure(words), false),
        }
    }

    /// The table `/resume list` answers with: the saved sessions, the pinned
    /// ones first and marked `pinned`, or with `archived` the archived ones
    /// alone, each marked `archived`. The `State` column appears when a row
    /// has a mark.
    async fn session_list(&self, archived: bool) -> Resume {
        let sessions = if archived {
            agent::sessions::listed(self.memory.as_ref(), 20, true).await
        } else {
            agent::sessions::pinned_first(self.memory.as_ref(), 20).await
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
    /// Returns the text and whether the thread moved.
    pub(crate) async fn archive_command(&self, conversation: &str) -> (String, bool) {
        // `/archive` is itself a prompt and holds the lock every turn takes,
        // so no turn runs in the conversation.
        let archived =
            agent::sessions::archive_current(self.memory.as_ref(), Some(conversation), false).await;
        match archived {
            agent::sessions::SessionChange::Archived(said) => {
                self.move_thread_on(conversation, &said).await
            }
            agent::sessions::SessionChange::Failed(said) => (command_failure(said), false),
            other => (other.words().to_string(), false),
        }
    }

    /// Point the active thread at the saved session `id`; an archived one is
    /// restored by it.
    async fn load_session(&self, id: &str) -> Resume {
        match self.load_agent_session(id).await {
            Ok(restored) => {
                // The load resets the conversation it opens, not the one the
                // thread leaves: its state would
                // stay for the agent's life, so its boundary runs now. No
                // turn runs in it: `/session` is itself a prompt and holds the
                // lock every turn takes.
                if let Some(left) = self.switch_conversation(id) {
                    if let Err(error) = self.reset_agent_session(&left).await {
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
    async fn confirm_delete(
        &self,
        cx: &ConnectionTo<Client>,
        session_id: &SessionId,
        id: &str,
    ) -> Result<bool> {
        self.ask_to_delete(
            cx,
            session_id,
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
        &self,
        session_id: &SessionId,
        conversation: &str,
        arg: &str,
    ) -> String {
        use agent::capability_rows::{apply_web_search_choice, web_search_ask, WebSearchAsk};
        let folders = self.skills_folders(session_id);
        match web_search_ask(&self.current_config(), &self.registry, &folders, arg) {
            WebSearchAsk::Open => {
                format_web_search(&self.current_config(), &self.registry, &folders)
            }
            WebSearchAsk::Choose { id, said } => {
                let registry = Arc::clone(&self.registry);
                self.save_default(conversation, |cfg| {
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
    fn security_report(&self, session_id: &SessionId, conversation: &str) -> String {
        use agent::commands::security;
        let config = self.current_config();
        let folders = self.skills_folders(session_id);
        let permission = capability_permission::facts(self.session_mode(conversation));
        security::page(&security::Place {
            cfg: &config,
            registry: Some(&self.registry),
            permission: &permission,
            workspace_dirs: &folders,
        })
        .to_markdown()
    }

    /// `/security`: the page, or `keys keyring|env`, which saves where provider
    /// keys are kept in the user's own config (it applies at the next start, so
    /// nothing is rebuilt).
    async fn security_command(
        &self,
        session_id: &SessionId,
        conversation: &str,
        arg: &str,
    ) -> String {
        use agent::commands::security::{self, SecurityAsk};
        match security::parse(arg) {
            SecurityAsk::Open => self.security_report(session_id, conversation),
            SecurityAsk::SetKeyStore { store, said } => {
                match self.save_key_store(conversation, store).await {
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
        &self,
        session_id: &SessionId,
        conversation: &str,
        arg: &str,
    ) -> String {
        use agent::commands::sandbox::{self, SandboxAsk};
        match sandbox::parse(arg, &self.current_config()) {
            SandboxAsk::Open => format!(
                "{}\n{}",
                self.security_report(session_id, conversation),
                sandbox::USAGE
            ),
            SandboxAsk::Set { key, on, said } => {
                self.save_default(conversation, |cfg| sandbox::apply(cfg, key, on))
                    .await;
                said
            }
            SandboxAsk::Say(words) => words,
            SandboxAsk::Error(words) => command_failure(words),
        }
    }

    async fn skills_command(
        &self,
        cx: &ConnectionTo<Client>,
        session_id: &SessionId,
        conversation: &str,
        arg: &str,
    ) -> Result<String> {
        use capability_skills::ops::{self, Command, Place, SkillFormNext};

        let workspace_dirs = self.skills_folders(session_id);
        let config = self.current_config();
        let profile = self.session_profile(conversation);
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
                if !self
                    .ask_to_delete(cx, session_id, removal.question.clone(), None, "Remove")
                    .await?
                {
                    return Ok(format!("Kept skill {}.", removal.name));
                }
                let config = self.current_config();
                let plugin_roots =
                    capability_plugins::session_skill_roots(&config, &workspace_dirs);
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
                self.save_default(conversation, |cfg| {
                    for change in &saved.changes {
                        change.apply(cfg);
                    }
                })
                .await;
                saved.words
            }
            SkillFormNext::Refuse(words) => command_failure(words),
            SkillFormNext::Open(_) | SkillFormNext::Ask(_) => {
                command_failure(ops::USAGE.to_string())
            }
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
        &self,
        cx: &ConnectionTo<Client>,
        session_id: &SessionId,
        conversation: &str,
        arg: &str,
    ) -> Result<String> {
        use capability_plugins::ops::{self, Command, Place, PluginFormNext};

        let workspace_dirs = self.skills_folders(session_id);
        let profile = self.session_profile(conversation);
        let config = self.current_config();
        let step = match ops::parse(arg) {
            // The list is the rows every sheet draws, as text.
            // Each plugin also lists the keys its servers are owed, in the
            // words `/status` prints: a missing one is said under it.
            Command::Open(text) => {
                let mut entries = capability_plugins::sheet::entries(&config, &workspace_dirs);
                self.add_plugin_key_notes(&mut entries).await;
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
                if !self
                    .ask_to_delete(cx, session_id, removal.question.clone(), None, "Remove")
                    .await?
                {
                    return Ok(format!("Kept plugin {}.", removal.name));
                }
                let config = self.current_config();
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
                self.save_default(conversation, |cfg| {
                    for change in &saved.changes {
                        change.apply(cfg);
                    }
                })
                .await;
                saved.words
            }
            PluginFormNext::Refuse(words) => command_failure(words),
            PluginFormNext::Open(_) | PluginFormNext::Ask(_) => {
                command_failure(ops::USAGE.to_string())
            }
        })
    }

    /// Ask the editor `question` before something is deleted: a permission
    /// request with `yes` and `Keep`, and `detail` (what would be lost) as the
    /// question's content when there is some. Only `yes` goes ahead; `Keep`, a
    /// cancel or any other answer keeps it.
    async fn ask_to_delete(
        &self,
        cx: &ConnectionTo<Client>,
        session_id: &SessionId,
        question: String,
        detail: Option<String>,
        yes: &str,
    ) -> Result<bool> {
        let call_id = self.next_tool_call_id("delete");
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
                let _ = self.chunk(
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
        self.chunk(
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
    pub(crate) async fn delete_session(&self, id: &str) -> (String, bool, bool) {
        match self.memory.delete_session(id).await {
            Ok(true) if id == self.active_conversation() => {
                let (text, moved) = self.replace_active_conversation(id).await;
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
        &self,
        cx: &ConnectionTo<Client>,
        session_id: &SessionId,
        id: &str,
        ran_in: &std::path::Path,
    ) -> Option<String> {
        use agent::worktree::{discard, leaving, LeaveOutcome, Leaving, Plan, WorktreeRefusal};
        let Leaving {
            workspace,
            name,
            plan,
        } = leaving(self.memory.as_ref(), ran_in, &self.working_folders()).await?;
        let outcome = match plan {
            Plan::Remove | Plan::Gone => {
                tokio::task::spawn_blocking(move || discard(&workspace, &name, false, false)).await
            }
            Plan::Ask(changes) => {
                let asked = self
                    .ask_to_delete(
                        cx,
                        session_id,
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
        let done = outcome.unwrap_or_else(|failed| {
            LeaveOutcome::Failed(WorktreeRefusal::Failed(failed.to_string()))
        });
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
    async fn replace_active_conversation(&self, deleted: &str) -> (String, bool) {
        self.move_thread_on(deleted, &format!("Session deleted: `{deleted}`"))
            .await
    }

    /// End the active thread's conversation `left` (its session boundary
    /// drops the capability state kept under it; other threads keep theirs)
    /// and continue the thread in a fresh one, saying `said` and where it
    /// went. Returns the text and whether the thread moved. Shared by the
    /// delete and the archive, which both leave `left` for good: the next
    /// prompt saves under the new id, not over it.
    async fn move_thread_on(&self, left: &str, said: &str) -> (String, bool) {
        if let Err(error) = self.reset_agent_session(left).await {
            return (
                command_failure(format!("{said}, but the agent is unavailable: {error}")),
                false,
            );
        }
        let cwd = self.active_cwd().unwrap_or_default();
        let fresh = self.mint_conversation_id(&cwd).await;
        let _ = self.switch_conversation(&fresh);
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
    /// switch it says so. Returns the text and whether the state changed.
    pub(crate) async fn thinking_command(&self, conversation: &str, arg: &str) -> (String, bool) {
        let Some(model) = self.current_model() else {
            return (
                command_failure(
                    "Assign a model first with /model before turning thinking on or off.",
                ),
                false,
            );
        };
        let provider = model.provider;
        let words: Vec<&str> = arg.split_whitespace().collect();
        let current = self.session_thinking(conversation, &provider);
        let requested = match words.as_slice() {
            [] => {
                let Some(current) = current else {
                    return (command_failure(present::THINKING_UNSUPPORTED), false);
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
                return (text, false);
            }
            [word] => (*word).to_string(),
            _ => words.join(" "),
        };
        match self.apply_thinking(conversation, &requested).await {
            Ok((provider, state)) => (
                present::saved_as_default(
                    SessionSetting::Thinking,
                    &state,
                    Some(provider.as_str()),
                ),
                true,
            ),
            Err(ThinkingRefusal::NoModel) => (
                command_failure(
                    "Assign a model first with /model before turning thinking on or off.",
                ),
                false,
            ),
            Err(ThinkingRefusal::Unsupported) => {
                (command_failure(present::THINKING_UNSUPPORTED), false)
            }
            Err(ThinkingRefusal::Unknown) => (
                command_failure(present::unknown_setting(
                    SessionSetting::Thinking,
                    &requested,
                    None,
                    &["on", "off"],
                )),
                false,
            ),
            Err(ThinkingRefusal::Agent(error)) => (
                command_failure(format!("Thinking unchanged: {error}")),
                false,
            ),
        }
    }

    /// `/effort [level]` for the thread whose conversation is
    /// `conversation`: show its reasoning effort for the active provider, or
    /// switch it (the next model request carries it, mid-turn included) and
    /// save it as the provider's configured default, as the TUI's does.
    /// Returns the text and whether the effort changed.
    pub(crate) async fn effort_command(&self, conversation: &str, arg: &str) -> (String, bool) {
        let Some(model) = self.current_model() else {
            return (
                command_failure("Assign a model first with /model before setting an effort."),
                false,
            );
        };
        // The selection already carries its provider; nothing to parse.
        let provider = model.provider.clone();
        if let Some(reason) = agent::effort_unavailable(&self.current_config(), &model) {
            return (command_failure(reason.notice()), false);
        }
        let levels = agent::effort_levels_for(&self.current_config(), &model);
        let words: Vec<&str> = arg.split_whitespace().collect();
        let current = self.shown_effort(conversation, &model);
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
                return (text, false);
            }
            [word] => (*word).to_string(),
            _ => words.join(" "),
        };
        // Validated by `apply_effort` against the provider it holds under the
        // settings lock: a model switch in flight may change it.
        match self.apply_effort(conversation, &requested).await {
            // The provider the agent filed the level under: a model switch in
            // flight may have changed it since `current_model` above.
            Ok((provider, level)) => {
                let text = present::saved_as_default(
                    SessionSetting::Effort,
                    &level,
                    Some(provider.as_str()),
                );
                // Stored while thinking is off, and used again when it is on.
                let text =
                    if self.session_thinking(conversation, &provider).as_deref() == Some("off") {
                        present::applies_when_thinking_is_on(&text)
                    } else {
                        text
                    };
                (text, true)
            }
            Err(EffortRefusal::NoModel) => (
                command_failure("Assign a model first with /model before setting an effort."),
                false,
            ),
            Err(EffortRefusal::Unavailable(reason)) => (command_failure(reason.notice()), false),
            Err(EffortRefusal::Unknown { provider, levels }) => (
                command_failure(present::unknown_setting(
                    SessionSetting::Effort,
                    &requested,
                    Some(provider.as_str()),
                    &levels,
                )),
                false,
            ),
            Err(EffortRefusal::Agent(error)) => {
                (command_failure(format!("Effort unchanged: {error}")), false)
            }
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
