use std::collections::HashSet;
use std::fmt::Write as _;
use std::sync::{Arc, Mutex as StdMutex};

use agent::commands::Builtin;

use super::super::{
    AcpState, AgentOp, AvailableCommand, AvailableCommandInput, AvailableCommandsUpdate, Client,
    ConnectionTo, Result, SessionId, SessionUpdate, SlashCommandSpec, UnstructuredCommandInput,
};

/// The slash commands last advertised to the client. A prompt whose leading
/// `/verb` is in this set is executed as a command rather than sent to the
/// model. Descriptions are retained so ACP `/help` can include local verbs.
/// The event router holds the same list, to merge the agent's live changes.
#[derive(Default)]
pub(crate) struct CommandList {
    pub(crate) known: Arc<StdMutex<Vec<SlashCommandSpec>>>,
}

impl CommandList {
    /// If `text` is a `/verb …` invoking one of the advertised commands, return
    /// `(verb, arg)`; otherwise `None` (treat it as a normal prompt).
    pub(crate) fn parse(&self, text: &str) -> Option<(String, String)> {
        let (verb, arg) = command_parts(text)?;
        let canonical = self.known.lock().ok().and_then(|commands| {
            commands
                .iter()
                .find(|command| command.matches(&verb))
                .map(|command| command.name.clone())
        });
        canonical.map(|verb| (verb, arg.trim().to_string()))
    }
}

impl AcpState {
    /// Ask the agent for its headless command set as `conversation` sees it
    /// (its skills follow its profile; empty names none), merge ACP-local
    /// commands, and update the command table used to route future `/verb`
    /// prompts.
    pub(crate) async fn refresh_commands(&self, conversation: &str) -> Vec<AvailableCommand> {
        // An agent gone, or its reply dropped, leaves the local commands.
        let commands = self
            .ask::<_, std::convert::Infallible>(|reply| AgentOp::SlashCommands {
                session_id: conversation.to_string(),
                reply,
            })
            .await
            .map_or_else(|_| merge_command_lists(Vec::new()), merge_command_lists);
        if let Ok(mut known) = self.commands.known.lock() {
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
