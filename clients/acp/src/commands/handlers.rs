use super::super::{
    format_command_help, format_profile_status_markdown, format_profiles_markdown, markdown_table,
    merge_command_lists, oneshot, requested_permission_mode, AcpState, AgentOp, Client,
    ConnectionTo, Mode, Result, SessionId, SlashOutcome, StopReason,
};
use crate::settings::EffortRefusal;

impl AcpState {
    /// Execute an advertised slash command headlessly (via `AgentOp::Slash`)
    /// and stream its text back as agent output. Ends the turn.
    pub(crate) async fn run_command(
        &self,
        sid: &SessionId,
        cx: &ConnectionTo<Client>,
        verb: String,
        arg: String,
    ) -> Result<StopReason> {
        if verb == "help" {
            self.emit_agent_text(cx, sid, self.command_help())?;
            return Ok(StopReason::EndTurn);
        }

        if verb == "profile" {
            let conversation = self.conversation_for(sid);
            let (text, changed) = self.profile_command(&conversation, &arg).await;
            self.emit_agent_text(cx, sid, text)?;
            if changed {
                // The thread's skill commands and its profile selector follow.
                let commands = self.refresh_commands(&conversation).await;
                self.advertise_commands(cx, sid, commands)?;
                self.announce_config_options(cx, sid, &conversation)?;
            }
            return Ok(StopReason::EndTurn);
        }

        if verb == "retry" {
            // A turn like any other, over the thread's last question.
            let session_id = self.conversation_for(sid);
            return self
                .run_agent_turn(sid, cx, AgentOp::Retry { session_id })
                .await;
        }

        if verb == "permissions" {
            let conversation = self.conversation_for(sid);
            let (text, changed) = self.permissions_command(&conversation, &arg).await;
            self.emit_agent_text(cx, sid, text)?;
            if changed {
                self.announce_mode(cx, sid, &conversation)?;
            }
            return Ok(StopReason::EndTurn);
        }

        if verb == "thinking" {
            let conversation = self.conversation_for(sid);
            let (text, changed) = self.thinking_command(&conversation, &arg).await;
            self.emit_agent_text(cx, sid, text)?;
            if changed {
                self.announce_config_options(cx, sid, &conversation)?;
            }
            return Ok(StopReason::EndTurn);
        }

        if verb == "session" {
            let (text, reset) = self.session_command(&arg).await;
            self.emit_agent_text(cx, sid, text)?;
            if reset {
                // The thread runs in a conversation at the configured
                // default now: a loaded one, or a fresh one after a delete.
                // Its commands follow the configured profile again.
                let conversation = self.conversation_for(sid);
                self.announce_mode(cx, sid, &conversation)?;
                let commands = self.refresh_commands(&conversation).await;
                self.advertise_commands(cx, sid, commands)?;
            }
            return Ok(StopReason::EndTurn);
        }

        if let Some(text) = self.run_local_command(&verb, &arg).await {
            self.emit_agent_text(cx, sid, text)?;
            return Ok(StopReason::EndTurn);
        }

        // Every agent op names the thread's conversation. The agent's
        // `/clear` deletes what is saved under it and runs that session's
        // boundary, so a cleared thread keeps its id, its next turn starts
        // empty, and its mode is back at the configured default.
        let conversation = self.conversation_for(sid);
        let clear = verb == "clear";
        let order = clear.then(|| self.session_settings.order(&conversation));
        let order_guard = match order {
            Some(order) => Some(order.lock_owned().await),
            None => None,
        };
        let (tx, rx) = oneshot::channel();
        if self
            .op_tx
            .send(AgentOp::Slash {
                session_id: conversation.clone(),
                verb: verb.clone(),
                arg: arg.clone(),
                reply: tx,
            })
            .await
            .is_err()
        {
            return self.agent_gone_turn(cx, sid);
        }
        let outcome = match rx.await {
            Ok(Ok(outcome)) => outcome,
            Ok(Err(error)) => {
                self.emit_agent_text(cx, sid, command_failure(error))?;
                return Ok(StopReason::EndTurn);
            }
            Err(_) => return self.agent_gone_turn(cx, sid),
        };
        if clear {
            self.session_settings.boundary(&conversation);
            drop(order_guard);
            self.announce_mode(cx, sid, &conversation)?;
        }
        // A reload finds new skills; a clear returns the thread to the
        // configured profile's.
        if verb == "skills" || clear {
            let commands = self.refresh_commands(&conversation).await;
            self.advertise_commands(cx, sid, commands)?;
        }
        match outcome {
            SlashOutcome::SysMsg(text) => {
                self.emit_agent_text(cx, sid, text)?;
                Ok(StopReason::EndTurn)
            }
            SlashOutcome::Chat(text) => self.run_agent_chat(sid, cx, text, Vec::new()).await,
            SlashOutcome::Unhandled => {
                self.emit_agent_text(
                    cx,
                    sid,
                    command_failure(format!("Command /{verb} was not handled.")),
                )?;
                Ok(StopReason::EndTurn)
            }
        }
    }

    /// `/profile [profile]` for the thread whose conversation is
    /// `conversation`: list the profiles with its current one, or switch it
    /// for this session only (the next model request reads the new
    /// profile's instruction files and skills, mid-turn included). Returns
    /// the text and whether the profile changed.
    pub(crate) async fn profile_command(&self, conversation: &str, arg: &str) -> (String, bool) {
        let current = self.session_profile(conversation);
        if arg.trim().is_empty() {
            return (format_profiles_markdown(current), false);
        }
        if let Some(profile) = agent::config::Profile::parse(arg) {
            return match self.apply_profile(conversation, profile).await {
                Ok(()) => (
                    format!(
                        "{}\n\nFor this session.",
                        format_profile_status_markdown(profile)
                    ),
                    true,
                ),
                Err(error) => (
                    command_failure(format!("Profile unchanged: {error}")),
                    false,
                ),
            };
        }
        (
            command_failure(format!(
                "Unknown profile `{}`.\n\n{}",
                arg.trim(),
                format_profiles_markdown(current)
            )),
            false,
        )
    }

    fn command_help(&self) -> String {
        let commands = self
            .commands
            .lock()
            .map_or_else(|_| merge_command_lists(Vec::new()), |cmds| cmds.clone());
        format_command_help(&commands)
    }

    async fn run_local_command(&self, verb: &str, arg: &str) -> Option<String> {
        match verb {
            "browser" => Some(self.format_browser()),
            "capabilities" => Some(self.format_capabilities()),
            "copy" => Some(
                "Copy is handled by the editor in ACP. Select response text and use the editor copy command."
                    .to_string(),
            ),
            "exit" => Some(
                "ACP sessions are owned by the editor. Close the chat/session from the editor UI, or stop the lulu ACP process."
                    .to_string(),
            ),
            "logger" => Some(self.format_logger()),
            "mcp" => Some(
                "ACP uses the MCP capability when configured. Use the TUI MCP panel to add, reload, or inspect servers."
                    .to_string(),
            ),
            "model" => Some(self.model_command(arg).await),
            "telemetry" => Some(self.format_telemetry()),
            "websearch" => Some(self.format_web_search()),
            _ => None,
        }
    }

    pub(crate) async fn model_command(&self, arg: &str) -> String {
        let requested = arg.trim();
        if requested.is_empty() {
            let cfg = self.current_config();
            let models = self.configured_models(&cfg, self.current_model().as_ref());
            let mut lines = vec![
                markdown_table(
                    &["Field", "Value"],
                    &[vec!["active".to_string(), self.current_model_label()]],
                ),
                String::new(),
                "## Configured Models".to_string(),
                String::new(),
            ];
            if models.is_empty() {
                lines.push("No models configured.".to_string());
            } else {
                lines.extend(models.into_iter().map(|model| format!("- `{model}`")));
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

    /// `/permissions [mode|cycle]` for the thread whose conversation is
    /// `conversation`: show its mode, or switch it for this session only.
    /// Returns the text and whether the mode changed.
    pub(crate) async fn permissions_command(
        &self,
        conversation: &str,
        arg: &str,
    ) -> (String, bool) {
        let value = arg.trim();
        let current = self.session_mode(conversation);
        if value.is_empty() {
            return (
                format!(
                    "{}\n\nUse `/permissions default|auto|bypass|cycle` or the ACP mode selector to change it for this session.",
                    markdown_table(
                        &["Field", "Value"],
                        &[vec!["mode".to_string(), current.as_str().to_string()]]
                    )
                ),
                false,
            );
        }
        let Some(mode) = requested_permission_mode(value, current) else {
            return (
                command_failure(format!(
                    "Unknown permission mode `{value}`. Use one of: {}, cycle",
                    Mode::ALL
                        .iter()
                        .map(|mode| mode.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                )),
                false,
            );
        };
        match self.apply_permission_mode(conversation, mode).await {
            Ok(()) => (
                format!("Permission mode: `{}` for this session.", mode.as_str()),
                true,
            ),
            Err(error) => (
                command_failure(format!("Permission mode unchanged: {error}")),
                false,
            ),
        }
    }

    /// `/session list | load <id> | delete <id>`. Returns the text and
    /// whether the active thread now runs in a conversation reset to the
    /// configured defaults (a load, or a delete of its own conversation), so
    /// the caller can tell the editor its mode.
    pub(crate) async fn session_command(&self, arg: &str) -> (String, bool) {
        let (subcommand, value) = argument_parts(arg);
        match subcommand.as_str() {
            "" | "list" => {
                let sessions = self.memory.list_sessions(20).await;
                if sessions.is_empty() {
                    return ("No saved sessions found.".to_string(), false);
                }
                let rows = sessions
                    .into_iter()
                    .map(|session| {
                        vec![
                            session.id,
                            session.turns.to_string(),
                            session.timestamp,
                            session.model,
                        ]
                    })
                    .collect::<Vec<_>>();
                (
                    markdown_table(&["Session", "Turns", "Saved", "Model"], &rows),
                    false,
                )
            }
            "load" if value.is_empty() => (command_failure("Usage: /session load <id>"), false),
            "load" => match self.load_agent_session(&value).await {
                Ok(()) => {
                    self.switch_conversation(&value);
                    (format!("Session loaded: `{value}`."), true)
                }
                Err(error) => (
                    command_failure(format!("Session load failed: {error}")),
                    false,
                ),
            },
            "delete" if value.is_empty() => {
                (command_failure("Usage: /session delete <id>"), false)
            }
            "delete" => match self.memory.delete_session(&value).await {
                Ok(true) if value == self.active_conversation() => {
                    self.replace_active_conversation(&value).await
                }
                Ok(true) => (format!("Session deleted: `{value}`."), false),
                Ok(false) => (
                    command_failure(format!("Session not found: `{value}`.")),
                    false,
                ),
                Err(error) => (
                    command_failure(format!("Session delete failed: {error}")),
                    false,
                ),
            },
            _ => (
                command_failure(format!(
                    "Unknown session subcommand `{subcommand}`. Use list, load <id>, or delete <id>."
                )),
                false,
            ),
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
        if let Err(error) = self.reset_agent_session(deleted).await {
            return (
                command_failure(format!(
                    "Session deleted: `{deleted}`, but the agent is unavailable: {error}"
                )),
                false,
            );
        }
        let cwd = self.active_cwd().unwrap_or_default();
        let fresh = self.mint_conversation_id(&cwd).await;
        self.switch_conversation(&fresh);
        (
            format!(
                "Session deleted: `{deleted}`. This thread continues in a new session: `{fresh}`."
            ),
            true,
        )
    }

    /// `/thinking [level]` for the thread whose conversation is
    /// `conversation`: show its reasoning effort for the active provider, or
    /// switch it for this session only (the next model request carries it,
    /// mid-turn included). Returns the text and whether the effort changed.
    pub(crate) async fn thinking_command(&self, conversation: &str, arg: &str) -> (String, bool) {
        let Some(model) = self.current_model() else {
            return (
                command_failure(
                    "Assign a model first with /model before setting a thinking effort.",
                ),
                false,
            );
        };
        // The selection already carries its provider; nothing to parse.
        let provider = model.provider;
        let levels = agent::providers::effort_level_names(provider);
        let value = arg.trim();
        if value.is_empty() {
            let text = format!(
                "{}\n\nAvailable levels: {}\n\nUse `/thinking <level>` or the ACP reasoning-effort selector to change it for this session.",
                markdown_table(
                    &["Field", "Value"],
                    &[
                        vec![
                            "current".to_string(),
                            self.session_effort(conversation, provider),
                        ],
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
        // Validated by `apply_effort` against the provider it holds under the
        // settings lock: a model switch in flight may change it.
        match self.apply_effort(conversation, value).await {
            Ok(level) => (format!("Thinking: `{level}` for this session."), true),
            Err(EffortRefusal::NoModel) => (
                command_failure(
                    "Assign a model first with /model before setting a thinking effort.",
                ),
                false,
            ),
            Err(EffortRefusal::Unknown { provider, levels }) => (
                command_failure(format!(
                    "Unknown thinking effort `{value}` for {}. Use one of: {}",
                    provider.as_str(),
                    levels.join(", ")
                )),
                false,
            ),
            Err(EffortRefusal::Agent(error)) => (
                command_failure(format!("Thinking unchanged: {error}")),
                false,
            ),
        }
    }
}

pub(crate) fn argument_parts(arg: &str) -> (String, String) {
    let arg = arg.trim();
    let (subcommand, value) = arg.split_once(char::is_whitespace).unwrap_or((arg, ""));
    (subcommand.to_ascii_lowercase(), value.trim().to_string())
}

/// A command's error in the problem shape without keys (§9.9): `✗` and
/// its words.
fn command_failure(message: impl Into<String>) -> String {
    let message = message.into();
    format!("{} {message}", agent::present::glyph::FAILED)
}
