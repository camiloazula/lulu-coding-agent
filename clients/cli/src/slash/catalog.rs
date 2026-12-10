//! The slash commands as the TUI lists and runs them: the builtin table
//! (`agent::commands::Builtin`, every frontend's) mapped to a handler and,
//! for `/expand` and `/keys`, its key, plus lookup.

use agent::{Builtin, CommandScope, SlashCommandSpec};

use crate::app::App;
use crate::keymap::Binding;

/// A command as the palette and the keys sheet list it: a builtin or one
/// the agent offers (a skill).
#[derive(Clone)]
pub(crate) struct Cmd {
    pub(crate) name: String,
    pub(crate) desc: String,
    pub(crate) usage: String,
    pub(crate) aliases: Vec<String>,
    /// The key that does the same, from the keymap (`ctrl+o` for `/expand`).
    pub(crate) shortcut: Option<Binding>,
    /// Words the `ctrl+k` palette also finds it by, besides its
    /// description's; never names it runs under (those are aliases).
    pub(crate) keywords: Vec<String>,
}

/// A builtin as the TUI runs it: the table's row ([`Builtin`]) with the
/// handler and the key the terminal gives it.
#[derive(Clone, Copy)]
pub(crate) struct BuiltinCommand {
    /// The table's row the words below come from.
    pub(crate) builtin: Builtin,
    pub(crate) name: &'static str,
    pub(crate) desc: &'static str,
    pub(crate) usage: &'static str,
    pub(crate) aliases: &'static [&'static str],
    /// The key that does the same; the palette and the keys sheet show it.
    pub(crate) shortcut: Option<Binding>,
    /// Words the `ctrl+k` palette also finds it by ([`Cmd::keywords`]).
    pub(crate) keywords: &'static [&'static str],
    /// The frontends that offer it: [`CommandScope::Tui`] for a command
    /// that acts on what the terminal draws, [`CommandScope::TuiAndApp`] for
    /// `/project`; ACP advertises neither.
    pub(crate) scope: CommandScope,
    pub(super) handler: BuiltinHandler,
}

/// What a builtin command does; `dispatch_builtin` runs it.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum BuiltinHandler {
    Archive,
    Aside,
    Capabilities,
    Clear,
    Compact,
    Context,
    Copy,
    Effort,
    Exit,
    Expand,
    Keys,
    Logger,
    Mcp,
    Mode,
    Model,
    Plugins,
    Profile,
    Project,
    Provider,
    Resume,
    Retry,
    Sandbox,
    Security,
    Settings,
    Skills,
    Status,
    Telemetry,
    Thinking,
    Title,
    Websearch,
}

impl BuiltinCommand {
    /// The table's row for `builtin`, with what the TUI adds: its handler
    /// and, for `/expand` and `/keys`, the keymap's key, so the two cannot
    /// drift.
    const fn of(builtin: Builtin) -> Self {
        let (handler, shortcut) = match builtin {
            Builtin::Archive => (BuiltinHandler::Archive, None),
            Builtin::Aside => (BuiltinHandler::Aside, None),
            Builtin::Capabilities => (BuiltinHandler::Capabilities, None),
            Builtin::Clear => (BuiltinHandler::Clear, None),
            Builtin::Compact => (BuiltinHandler::Compact, None),
            Builtin::Context => (BuiltinHandler::Context, None),
            Builtin::Copy => (BuiltinHandler::Copy, None),
            Builtin::Effort => (BuiltinHandler::Effort, None),
            Builtin::Exit => (BuiltinHandler::Exit, None),
            Builtin::Expand => (BuiltinHandler::Expand, Some(crate::keymap::DETAIL)),
            Builtin::Keys => (BuiltinHandler::Keys, Some(crate::keymap::KEYS_SHEET)),
            Builtin::Logger => (BuiltinHandler::Logger, None),
            Builtin::Mcp => (BuiltinHandler::Mcp, None),
            Builtin::Mode => (BuiltinHandler::Mode, None),
            Builtin::Model => (BuiltinHandler::Model, None),
            Builtin::Plugins => (BuiltinHandler::Plugins, None),
            Builtin::Profile => (BuiltinHandler::Profile, None),
            Builtin::Project => (BuiltinHandler::Project, None),
            Builtin::Provider => (BuiltinHandler::Provider, None),
            Builtin::Resume => (BuiltinHandler::Resume, None),
            Builtin::Retry => (BuiltinHandler::Retry, None),
            Builtin::Sandbox => (BuiltinHandler::Sandbox, None),
            Builtin::Security => (BuiltinHandler::Security, None),
            Builtin::Settings => (BuiltinHandler::Settings, None),
            Builtin::Skills => (BuiltinHandler::Skills, None),
            Builtin::Status => (BuiltinHandler::Status, None),
            Builtin::Telemetry => (BuiltinHandler::Telemetry, None),
            Builtin::Thinking => (BuiltinHandler::Thinking, None),
            Builtin::Title => (BuiltinHandler::Title, None),
            Builtin::Websearch => (BuiltinHandler::Websearch, None),
        };
        Self {
            builtin,
            name: builtin.name(),
            desc: builtin.description(),
            usage: match (builtin, builtin.usage()) {
                // The TUI's `/skills` text fills its sheet's filter; ACP's
                // `/skills` is the skills capability's own command, with
                // its own hint, so the SDK's entry names none.
                (Builtin::Skills, _) => "text",
                (_, Some(usage)) => usage,
                (_, None) => "",
            },
            aliases: builtin.aliases(),
            shortcut,
            keywords: builtin.keywords(),
            scope: builtin.scope(),
            handler,
        }
    }

    /// The command as every frontend's metadata states it, its scope too.
    pub(crate) fn spec(self) -> SlashCommandSpec {
        let mut spec = SlashCommandSpec::new(self.name, self.desc).aliases(self.aliases.to_vec());
        if !self.usage.is_empty() {
            spec = spec.input_hint(self.usage);
        }
        spec = match self.scope {
            CommandScope::Every => spec,
            CommandScope::Tui => spec.tui_only(),
            CommandScope::TuiAndApp => spec.tui_and_app(),
        };
        spec
    }

    fn palette_cmd(self) -> Cmd {
        Cmd {
            shortcut: self.shortcut,
            keywords: self.keywords.iter().map(ToString::to_string).collect(),
            ..Cmd::from(&self.spec())
        }
    }
}

impl From<&SlashCommandSpec> for Cmd {
    fn from(spec: &SlashCommandSpec) -> Self {
        Self {
            name: spec.name.clone(),
            desc: spec.description.clone(),
            usage: spec.input_hint.clone().unwrap_or_default(),
            aliases: spec.aliases.clone(),
            shortcut: None,
            keywords: Vec::new(),
        }
    }
}

impl Cmd {
    pub(crate) fn syntax(&self) -> String {
        if self.usage.is_empty() {
            format!("/{}", self.name)
        } else {
            format!("/{} [{}]", self.name, self.usage)
        }
    }

    /// The description as the palette and the keys sheet list it: the
    /// words, then the key that does the same, then the other names, each
    /// after ` · ` (`Open the last step in full… · ctrl+o`, `Every key and
    /// command · alias: /help`).
    pub(crate) fn listed_description(&self) -> String {
        let mut parts = vec![self.desc.clone()];
        parts.extend(self.shortcut.map(Binding::label));
        if !self.aliases.is_empty() {
            let aliases = self
                .aliases
                .iter()
                .map(|alias| format!("/{alias}"))
                .collect::<Vec<_>>()
                .join(", ");
            parts.push(format!("alias: {aliases}"));
        }
        parts.join(crate::format::FACT_SEPARATOR)
    }

    /// What the `ctrl+k` palette finds it by besides its names: the words
    /// of its description, then its keywords.
    pub(crate) fn search_words(&self) -> String {
        std::iter::once(self.desc.as_str())
            .chain(self.keywords.iter().map(String::as_str))
            .collect::<Vec<_>>()
            .join(" ")
    }
}

/// [`Builtin::ALL`], each row with its handler and key; the table's order
/// (alphabetical), so the palette renders in stable order.
const fn table() -> [BuiltinCommand; Builtin::ALL.len()] {
    let mut rows = [BuiltinCommand::of(Builtin::ALL[0]); Builtin::ALL.len()];
    let mut index = 1;
    while index < rows.len() {
        rows[index] = BuiltinCommand::of(Builtin::ALL[index]);
        index += 1;
    }
    rows
}

const TABLE: [BuiltinCommand; Builtin::ALL.len()] = table();

/// The builtin commands under their canonical names (§10), each with the
/// old names it keeps as aliases: `agent::commands::Builtin`'s table, with
/// the handler and key the TUI gives each. A command is a place or an
/// action, never a provider: a slot with alternatives (web search) has one
/// command. `slash/tests.rs` fails on a command that names one of them.
pub(crate) const COMMANDS: &[BuiltinCommand] = &TABLE;

pub(crate) fn palette(app: &App) -> Vec<Cmd> {
    let mut out: Vec<Cmd> = COMMANDS
        .iter()
        .copied()
        .map(BuiltinCommand::palette_cmd)
        .collect();
    for command in &app.settings.slash_commands {
        if is_builtin_verb(&command.name) {
            continue;
        }
        out.push(Cmd::from(command));
    }
    out.sort_by(|left, right| left.name.cmp(&right.name));
    out
}

pub(crate) fn is_builtin_verb(verb: &str) -> bool {
    builtin_for_verb(verb).is_some()
}

/// The TUI's row for the builtin `verb` names (by name or alias, with or
/// without the slash, in any case): the table finds the variant, the row
/// carries it.
pub(super) fn builtin_for_verb(verb: &str) -> Option<&'static BuiltinCommand> {
    // `TABLE` is `Builtin::ALL` row for row, and a variant's ordinal is its
    // index there (`agent::commands`' tests pin it).
    TABLE.get(Builtin::for_verb(verb)? as usize)
}

pub(crate) fn is_known_verb(app: &App, verb: &str) -> bool {
    if is_builtin_verb(verb) {
        return true;
    }
    let normalized = verb.trim().trim_start_matches('/').to_lowercase();
    !normalized.is_empty() && agent_command_for_verb(app, &normalized).is_some()
}

pub(crate) fn is_agent_verb(app: &App, verb: &str) -> bool {
    if is_builtin_verb(verb) {
        return false;
    }
    let normalized = verb.trim().trim_start_matches('/').to_lowercase();
    !normalized.is_empty() && agent_command_for_verb(app, &normalized).is_some()
}

/// Whether `verb` waits for the turn in flight: a builtin by its row's
/// `waits` flag (`/retry` starts a model turn, `/mcp` touches a connection
/// the turn may use), an agent command always.
pub(crate) fn requires_idle(app: &App, verb: &str) -> bool {
    builtin_for_verb(verb).is_some_and(|command| command.builtin.waits())
        || is_agent_verb(app, verb)
}

/// What the `/` palette lists (§9.13): with the input starting with `/`
/// and no space yet, the commands then the skills that the word after the
/// slash matches, best first ([`crate::panels::palette::matching`]).
/// Nothing while `esc` has closed the list at this text, or a sheet is
/// open over the input.
pub(crate) fn cmd_matches(app: &App) -> Vec<Cmd> {
    cmd_focus(app).0
}

/// [`cmd_matches`], and the index of the focused one: the input's
/// `palette_idx` counts the moves from where the focus starts, on the
/// command the word names exactly, else the best match
/// ([`crate::panels::palette::matching_focused`]).
pub(crate) fn cmd_focus(app: &App) -> (Vec<Cmd>, usize) {
    let Some(query) = command_query(app) else {
        return (vec![], 0);
    };
    let commands = palette(app);
    let entries = crate::panels::palette::command_entries(&commands, true);
    let (rows, first) = crate::panels::palette::matching_focused(&entries, query);
    let matches: Vec<Cmd> = rows
        .iter()
        .filter_map(|row| {
            commands
                .iter()
                .find(|command| row.id.strip_prefix('/') == Some(command.name.as_str()))
        })
        .cloned()
        .collect();
    let focus = crate::panels::palette::moved_focus(first, app.composer.palette_idx, matches.len());
    (matches, focus)
}

/// The word the `/` palette matches: what follows the slash, while the
/// input starts with one, holds no space and nothing hides the list.
pub(crate) fn command_query(app: &App) -> Option<&str> {
    let query = agent::commands::typed_verb(&app.composer.input_buf)?;
    if app.lists_closed() || app.panel.is_open() {
        return None;
    }
    Some(query)
}

pub(super) fn agent_command_for_verb<'a>(app: &'a App, verb: &str) -> Option<&'a SlashCommandSpec> {
    app.settings
        .slash_commands
        .iter()
        .find(|command| command.matches(verb))
}
