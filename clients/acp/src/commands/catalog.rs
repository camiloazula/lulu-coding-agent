use std::collections::HashSet;
use std::fmt::Write as _;
use std::sync::atomic::Ordering;

use agent::commands::Builtin;

use agent::sessions::SessionOpError;

use super::super::{
    oneshot, AcpState, ActiveSession, AgentOp, AskError, AvailableCommand, AvailableCommandInput,
    AvailableCommandsUpdate, Client, ConnectionTo, Result, SessionId, SessionUpdate,
    SlashCommandSpec, UnstructuredCommandInput,
};

impl AcpState {
    /// Mint a fresh ACP session id and advertise lulu's headless slash
    /// commands to the client (populating the `/` menu). The id is opaque.
    /// No session boundary runs: a freshly minted id has no history and no
    /// state yet, and the agent's global `NewSession` would reset every
    /// other open thread too (its settings, and any turn it is running).
    pub(crate) async fn new_session(
        &self,
        cwd: &std::path::Path,
    ) -> (SessionId, Vec<AvailableCommand>) {
        // The session id is the one the conversation will be saved under,
        // so the editor can hand it back to `session/load` after a restart.
        let id = SessionId::from(self.mint_conversation_id(cwd).await);
        // A new thread has chosen nothing yet: the configured defaults.
        let commands = self.refresh_commands("").await;
        // The model picker lists what the endpoint offers, not only what
        // the config names; asked once here, within the same budget the
        // agent's metadata probe uses, so a dead endpoint costs seconds.
        self.refresh_live_models().await;
        (id, commands)
    }

    /// A new conversation id reserved in the store under `cwd`. When the
    /// store cannot reserve one, the conversation is still usable, only not
    /// reopenable.
    pub(crate) async fn mint_conversation_id(&self, cwd: &std::path::Path) -> String {
        let n = self.next_session.fetch_add(1, Ordering::Relaxed);
        match self.reserve_session_id(cwd).await {
            Ok(id) => id,
            Err(error) => {
                tracing::warn!(%error, "no persistent session id; the session cannot be reopened");
                format!("lulu-{n}")
            }
        }
    }

    async fn reserve_session_id(
        &self,
        cwd: &std::path::Path,
    ) -> Result<String, AskError<SessionOpError>> {
        let (tx, rx) = oneshot::channel();
        self.op_tx
            .send(AgentOp::ReserveSessionId {
                cwd: cwd.to_string_lossy().into_owned(),
                reply: tx,
            })
            .await
            .map_err(|_| AskError::ChannelClosed)?;
        rx.await
            .map_err(|_| AskError::ReplyDropped)?
            .map_err(AskError::Op)
    }

    /// Run the agent's session boundary for `conversation` alone (fresh
    /// capability state, settings back at their defaults) without loading
    /// anything: a thread reopened under an id the store never saved starts
    /// empty, and its turns save under that id. Other threads keep theirs.
    pub(crate) async fn reset_agent_session(&self, conversation: &str) -> Result<(), AskError> {
        self.session_boundary(conversation, async {
            let (tx, rx) = oneshot::channel();
            self.op_tx
                .send(AgentOp::ResetSession {
                    session_id: conversation.to_string(),
                    reply: tx,
                })
                .await
                .map_err(|_| AskError::ChannelClosed)?;
            rx.await.map_err(|_| AskError::ReplyDropped)
        })
        .await
    }

    /// Check a saved session reads and run the agent's session boundary for
    /// it alone; other threads keep their state. The agent stores nothing:
    /// the caller decides which thread names it.
    /// The words of taking the session out of the archive when it was
    /// archived (the agent's load does it).
    pub(crate) async fn load_agent_session(
        &self,
        session_id: &str,
    ) -> Result<Option<String>, AskError<SessionOpError>> {
        self.session_boundary(session_id, async {
            let (tx, rx) = oneshot::channel();
            self.op_tx
                .send(AgentOp::LoadSession {
                    session_id: session_id.to_string(),
                    reply: tx,
                })
                .await
                .map_err(|_| AskError::ChannelClosed)?;
            rx.await
                .map_err(|_| AskError::ReplyDropped)?
                .map_err(AskError::Op)
        })
        .await
    }

    /// Ask the agent for its headless command set as `conversation` sees it
    /// (its skills follow its profile; empty names none), merge ACP-local
    /// commands, and update the command table used to route future `/verb`
    /// prompts.
    pub(crate) async fn refresh_commands(&self, conversation: &str) -> Vec<AvailableCommand> {
        let (tx, rx) = oneshot::channel();
        let commands = if self
            .op_tx
            .send(AgentOp::SlashCommands {
                session_id: conversation.to_string(),
                reply: tx,
            })
            .await
            .is_ok()
        {
            rx.await
                .map_or_else(|_| merge_command_lists(Vec::new()), merge_command_lists)
        } else {
            merge_command_lists(Vec::new())
        };
        if let Ok(mut known) = self.commands.lock() {
            known.clone_from(&commands);
        }
        available_commands(&commands)
    }

    pub(crate) fn advertise_commands(
        &self,
        cx: &ConnectionTo<Client>,
        session_id: &SessionId,
        commands: Vec<AvailableCommand>,
    ) -> Result<()> {
        self.chunk(
            cx,
            session_id,
            SessionUpdate::AvailableCommandsUpdate(AvailableCommandsUpdate::new(commands)),
        )
    }

    pub(crate) fn activate_session(
        &self,
        session_id: SessionId,
        cwd: std::path::PathBuf,
        client: ConnectionTo<Client>,
    ) {
        if let Ok(mut folders) = self.thread_folders.lock() {
            folders.insert(session_id.0.to_string(), cwd.clone());
        }
        if let Ok(mut active) = self.active_session.lock() {
            let conversation = session_id.0.to_string();
            *active = Some(ActiveSession {
                id: session_id,
                client,
                conversation,
                cwd,
            });
        }
    }

    /// The folder thread `session_id` was opened in, as the editor named it: where
    /// its own `!cmd` runs, whichever thread was opened last.
    pub(crate) fn cwd_for(&self, session_id: &SessionId) -> Option<std::path::PathBuf> {
        self.thread_folders
            .lock()
            .ok()
            .and_then(|folders| folders.get(session_id.0.as_ref()).cloned())
    }

    /// The directory the active thread was opened in.
    pub(crate) fn active_cwd(&self) -> Option<std::path::PathBuf> {
        self.active_session
            .lock()
            .ok()
            .and_then(|active| active.as_ref().map(|active| active.cwd.clone()))
    }

    /// The folders this server works in: the agent's workspace folders and the
    /// folder of every thread an editor opened (the active thread's included:
    /// `activate_session` records it there as it makes the thread active).
    pub(crate) fn working_folders(&self) -> Vec<std::path::PathBuf> {
        let mut folders = self
            .workspace_dirs
            .lock()
            .map(|held| held.clone())
            .unwrap_or_default();
        if let Ok(threads) = self.thread_folders.lock() {
            folders.extend(threads.values().cloned());
        }
        folders
    }

    /// The session-memory id the agent ops for thread `session_id` name: the
    /// conversation the active thread was pointed at, else the thread id.
    pub(crate) fn conversation_for(&self, session_id: &SessionId) -> String {
        self.active_session
            .lock()
            .ok()
            .and_then(|active| {
                active
                    .as_ref()
                    .filter(|active| active.id == *session_id)
                    .map(|active| active.conversation.clone())
            })
            .unwrap_or_else(|| session_id.0.to_string())
    }

    /// The active thread's conversation, or empty before any session opens.
    /// Settings ops name it so the agent republishes the right gauge.
    pub(crate) fn active_conversation(&self) -> String {
        self.active_session
            .lock()
            .ok()
            .and_then(|active| active.as_ref().map(|active| active.conversation.clone()))
            .unwrap_or_default()
    }

    /// Point the active thread's turns at the saved conversation
    /// `session_id` (`/session load`). Returns the conversation it left, when
    /// there was one and it is another.
    pub(crate) fn switch_conversation(&self, session_id: &str) -> Option<String> {
        let mut active = self.active_session.lock().ok()?;
        let active = active.as_mut()?;
        let left = std::mem::replace(&mut active.conversation, session_id.to_string());
        (left != session_id).then_some(left)
    }

    /// If `text` is a `/verb …` invoking one of the advertised commands, return
    /// `(verb, arg)`; otherwise `None` (treat it as a normal prompt).
    pub(crate) fn parse_command(&self, text: &str) -> Option<(String, String)> {
        let (verb, arg) = command_parts(text)?;
        let canonical = self.commands.lock().ok().and_then(|commands| {
            commands
                .iter()
                .find(|command| command.matches(&verb))
                .map(|command| command.name.clone())
        });
        canonical.map(|verb| (verb, arg.trim().to_string()))
    }
}

pub(crate) fn command_parts(text: &str) -> Option<(String, String)> {
    let rest = text.trim().strip_prefix('/')?;
    let rest = rest.trim_start();
    if rest.is_empty() {
        return None;
    }
    let (verb, arg) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
    let verb = verb.trim().to_lowercase();
    if verb.is_empty() {
        return None;
    }
    Some((verb, arg.trim().to_string()))
}

/// What ACP advertises and routes: the builtin table (§10,
/// `agent::commands::Builtin`), then the agent's commands, each but those
/// scoped to the terminal UI ([`agent::CommandScope::Tui`]), which act on what the
/// terminal draws, or to the terminal and the app ([`agent::CommandScope::TuiAndApp`],
/// `/project`): an editor manages its own open folders.
pub(crate) fn merge_command_lists(commands: Vec<SlashCommandSpec>) -> Vec<SlashCommandSpec> {
    let mut merged = Vec::new();
    let mut claimed = HashSet::new();

    // The builtins are product commands, so they reserve their names (and
    // aliases) before the agent's and the skills' are considered, as the
    // TUI's do.
    for builtin in Builtin::ALL
        .into_iter()
        .filter(|builtin| builtin.scope().in_acp())
    {
        push_command_spec(&mut merged, &mut claimed, builtin.spec());
    }
    for command in commands
        .into_iter()
        .filter(|command| command.scope.in_acp())
    {
        push_command_spec(&mut merged, &mut claimed, command);
    }
    merged.sort_by(|left, right| left.name.cmp(&right.name));
    merged
}

fn push_command_spec(
    commands: &mut Vec<SlashCommandSpec>,
    claimed: &mut HashSet<String>,
    mut command: SlashCommandSpec,
) {
    let name = command.name.to_ascii_lowercase();
    if command.name.is_empty() || claimed.contains(&name) {
        return;
    }
    claimed.insert(name);
    command.aliases.retain(|alias| {
        let alias = alias.to_ascii_lowercase();
        !alias.is_empty() && claimed.insert(alias)
    });
    commands.push(command);
}

pub(crate) fn available_commands(commands: &[SlashCommandSpec]) -> Vec<AvailableCommand> {
    let mut available = Vec::new();
    for command in commands {
        available.push(available_command(
            &command.name,
            &command.description,
            command.input_hint.as_deref(),
        ));
        available.extend(command.aliases.iter().map(|alias| {
            available_command(
                alias,
                &format!("Alias for /{} — {}", command.name, command.description),
                command.input_hint.as_deref(),
            )
        }));
    }
    available.sort_by(|left, right| left.name.cmp(&right.name));
    available
}

fn available_command(name: &str, description: &str, hint: Option<&str>) -> AvailableCommand {
    let command = AvailableCommand::new(name, description);
    if let Some(hint) = hint {
        command.input(AvailableCommandInput::Unstructured(
            UnstructuredCommandInput::new(hint),
        ))
    } else {
        command
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CommandHelpSection {
    Common,
    Configure,
    Capabilities,
    Web,
    Sessions,
    Skills,
    Input,
}

impl CommandHelpSection {
    const ALL: [Self; 7] = [
        Self::Common,
        Self::Configure,
        Self::Capabilities,
        Self::Web,
        Self::Sessions,
        Self::Skills,
        Self::Input,
    ];

    fn title(self) -> &'static str {
        match self {
            Self::Common => "Common",
            Self::Configure => "Configure",
            Self::Capabilities => "Capabilities",
            Self::Web => "Web",
            Self::Sessions => "Sessions",
            Self::Skills => "Skills",
            Self::Input => "Input",
        }
    }

    /// A builtin's section by its variant; anything else is a skill or a
    /// capability's command.
    fn for_command(name: &str) -> Self {
        match Builtin::for_verb(name) {
            Some(
                Builtin::Aside
                | Builtin::Clear
                | Builtin::Compact
                | Builtin::Context
                | Builtin::Copy
                | Builtin::Keys
                | Builtin::Status
                | Builtin::Retry,
            ) => Self::Common,
            Some(
                Builtin::Effort
                | Builtin::Thinking
                | Builtin::Logger
                | Builtin::Mode
                | Builtin::Model
                | Builtin::Profile
                | Builtin::Provider
                | Builtin::Settings
                | Builtin::Telemetry,
            ) => Self::Configure,
            Some(
                Builtin::Capabilities
                | Builtin::Mcp
                | Builtin::Plugins
                | Builtin::Sandbox
                | Builtin::Security
                | Builtin::Skills,
            ) => Self::Capabilities,
            Some(Builtin::Websearch) => Self::Web,
            Some(Builtin::Archive | Builtin::Exit | Builtin::Resume | Builtin::Title) => {
                Self::Sessions
            }
            Some(Builtin::Expand | Builtin::Project) | None => Self::Skills,
        }
    }
}

pub(crate) fn format_command_help(commands: &[SlashCommandSpec]) -> String {
    let mut sections: Vec<(CommandHelpSection, Vec<(String, String)>)> = CommandHelpSection::ALL
        .into_iter()
        .map(|section| (section, Vec::new()))
        .collect();
    for command in commands {
        let section = CommandHelpSection::for_command(&command.name);
        if let Some((_, rows)) = sections.iter_mut().find(|(kind, _)| *kind == section) {
            let mut name = format!("/{}", command.name);
            if !command.aliases.is_empty() {
                let aliases = command
                    .aliases
                    .iter()
                    .map(|alias| format!("/{alias}"))
                    .collect::<Vec<_>>()
                    .join(", ");
                let _ = write!(name, " ({aliases})");
            }
            let mut description = command.description.replace('\n', " ");
            if let Some(hint) = &command.input_hint {
                let _ = write!(description, " · `{hint}`");
            }
            rows.push((name, description));
        }
    }
    if let Some((_, rows)) = sections
        .iter_mut()
        .find(|(kind, _)| *kind == CommandHelpSection::Input)
    {
        rows.extend(input_help_rows());
    }

    let mut lines = vec!["**Commands**".to_string()];
    for (section, rows) in sections.into_iter().filter(|(_, rows)| !rows.is_empty()) {
        lines.push(String::new());
        lines.push(format!("**{}**", section.title()));
        for (name, description) in rows {
            lines.push(format!("- `{name}` - {description}"));
        }
    }
    lines.join("\n")
}

fn input_help_rows() -> Vec<(String, String)> {
    vec![
        (
            "@path".to_string(),
            "inline a file or folder into the next turn".to_string(),
        ),
        (
            "!cmd".to_string(),
            "run a shell command directly".to_string(),
        ),
    ]
}
