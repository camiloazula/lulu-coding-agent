//! Slash command metadata and invocation outcomes.

use async_trait::async_trait;

use crate::CapabilityContext;

/// A user-facing slash command this capability contributes to the
/// palette. The capability owns the handler; the CLI is just a
/// dispatcher.
#[derive(Debug, Clone, Copy)]
pub struct SlashCmd {
    /// Verb without the leading slash. e.g. `"model"` for `/model`.
    pub name: &'static str,
    /// One-line description shown in the palette + `/help`.
    pub desc: &'static str,
    /// Additional accepted verbs, without a leading slash.
    pub aliases: &'static [&'static str],
    /// Optional hint for the free-form text accepted after the verb.
    pub input_hint: Option<&'static str>,
    /// Whether a successful invocation starts a model turn. Frontends use this
    /// to queue turn-driving commands while another turn is still streaming.
    pub starts_model_turn: bool,
}

/// Which frontends offer a command.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum CommandScope {
    /// Every frontend: the terminal UI, an editor over ACP, a host.
    #[default]
    Every,
    /// The terminal UI alone: the command acts on what the terminal draws
    /// (`/expand` opens its detail view). An editor never lists it.
    Tui,
    /// The terminal UI and the desktop app, never an editor over ACP: the
    /// command acts on the folders a person opens in lulu itself
    /// (`/project`), which an editor manages for its own sessions.
    TuiAndApp,
}

impl CommandScope {
    /// Whether the terminal UI offers it.
    #[must_use]
    pub const fn in_tui(self) -> bool {
        matches!(self, Self::Every | Self::Tui | Self::TuiAndApp)
    }

    /// Whether the desktop app offers it.
    #[must_use]
    pub const fn in_app(self) -> bool {
        matches!(self, Self::Every | Self::TuiAndApp)
    }

    /// Whether an editor over ACP lists it.
    #[must_use]
    pub const fn in_acp(self) -> bool {
        matches!(self, Self::Every)
    }
}

/// Owned command metadata used by frontends whose command set can change at
/// runtime (for example, one command per discovered Agent Skill).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SlashCommandSpec {
    pub name: String,
    pub description: String,
    pub aliases: Vec<String>,
    pub input_hint: Option<String>,
    pub starts_model_turn: bool,
    /// The frontends that list and run it: a frontend leaves out a command
    /// scoped to another.
    pub scope: CommandScope,
}

impl SlashCommandSpec {
    #[must_use]
    pub fn new(name: impl Into<String>, description: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            description: description.into(),
            aliases: Vec::new(),
            input_hint: None,
            starts_model_turn: false,
            scope: CommandScope::Every,
        }
    }

    #[must_use]
    pub fn aliases(mut self, aliases: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.aliases = aliases.into_iter().map(Into::into).collect();
        self
    }

    #[must_use]
    pub fn input_hint(mut self, hint: impl Into<String>) -> Self {
        self.input_hint = Some(hint.into());
        self
    }

    /// Mark this command as one that translates into a model turn rather than
    /// completing as a local/system action.
    #[must_use]
    pub fn model_turn(mut self) -> Self {
        self.starts_model_turn = true;
        self
    }

    /// Offer this command in the terminal UI alone ([`CommandScope::Tui`]).
    #[must_use]
    pub fn tui_only(mut self) -> Self {
        self.scope = CommandScope::Tui;
        self
    }

    /// Offer this command in the terminal UI and the desktop app, not over
    /// ACP ([`CommandScope::TuiAndApp`]).
    #[must_use]
    pub fn tui_and_app(mut self) -> Self {
        self.scope = CommandScope::TuiAndApp;
        self
    }

    #[must_use]
    pub fn matches(&self, verb: &str) -> bool {
        self.name.eq_ignore_ascii_case(verb)
            || self
                .aliases
                .iter()
                .any(|alias| alias.eq_ignore_ascii_case(verb))
    }
}

impl SlashCmd {
    #[must_use]
    pub fn matches(&self, verb: &str) -> bool {
        self.name.eq_ignore_ascii_case(verb)
            || self
                .aliases
                .iter()
                .any(|alias| alias.eq_ignore_ascii_case(verb))
    }
}

impl From<&SlashCmd> for SlashCommandSpec {
    fn from(command: &SlashCmd) -> Self {
        let mut spec =
            Self::new(command.name, command.desc).aliases(command.aliases.iter().copied());
        if let Some(hint) = command.input_hint {
            spec = spec.input_hint(hint);
        }
        if command.starts_model_turn {
            spec = spec.model_turn();
        }
        spec
    }
}

/// Result of a slash invocation. The capability returns *what it wants
/// done* — the CLI executes the side effect. Lets capabilities live in
/// a crate that doesn't depend on `cli` / `App`.
#[derive(Debug)]
pub enum SlashOutcome {
    /// Show a system message in scrollback.
    SysMsg(String),
    /// Send this text to the model as a chat turn.
    Chat(String),
    /// This capability does not handle this verb; try the next one (or
    /// fall through to the built-in dispatcher).
    Unhandled,
}

/// The slash commands a capability contributes and answers.
#[async_trait]
pub trait SlashCommands: Send + Sync {
    /// Slash commands this capability contributes to the palette. The
    /// CLI merges these with the built-in commands; the same capability
    /// receives the invocation via `handle_slash`.
    fn slash_commands(&self) -> &[SlashCmd] {
        &[]
    }

    /// Runtime command metadata in addition to [`Self::slash_commands`], for
    /// the session in `ctx`. Use this for command names discovered after
    /// startup or that depend on the session (its skills follow its profile).
    /// Frontends refresh this list whenever their command menus are rebuilt.
    fn dynamic_slash_commands(&self, _ctx: &CapabilityContext) -> Vec<SlashCommandSpec> {
        Vec::new()
    }

    /// Handle a slash invocation. `verb` is the bare verb (no leading
    /// slash). Default returns `Unhandled` so capabilities only need to
    /// override if they claimed verbs via `slash_commands`.
    async fn handle_slash(
        &self,
        _verb: &str,
        _arg: &str,
        _ctx: &CapabilityContext,
    ) -> SlashOutcome {
        SlashOutcome::Unhandled
    }
}
