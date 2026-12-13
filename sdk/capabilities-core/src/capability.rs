//! Capability contract and metadata validation.

use crate::lifecycle::{SessionEndReason, SessionSource};
use crate::{
    CapabilityContext, CapabilityResources, CodeIntelligence, HistoryMaintainer, LiveSetting,
    OutputVerdict, PluginMcpServers, PluginSkillRoots, RequestEdit, SessionMemory, Shell, SlashCmd,
    SlashCommandSpec, SlashOutcome, StatusRow, ToolGate, WorkingSet,
};
use async_trait::async_trait;
use config::Config;
use model::Tool;
use serde_json::Value;
use std::path::PathBuf;
use std::sync::Arc;

/// A step of the agent's workflow, the place in the system prompt where a
/// capability's guidance about its tools goes: the step in which the model
/// uses them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WorkflowStep {
    /// Look before answering or changing anything: read, search, map.
    Inspect,
    /// Change files.
    Modify,
    /// Run builds, tests and scripts.
    Test,
    /// Say what was done and what the verification showed.
    Report,
}

impl WorkflowStep {
    /// Every step, in workflow order.
    pub const ALL: [Self; 4] = [Self::Inspect, Self::Modify, Self::Test, Self::Report];

    /// The slot name the base instructions mark this step's place with:
    /// `{{inspect}}`, `{{modify}}`, `{{test}}`, `{{report}}`.
    #[must_use]
    pub fn marker(self) -> &'static str {
        match self {
            Self::Inspect => "{{inspect}}",
            Self::Modify => "{{modify}}",
            Self::Test => "{{test}}",
            Self::Report => "{{report}}",
        }
    }
}

/// Where an instruction sits among the others of its workflow step: the
/// reading order is the capability's to claim, not the registration order's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub enum Position {
    /// Before the others: what the step starts with.
    First,
    /// Registration order, between the first and the last.
    #[default]
    Middle,
    /// After the others: how to read what the step produced.
    Last,
}

/// Guidance a capability contributes to the system prompt: text for one
/// workflow step, about the tools of that capability only (see
/// [`Capability::instructions`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Instruction {
    pub step: WorkflowStep,
    pub text: String,
    pub position: Position,
}

impl Instruction {
    #[must_use]
    pub fn new(step: WorkflowStep, text: impl Into<String>) -> Self {
        Self {
            step,
            text: text.into(),
            position: Position::Middle,
        }
    }

    /// Place this instruction before the others of its step.
    #[must_use]
    pub fn first(mut self) -> Self {
        self.position = Position::First;
        self
    }

    /// Place this instruction after the others of its step.
    #[must_use]
    pub fn last(mut self) -> Self {
        self.position = Position::Last;
        self
    }

    /// One instruction per non-empty line of `text`, all for `step`: a prompt
    /// file with a line per rule becomes a bullet per rule.
    #[must_use]
    pub fn lines(step: WorkflowStep, text: &str) -> Vec<Self> {
        text.lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .map(|line| Self::new(step, line))
            .collect()
    }
}

/// Capability typing: capabilities of the same `Slot(s)` are
/// mutually-exclusive — exactly one is loaded per session (the user
/// picks via `/capabilities`). `Open` capabilities coexist freely, while
/// `Mandatory` capabilities are loaded regardless of user toggles.
///
/// Slot identifiers are `&'static str`: all slots are known at compile
/// time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CapabilityKind {
    /// Always loaded; not affected by `capabilities_active` or per-capability
    /// toggles. Use only for structural safety barriers.
    Mandatory,
    /// Mutex slot. e.g. `Slot("sandbox")` — one sandbox backend active
    /// per session: local, docker, remote, etc.
    Slot(&'static str),
    /// No mutex; coexists with everything. Default for most capabilities.
    Open,
}

/// The group a frontend lists a capability under (the TUI's Capabilities
/// tab, ACP's capability table), in [`Self::ALL`]'s order. A capability
/// names its own ([`Capability::group`]); no frontend keeps a table of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CapabilityGroup {
    /// What every turn rests on: files and shell, the approval gate, and
    /// the checks on what goes to and comes from the model.
    Core,
    /// What the model is told: the workspace, the session's memory, and
    /// compaction.
    Context,
    /// Tools beyond files and shell.
    Tools,
    /// The web: search and fetch.
    Web,
}

impl CapabilityGroup {
    /// Every group, in the order frontends list them.
    pub const ALL: [Self; 4] = [Self::Core, Self::Context, Self::Tools, Self::Web];

    /// The group's heading.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Core => "Core",
            Self::Context => "Context",
            Self::Tools => "Tools",
            Self::Web => "Search and web",
        }
    }
}

/// The editor shape and validation rule for a capability-owned setting.
///
/// Settings remain serialized as JSON in [`Config`], but frontends consume
/// this type instead of guessing a key's meaning from its name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CapabilitySettingKind {
    Text,
    PositiveInteger,
    Boolean,
}

/// A typed default value for a [`CapabilitySetting`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CapabilitySettingDefault {
    Text(&'static str),
    PositiveInteger(u64),
    Boolean(bool),
}

impl CapabilitySettingDefault {
    #[must_use]
    pub fn to_json(self) -> Value {
        match self {
            Self::Text(value) => Value::String(value.to_string()),
            Self::PositiveInteger(value) => Value::Number(value.into()),
            Self::Boolean(value) => Value::Bool(value),
        }
    }

    #[must_use]
    pub fn display(self) -> String {
        match self {
            Self::Text(value) => value.to_string(),
            Self::PositiveInteger(value) => value.to_string(),
            Self::Boolean(value) => value.to_string(),
        }
    }
}

/// Frontend-neutral metadata for one capability configuration value.
///
/// The descriptor owns the canonical key, type, default, sensitivity, and
/// label. Capability UIs should enumerate these descriptors rather than
/// duplicating configuration keys or deciding how values are parsed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CapabilitySetting {
    key: &'static str,
    label: &'static str,
    kind: CapabilitySettingKind,
    default: CapabilitySettingDefault,
    sensitive: bool,
    materialize_empty: bool,
    /// Largest value a [`CapabilitySettingKind::PositiveInteger`] accepts.
    max: Option<u64>,
}

impl CapabilitySetting {
    #[must_use]
    pub const fn text(
        key: &'static str,
        label: &'static str,
        default: &'static str,
        sensitive: bool,
    ) -> Self {
        Self {
            key,
            label,
            kind: CapabilitySettingKind::Text,
            default: CapabilitySettingDefault::Text(default),
            sensitive,
            materialize_empty: false,
            max: None,
        }
    }

    #[must_use]
    pub const fn positive_integer(key: &'static str, label: &'static str, default: u64) -> Self {
        Self {
            key,
            label,
            kind: CapabilitySettingKind::PositiveInteger,
            default: CapabilitySettingDefault::PositiveInteger(default),
            sensitive: false,
            materialize_empty: false,
            max: None,
        }
    }

    /// A positive integer whose absence means "use the logical default".
    /// Default materialization preserves that distinction with an empty config
    /// value, matching optional numeric settings in existing config files.
    #[must_use]
    pub const fn optional_positive_integer(
        key: &'static str,
        label: &'static str,
        default: u64,
    ) -> Self {
        Self {
            key,
            label,
            kind: CapabilitySettingKind::PositiveInteger,
            default: CapabilitySettingDefault::PositiveInteger(default),
            sensitive: false,
            materialize_empty: true,
            max: None,
        }
    }

    #[must_use]
    pub const fn boolean(key: &'static str, label: &'static str, default: bool) -> Self {
        Self {
            key,
            label,
            kind: CapabilitySettingKind::Boolean,
            default: CapabilitySettingDefault::Boolean(default),
            sensitive: false,
            materialize_empty: false,
            max: None,
        }
    }

    #[must_use]
    pub const fn key(self) -> &'static str {
        self.key
    }

    #[must_use]
    pub const fn label(self) -> &'static str {
        self.label
    }

    #[must_use]
    pub const fn kind(self) -> CapabilitySettingKind {
        self.kind
    }

    #[must_use]
    pub const fn default(self) -> CapabilitySettingDefault {
        self.default
    }

    #[must_use]
    pub const fn sensitive(self) -> bool {
        self.sensitive
    }

    /// Cap a [`CapabilitySettingKind::PositiveInteger`] setting: input above
    /// `max` is rejected by [`CapabilitySetting::normalize_input`].
    #[must_use]
    pub const fn with_max(mut self, max: u64) -> Self {
        self.max = Some(max);
        self
    }

    /// The largest value the setting accepts, when it has a cap.
    #[must_use]
    pub const fn max(self) -> Option<u64> {
        self.max
    }

    #[must_use]
    pub fn default_config_value(self) -> Value {
        if self.materialize_empty {
            Value::String(String::new())
        } else {
            self.default.to_json()
        }
    }

    /// Normalize a stored JSON value for display/editing. Invalid values are
    /// treated as absent so the declared default remains effective.
    #[must_use]
    pub fn value_text(self, value: &Value) -> Option<String> {
        match self.kind {
            CapabilitySettingKind::Text => value.as_str().map(ToString::to_string),
            CapabilitySettingKind::PositiveInteger => match value {
                Value::Number(number) => number.as_u64().filter(|value| *value > 0),
                Value::String(value) => value.trim().parse::<u64>().ok().filter(|value| *value > 0),
                _ => None,
            }
            .map(|value| value.to_string()),
            CapabilitySettingKind::Boolean => match value {
                Value::Bool(value) => Some(value.to_string()),
                Value::String(value) if value.eq_ignore_ascii_case("true") => {
                    Some("true".to_string())
                }
                Value::String(value) if value.eq_ignore_ascii_case("false") => {
                    Some("false".to_string())
                }
                _ => None,
            },
        }
    }

    /// Normalize text entered by a frontend into the setting's JSON type.
    ///
    /// `Ok(None)` is a deliberate clear: empty input for a non-text setting
    /// means "use the declared default", so a caller removes the stored value.
    /// Input the setting refuses is an `Err` naming why, and a caller keeps
    /// what is stored.
    ///
    /// # Errors
    ///
    /// [`SettingInputError::PositiveInteger`] for text that is not a whole
    /// number from 1 up to the setting's `max`, [`SettingInputError::Boolean`]
    /// for a boolean that is not `true` or `false`.
    pub fn normalize_input(self, input: &str) -> Result<Option<Value>, SettingInputError> {
        let input = input.trim();
        if input.is_empty() && self.kind != CapabilitySettingKind::Text {
            return Ok(None);
        }
        match self.kind {
            CapabilitySettingKind::Text => Ok(Some(Value::String(input.to_string()))),
            CapabilitySettingKind::PositiveInteger => input
                .parse::<u64>()
                .ok()
                .filter(|value| *value > 0 && self.max.is_none_or(|max| *value <= max))
                .map(|value| Some(Value::Number(value.into())))
                .ok_or(SettingInputError::PositiveInteger { max: self.max }),
            CapabilitySettingKind::Boolean => {
                if input.eq_ignore_ascii_case("true") {
                    Ok(Some(Value::Bool(true)))
                } else if input.eq_ignore_ascii_case("false") {
                    Ok(Some(Value::Bool(false)))
                } else {
                    Err(SettingInputError::Boolean)
                }
            }
        }
    }
}

/// Why a setting refused the text a frontend entered. Its `Display` is the
/// reason every frontend shows after the setting's label (`must be between 1
/// and 20`), so the words are written once.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingInputError {
    /// Not a whole number from 1 (up to `max`, when the setting has a cap).
    PositiveInteger { max: Option<u64> },
    /// Neither `true` nor `false`.
    Boolean,
}

impl std::fmt::Display for SettingInputError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::PositiveInteger { max: Some(max) } => write!(f, "must be between 1 and {max}"),
            Self::PositiveInteger { max: None } => f.write_str("must be a whole number from 1"),
            Self::Boolean => f.write_str("must be true or false"),
        }
    }
}

impl std::error::Error for SettingInputError {}

/// A capability can add tools, modify requests, react to responses,
/// and contribute slash commands.
///
/// # Hook ordering
///
/// Every hook is fired by one dispatcher (`agent::CapabilitySet`), which
/// owns the policy below. Registration order (the order capabilities are
/// discovered and handed to the agent) is the only order in which hooks run
/// one after another; no capability can reorder itself or its peers. Every
/// hook in the table is panic-isolated: a panic is caught, logged, and
/// treated as the fail-safe value in the last column.
///
/// | Hook | Order | How results combine | A panic counts as |
/// |---|---|---|---|
/// | [`before_turn`](Self::before_turn) | registration | first `Err` aborts the turn; later capabilities are not started | `Err` |
/// | [`before_request`](Self::before_request) | registration | pipeline: each edits the same working copy and sees earlier edits | no-op |
/// | [`before_tool`](Self::before_tool), [`before_tool_interactive`](Self::before_tool_interactive), [`before_tool_egress`](Self::before_tool_egress) | phase, then registration | all capabilities finish one phase before the next starts; the first `Deny` or `Defer` wins and stops every phase (`Defer` ends the run with the call deferred; nothing after it in the batch runs or is gated, and each later call is listed with it, except one the caller denied, which gets its refusal); `Allow` authorizes; egress runs only for read-only or authorized calls; if nobody decides, read-only runs and writable is denied; when any `before_tool` gate changed the arguments, the whole `before_tool` phase runs once more on the new ones, and a change in that second pass denies the call | `Deny` (the gate failed; the call does not run) |
/// | [`after_tool`](Self::after_tool) | registration | pipeline over the same result | no-op |
/// | [`tool_hooks_skip`](Self::tool_hooks_skip) | registration | any `true` leaves a `bash` line that only reads a file as the model made it; asked once per such call, before it is rerouted to `read` | `true` (not rerouted) |
/// | [`before_finish`](Self::before_finish) | registration | first `Retry` wins; later validators are not asked | `Accept` |
/// | [`after_finish`](Self::after_finish) | registration | pipeline over the accepted text answer, after every `before_finish` | no-op |
/// | [`finish_note`](Self::finish_note) | registration | each note is added under the accepted text answer, after every `after_finish`, as text the answer streams | no note |
/// | [`after_turn`](Self::after_turn) | **reverse** registration | every capability runs exactly once, on every exit path | no-op |
/// | [`reset_session`](Self::reset_session), [`shutdown`](Self::shutdown) | concurrent | each bounded by a 20 s deadline; a timeout cancels that hook only; `reset_session` is told its [`SessionSource`], `shutdown` its [`SessionEndReason`] | no-op |
/// | [`slash_commands`](Self::slash_commands), [`dynamic_slash_commands`](Self::dynamic_slash_commands) | registration | concatenated, every static listing before every dynamic one; also consulted to route a verb | no commands |
/// | [`handle_slash`](Self::handle_slash) | one target | a static verb on any capability beats every dynamic verb; otherwise first registered wins | an error naming the capability and verb |
/// | [`status_rows`](Self::status_rows) | registration | concatenated into one `/status` section | no rows |
/// | [`live_settings`](Self::live_settings) | registration | concatenated; the first declaration of a name owns it | no settings |
#[async_trait]
pub trait Capability: Send + Sync + 'static {
    fn name(&self) -> &str;

    /// The capability's kind — defaults to `Open` (coexists freely).
    /// Override to `Slot(name)` for swappable backends.
    fn kind(&self) -> CapabilityKind {
        CapabilityKind::Open
    }

    /// What the capability does, in one short line frontends show beside its
    /// [`display_name`](Self::display_name) (`Files and shell`): sentence
    /// case, no full stop.
    fn description(&self) -> &'static str {
        ""
    }

    /// The short name frontends show for it (`io`, `web fetch`): lower
    /// case, words apart, a product's own name as it spells it
    /// (`GitHub`). Its [`name`](Self::name) by default. Frontends take
    /// it from here and never map a capability's id to a name themselves.
    fn display_name(&self) -> &str {
        self.name()
    }

    /// The group frontends list it under; [`CapabilityGroup::Tools`] by
    /// default.
    fn group(&self) -> CapabilityGroup {
        CapabilityGroup::Tools
    }

    /// Locked capabilities are always loaded and are shown as non-actionable in
    /// capability-management UIs.
    fn locked(&self) -> bool {
        matches!(self.kind(), CapabilityKind::Mandatory)
    }

    /// Apply the current merged runtime config to any live state this
    /// capability owns. Called by the framework after discovery on initial
    /// build and every config-driven rebuild. Live switch paths may still call
    /// capability-specific setters directly between rebuilds.
    ///
    /// Only loaded capabilities are configured. When a rebuild removes one,
    /// the bundle releases its resources through [`Capability::shutdown`].
    /// This synchronous method must not block on network/process startup; it
    /// may schedule tracked, generation-guarded background discovery. Never
    /// spawn untracked teardown work from this method.
    fn configure(&self, _cfg: &Config) {}

    /// Reset per-session process state when the agent starts or loads a
    /// session. Resets run concurrently across capabilities. The bundle's
    /// dispatcher awaits every reset up to its bounded lifecycle deadline
    /// (20 s per capability) before the session boundary is published. A timeout is logged and
    /// the boundary proceeds, so implementations must synchronously disarm new
    /// work before any potentially slow await. Default no-op for stateless
    /// capabilities.
    ///
    /// `source` says what opened the boundary: [`SessionSource::Resume`] when
    /// a saved session is loaded, [`SessionSource::New`] for every other
    /// boundary (the agent starting, a new or cleared session).
    async fn reset_session(&self, _source: SessionSource) {}

    /// Release long-lived resources owned by this capability. The bundle's
    /// dispatcher calls this when a rebuild removes the capability and again
    /// during process shutdown, concurrently across capabilities, with a
    /// bounded deadline (20 s per capability). A timed-out hook is
    /// cancelled and teardown proceeds best-effort; implementations must disarm
    /// new work before slow cleanup and must be idempotent. Keeping teardown
    /// separate from synchronous [`Capability::configure`] lets subprocess
    /// and network resources close deterministically without blocking
    /// a bundle construction thread or spawning an untracked cleanup task.
    ///
    /// `reason` says which boundary the dispatcher is closing:
    /// [`SessionEndReason::BundleRebuild`] when a rebuild retires the
    /// capability, [`SessionEndReason::AgentShutdown`] for every other.
    async fn shutdown(&self, _reason: SessionEndReason) {}

    /// Guidance contributed to the agent's system prompt, one [`Instruction`]
    /// per workflow step in which the model uses this capability's tools.
    /// Only about this capability's own tools: the base instructions name none,
    /// so a capability that is off leaves nothing behind. Say a fact once; a
    /// tool description already says what its tool does. Empty when the tool
    /// descriptions suffice.
    fn instructions(&self) -> Vec<Instruction> {
        Vec::new()
    }

    /// Workspace roots this capability anchors, when it is the active
    /// sandbox-style backend. Bundle assembly rejects more than one loaded
    /// contributor, then injects the sole value into [`CapabilityResources`].
    /// Capability constructors must remain side-effect-free because discovery
    /// also runs for listings and rebuild candidates.
    fn workspace_dirs(&self) -> Option<Vec<PathBuf>> {
        None
    }

    /// Code-intelligence implementation supplied by this capability. The
    /// active I/O backend contributes it; peer capabilities consume it through
    /// [`Capability::bind_resources`] instead of depending on that backend's
    /// concrete crate.
    fn code_intelligence(&self) -> Option<Arc<dyn CodeIntelligence>> {
        None
    }

    /// The record of the files this session's tools wrote, supplied by the
    /// active I/O backend. A frontend asks it through
    /// [`crate::WorkingSet`] what changed and to revert a file.
    fn working_set(&self) -> Option<Arc<dyn WorkingSet>> {
        None
    }

    /// The shell this capability runs commands in, supplied by the active I/O
    /// backend. A frontend runs one command in it through [`crate::Shell`]
    /// (the SDK asks the permission gate first, as for a `bash` call).
    fn shell(&self) -> Option<Arc<dyn Shell>> {
        None
    }

    /// Session memory supplied by this capability: session identity, the
    /// transcript store, and the on-disk session layout. The memory capability
    /// contributes it; bundle assembly rejects a second contributor, and peers
    /// reach it through [`CapabilityResources`] or
    /// [`SessionScope::memory`](crate::SessionScope::memory).
    fn session_memory(&self) -> Option<Arc<dyn SessionMemory>> {
        None
    }

    /// The skill roots the plugins add, supplied by the plugins capability.
    /// The skills capability reads them through [`CapabilityResources`] so
    /// neither crate depends on the other. Bundle assembly rejects a second
    /// contributor. Default: `None`.
    fn plugin_skill_roots(&self) -> Option<Arc<dyn PluginSkillRoots>> {
        None
    }

    /// The MCP servers the plugins add, supplied by the plugins capability.
    /// The MCP capability reads them through [`CapabilityResources`] so neither
    /// crate depends on the other. Bundle assembly rejects a second
    /// contributor. Default: `None`.
    fn plugin_mcp_servers(&self) -> Option<Arc<dyn PluginMcpServers>> {
        None
    }

    /// The plugins' claims on the canonical tool names, supplied by the
    /// plugins capability: bundle assembly withholds any tool of a
    /// canonical name no plugin owns, and `/websearch` lists and switches the claimants,
    /// without either depending on that crate. Default: `None`.
    fn tool_claims(&self) -> Option<Arc<dyn crate::ToolClaims>> {
        None
    }

    /// Inject typed resources collected from the complete loaded capability
    /// set. Called during bundle assembly before [`Capability::configure`].
    /// Stateless capabilities can keep the default no-op.
    fn bind_resources(&self, _resources: &CapabilityResources) {}

    /// Tools this capability contributes. Each [`Tool`] carries its own schema
    /// (name + description + parameters) alongside its Rust handler. Built by
    /// hand or, more usually, via the `#[tool]` macro.
    fn tools(&self) -> Vec<Tool<CapabilityContext>> {
        vec![]
    }

    /// A value that differs whenever the set [`Self::tools`] returns would
    /// differ. A capability whose tools are found after `configure` returned
    /// (an MCP server's, discovered in the background) changes it when they
    /// land, so the agent can see the tool list it built is out of date and
    /// rebuild it before the next turn, never during one. The value is opaque:
    /// only equality with an earlier reading means anything. Must be cheap and
    /// must not block. Default: `0`, a tool set that never changes.
    fn tools_generation(&self) -> u64 {
        0
    }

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

    /// Rows this capability contributes to the `/status` report, shown under
    /// one "Capabilities" section. `ctx` is a detached, out-of-turn context
    /// carrying the live model, provider, session id, and session state.
    /// Must be cheap and must not block: `/status` is answered mid-turn.
    fn status_rows(&self, _ctx: &CapabilityContext) -> Vec<StatusRow> {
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

    // --- Lifecycle hooks ---------------------------------------------------
    //
    // The agent run loop fires these at fixed points in a turn, in the order
    // documented under "Hook ordering" on this trait. Each is defaulted so an
    // existing capability that doesn't care is unaffected. The naming is a
    // strict `before_`/`after_` convention keyed to the three nested scopes
    // (turn → request → tool), so a hook's position in the turn is unambiguous.

    /// Open per-turn resources before the first model request of the turn
    /// (a network/MCP/sandbox session, an HTTP pool). Returning `Err` aborts
    /// the turn cleanly instead of letting every tool error lazily. Paired with
    /// [`Capability::after_turn`]. Default: no-op.
    async fn before_turn(&self, _ctx: &CapabilityContext) -> Result<(), String> {
        Ok(())
    }

    /// Tear down what [`Capability::before_turn`] opened. Capabilities are torn
    /// down in reverse registration order, mirroring `before_turn`. Runs on EVERY
    /// turn-exit path — normal completion, error, and task cancellation —
    /// exactly once per turn, including a turn whose `before_turn` failed
    /// partway, so it must tolerate finding nothing to tear down. Cancellation registers
    /// the hook with the run's cleanup tracker; the agent awaits that boundary
    /// before starting another turn or shutting capabilities down. Scope
    /// per-turn resources by the supplied turn/session identity. Default:
    /// no-op.
    async fn after_turn(&self, _ctx: &CapabilityContext) {}

    /// Edit the messages / system text / tool list sent to the model for THIS
    /// request, through the bounded [`RequestEdit`] facade — a throwaway
    /// per-request working copy, never the durable history. Runs before every
    /// model request, so it is re-evaluated each iteration: the home for
    /// per-turn prompt injection, per-step tool filtering, transient
    /// request-copy trimming, and outgoing redaction.
    ///
    /// Durable compaction — rewriting the *stored* conversation — is NOT done
    /// here (edits to the working copy are discarded after the request). It goes
    /// through the capability-owned [`Capability::history_maintainer`] API,
    /// which rewrites the session-memory store. Keeping this hook request-only
    /// is also what makes a dry run (e.g. `/context`) safe. Default: no-op.
    async fn before_request(&self, _ctx: &CapabilityContext, _edit: &mut RequestEdit<'_>) {}

    /// Pure gate phase for a tool call before it is dispatched: inspect it,
    /// rewrite its `args` in place, or veto it without prompting or making
    /// network calls. Every capability sees every call (it self-filters by
    /// `name`); the run loop combines the [`ToolGate`] verdicts. Receives the
    /// tool's `read_only` bit so a gate can decide without its own tool registry.
    /// Default: [`ToolGate::Proceed`] (abstain).
    async fn before_tool(
        &self,
        _ctx: &CapabilityContext,
        _name: &str,
        _read_only: bool,
        _args: &mut Value,
    ) -> ToolGate {
        ToolGate::Proceed
    }

    /// Interactive approval gate phase. Runs only after every pure gate has
    /// abstained or allowed, so deterministic denies can block a call before
    /// the user is prompted. A gate that needs the user and finds no channel
    /// to reach them answers [`ToolGate::Defer`]; in a resumed run the
    /// caller's answer arrives as [`CallScope::decision`](crate::CallScope::decision).
    /// Default: [`ToolGate::Proceed`] (abstain).
    async fn before_tool_interactive(
        &self,
        _ctx: &CapabilityContext,
        _name: &str,
        _read_only: bool,
        _args: &mut Value,
    ) -> ToolGate {
        ToolGate::Proceed
    }

    /// Egress gate phase. Runs after a read-only call has passed pure gates, or
    /// after a writable call has been authorized by the interactive phase.
    /// Network-backed checks that should never preempt deterministic local
    /// denies belong here. Default: [`ToolGate::Proceed`] (abstain).
    async fn before_tool_egress(
        &self,
        _ctx: &CapabilityContext,
        _name: &str,
        _read_only: bool,
        _args: &mut Value,
    ) -> ToolGate {
        ToolGate::Proceed
    }

    /// Whether a call the harness would send to the tool `to` in place of the
    /// tool `from` (a `bash` line that only reads one file, served by `read`)
    /// would miss a tool hook of this capability that the call as the model
    /// made it would meet: a hook that is asked about `from` and not about
    /// `to` (a plugin's `matcher: "bash"` guarding shell lines). The harness
    /// then leaves the call as the model made it. Default: `false`, no tool
    /// hook of this capability tells the two apart.
    async fn tool_hooks_skip(&self, _ctx: &CapabilityContext, _from: &str, _to: &str) -> bool {
        false
    }

    /// Transform or observe a tool's result before it enters history and the
    /// model's next turn (redact secrets, attach provenance, summarize a large
    /// body, or accumulate an evidence ledger of what the run has observed).
    /// Receives the *effective* `args` the tool ran with (after any
    /// `before_tool` rewrite) so a grounding/observation hook can correlate the
    /// call's inputs with its result without re-parsing the envelope. Mutate
    /// `result` in place to annotate it; this hook cannot veto (use
    /// [`Capability::before_tool`] to block, [`Capability::before_finish`] to
    /// bounce the final answer). Default: no-op.
    async fn after_tool(
        &self,
        _ctx: &CapabilityContext,
        _name: &str,
        _args: &Value,
        _result: &mut String,
    ) {
    }

    /// Validate the final answer before the turn is allowed to finish.
    /// [`OutputVerdict::Retry`] sends the model back for another pass (bounded
    /// by a per-run budget in the loop). Default: [`OutputVerdict::Accept`].
    async fn before_finish(&self, _ctx: &CapabilityContext, _output: &str) -> OutputVerdict {
        OutputVerdict::Accept
    }

    /// Tidy the final text answer once it is accepted: after every
    /// [`Capability::before_finish`] (and the run loop's stall checks) has
    /// judged the raw reply, never before. Mutate `answer` in place; what it
    /// leaves is the run's output and the answer a session saves. It cannot
    /// veto. A structured (`_return_output`) answer is data and never reaches
    /// it. Default: no-op.
    async fn after_finish(&self, _ctx: &CapabilityContext, _answer: &mut String) {}

    /// A note the harness adds under the accepted text answer, in its own
    /// words: `answer` is the answer as [`Capability::after_finish`] left it,
    /// and what this returns goes after it, on a paragraph of its own, in the
    /// streamed text and in the output the session saves, so the person reads
    /// it where the answer ends. It runs after every `after_finish`, so no
    /// tidy pass or plugin can rewrite it, and it cannot veto or change the
    /// answer. For what the answer should not be left saying and that the
    /// model has already been asked about (a check that bounces once and then
    /// lets the answer stand). A structured answer never reaches it. Default:
    /// no note.
    async fn finish_note(&self, _ctx: &CapabilityContext, _answer: &str) -> Option<String> {
        None
    }

    /// Contribute a [`HistoryMaintainer`] that rewrites the durable
    /// conversation in the session-memory store when it grows too long — a
    /// typed-resource contributor, exactly parallel to
    /// [`Capability::workspace_dirs`]. The bundle rejects more than one loaded
    /// contributor, and the agent triggers the sole value at safe lifecycle
    /// points (manual `/compact`, and after a settled turn). All compaction
    /// policy — the auto-threshold, result acceptance, failure wording, and
    /// no-op behavior — and the store read-modify-write live in the
    /// maintainer, not the agent. Default: `None`.
    fn history_maintainer(&self) -> Option<Arc<dyn HistoryMaintainer>> {
        None
    }

    /// Typed setting metadata consumed by configuration frontends. Keeping
    /// this beside the capability prevents labels, config keys, defaults, and
    /// sensitivity rules from drifting between ACP and the TUI.
    fn settings(&self) -> &'static [CapabilitySetting] {
        &[]
    }

    /// The live settings this capability owns: values a user changes during
    /// a session, per session, read back from
    /// [`SessionScope::state`](crate::SessionScope::state) (see [`LiveSetting`]). Each
    /// default comes from the config applied in [`Capability::configure`].
    /// The SDK declares its own first (the agent's `effort`), and the first
    /// declaration of a name owns it.
    /// Default: none.
    fn live_settings(&self) -> Vec<LiveSetting> {
        Vec::new()
    }

    /// This capability's own config keys + default values, materialized into
    /// `capabilities.<name>.configurations` at boot (see [`crate::materialize_defaults`]).
    /// Default: no config. A capability that owns settings (e.g. permission's
    /// `mode`, thinking's `depth`/`display`) returns them here so the defaults
    /// live with the capability rather than scattered as hard-coded fallbacks.
    fn default_config(&self) -> serde_json::Map<String, Value> {
        self.settings()
            .iter()
            .map(|setting| (setting.key().to_string(), setting.default_config_value()))
            .collect()
    }
}

// A discovered capability is just its trait object — `Arc<dyn Capability>`.
// There is no separate "loaded" wrapper: the trait already provides name/kind/
// description/tools/etc., and capability construction is infallible today, so
// nothing needs to model a failed load. (If a fallible backend — docker/remote/
// MCP — ever lands, model that as a `Result` at the discovery boundary, not a
// snapshot wrapper.)

/// Validate that every tool carries a non-empty description and that every
/// JSON-schema parameter does too. The `#[tool]` macro enforces the *tool*-level
/// name + description at compile time, but it can't see inside the args struct —
/// so a parameter whose schema has no description (a proxy tool's server schema that
/// omits one) would silently ship undocumented to the model. Tools whose arguments derive `ToolArgs`
/// cannot reach this: the derive rejects a field without `#[field(description)]`. Agent assembly
/// also debug-asserts this over the final loaded tool set; the per-crate tests
/// remain because they point the failure at the owning capability before a full
/// bundle is assembled. Returns the first problem found, or `Ok(())` when all
/// tool + parameter descriptions are present.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub fn check_tool_metadata(tools: &[Tool<CapabilityContext>]) -> Result<(), String> {
    for t in tools {
        if t.def.description.trim().is_empty() {
            return Err(format!("tool '{}' has an empty description", t.def.name));
        }
        let Some(props) = t
            .def
            .parameters
            .get("properties")
            .and_then(|v| v.as_object())
        else {
            continue;
        };
        for (field, schema) in props {
            let has_desc = schema
                .get("description")
                .and_then(|d| d.as_str())
                .is_some_and(|s| !s.trim().is_empty());
            if !has_desc {
                return Err(format!(
                    "tool '{}' parameter '{}' has no description",
                    t.def.name, field
                ));
            }
        }
    }
    Ok(())
}

/// Validate that every tool declares how a person sees its calls (design
/// spec §9.6): a display whose verb is one word in sentence case (`Read`,
/// `Map`; never an id like `repo_map`), and whose target reads only
/// arguments the tool's schema has. Each capability's metadata test runs
/// it over its tools, and the `lulu` binary over every tool it registers;
/// agent assembly does not, so a tool built by hand without a display still
/// loads (its name made readable stands in). Returns the first problem.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub fn check_tool_display(tools: &[Tool<CapabilityContext>]) -> Result<(), String> {
    for t in tools {
        let name = &t.def.name;
        let Some(display) = &t.def.display else {
            return Err(format!("tool '{name}' declares no display verb"));
        };
        if !model::tool_display::is_one_word_verb(&display.verb) {
            return Err(format!(
                "tool '{name}' has the verb '{}': one word in sentence case, with no `_` or `-`",
                display.verb
            ));
        }
        let properties = t
            .def
            .parameters
            .get("properties")
            .and_then(Value::as_object);
        for key in display
            .argument_keys()
            .map_err(|problem| format!("tool '{name}': {problem}"))?
        {
            if !properties.is_some_and(|props| props.contains_key(key)) {
                return Err(format!(
                    "tool '{name}' shows the argument '{key}', which its schema lacks"
                ));
            }
        }
    }
    Ok(())
}
