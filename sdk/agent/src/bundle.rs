use crate::{
    runtime::{CapabilitySet, Runner},
    session_states::SessionStates,
    status_report::StatusReport,
    system_prompt::compose_system_prompt,
};
use capabilities_core::plugin_wire::SessionSource;
use capabilities_core::{CanonicalTool, ChangedFile, FileSides};
use capabilities_core::{
    CapabilityContext, CapabilityResources, CodeIntelligence, HistoryMaintainer, LiveSetting,
    Registry, SessionMemory, SessionState, SlashCommandSpec, SlashOutcome, StatusRow, WorkingSet,
    WorkingSetError,
};
use config::credentials::CredentialStore;
use config::{Config, StorageDirs};
use model::Tool;
use model::{Model, ModelRef};
use providers::{resolve_model, unconfigured_model};
use std::collections::BTreeSet;
use std::sync::Arc;
use thiserror::Error;

/// Why [`AgentBundle::revert_change`] did not put a file back.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum RevertError {
    /// The permission gate refused the write; nothing was written.
    #[error("revert not allowed: {0}")]
    Denied(String),
    /// The gate needs an answer the approval channel did not give; nothing
    /// was written.
    #[error("revert needs an approval that was not given")]
    Deferred,
    /// There was nothing to revert, or the write failed.
    #[error(transparent)]
    Failed(#[from] WorkingSetError),
}

/// Why [`AgentBundle::run_shell`] did not run a command.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ShellError {
    /// The permission gate refused the command; nothing ran.
    #[error("the command is not allowed: {0}")]
    Denied(String),
    /// The gate needs an answer the approval channel did not give; nothing
    /// ran.
    #[error("the command needs an approval that was not given")]
    Deferred,
    /// No loaded capability supplies a shell.
    #[error("this agent has no shell backend")]
    NoShell,
}

/// The name the permission gate sees for a frontend's shell run: the model's
/// own shell tool, so every rule that covers a `bash` call covers it.
const SHELL_CALL: &str = "bash";

/// First `(tool_name, owner_a, owner_b)` where two entries share a tool name,
/// or `None` if every name in `tools` (a list of `(tool_name, capability_name)`)
/// is unique. Pure so the collision logic is unit-testable without a
/// capability registry.
fn find_tool_name_collision(tools: &[(String, String)]) -> Option<(String, String, String)> {
    let mut owner: std::collections::HashMap<&str, &str> = std::collections::HashMap::new();
    for (name, cap) in tools {
        if let Some(prev) = owner.insert(name.as_str(), cap.as_str()) {
            return Some((name.clone(), prev.to_string(), cap.clone()));
        }
    }
    None
}

/// The owner a tool-name collision names for the caller's own tools
/// ([`BuildAgentOptions::tools`]).
const OWN_TOOLS_OWNER: &str = "agent";

fn ensure_unique_tool_names(tools: &[(String, String)]) -> Result<(), BuildAgentError> {
    if let Some((tool_name, first_capability, second_capability)) = find_tool_name_collision(tools)
    {
        return Err(BuildAgentError::ToolNameCollision {
            tool_name,
            first_capability,
            second_capability,
        });
    }
    Ok(())
}

/// Whether a tool named `name` is withheld so a canonical name has one handler,
/// or none. A name the config switches off (`switched_off`: a project that
/// forbids web search) is served by nobody: every tool of that name is
/// withheld, whoever offers it. Otherwise `owned` is the names a plugin owns,
/// `None` without a plugins capability: a canonical name is served by the
/// owner's alias alone, so with no owner no tool of that name stands, and an
/// alias MCP still holds from before the plugin was turned off (or the plugins
/// capability switched off) is withheld, never a name collision in the rebuild.
fn withheld_by_ownership(
    name: &str,
    owned: Option<&[CanonicalTool]>,
    switched_off: &BTreeSet<CanonicalTool>,
) -> bool {
    let Some(tool) = CanonicalTool::parse(name) else {
        return false;
    };
    switched_off.contains(&tool) || !owned.is_some_and(|owned| owned.contains(&tool))
}

fn ensure_tool_metadata(tools: &[Tool<CapabilityContext>]) -> Result<(), BuildAgentError> {
    capabilities_core::check_tool_metadata(tools).map_err(BuildAgentError::InvalidToolMetadata)
}

fn ensure_singleton_resource<'a>(
    resource: &'static str,
    owners: impl IntoIterator<Item = &'a str>,
) -> Result<(), BuildAgentError> {
    let mut owners = owners.into_iter();
    let Some(first_capability) = owners.next() else {
        return Ok(());
    };
    if let Some(second_capability) = owners.next() {
        return Err(BuildAgentError::SingletonResourceCollision {
            resource,
            first_capability: first_capability.to_string(),
            second_capability: second_capability.to_string(),
        });
    }
    Ok(())
}

/// Expected configuration and assembly failures returned by [`build_agent`].
/// Programming panics from capability implementations are deliberately not
/// folded into this type; callers can distinguish those from invalid config.
#[derive(Debug, Error)]
pub enum BuildAgentError {
    // There is no `ModelResolution` variant. Routing a selection to a provider
    // used to be a fallible parse discovered here, at build time; `ModelRef`
    // validates the provider where it is accepted, so `resolve_model` is
    // infallible and this whole failure mode no longer exists.
    #[error(transparent)]
    AgentConstruction(#[from] crate::runtime::RunnerBuildError),
    #[error("invalid tool metadata: {0}")]
    InvalidToolMetadata(String),
    #[error(
        "provider \"{name}\" has no `protocol`; set `protocol: openai-compatible` or \
         `anthropic-compatible` (only the names `anthropic` and `openai` may leave it out)"
    )]
    UnresolvedProvider { name: String },
    #[error(
        "tool name collision: '{tool_name}' is declared by both capability '{first_capability}' and capability '{second_capability}'; two coexisting capabilities must not expose the same tool name"
    )]
    ToolNameCollision {
        tool_name: String,
        first_capability: String,
        second_capability: String,
    },
    #[error(
        "singleton capability resource '{resource}' is provided by both '{first_capability}' and '{second_capability}'; make the providers mutually exclusive with a slot"
    )]
    SingletonResourceCollision {
        resource: &'static str,
        first_capability: String,
        second_capability: String,
    },
}

pub struct AgentBundle {
    pub runner: Arc<Runner<CapabilityContext, String>>,
    pub config: Arc<Config>,
    /// The selected model, or `None` when nothing is selected yet (a real
    /// state on a fresh install). Typed, so no `provider:model` string has to be
    /// taken apart downstream.
    pub model: Option<ModelRef>,
    /// The registry this agent discovers from, its own unless the caller
    /// shared one. A rebuild discovers from it again.
    pub registry: Arc<Registry>,
    /// Where the agent keeps what it stores outside the workspace, or `None`
    /// when it keeps nothing there. A rebuild keeps it.
    storage: Option<StorageDirs>,
    /// The caller's own tools, beside the capabilities' ones. A rebuild
    /// keeps them.
    tools: Vec<Tool<CapabilityContext>>,
    /// The caller's own model, when it gave one instead of a selection. A
    /// rebuild keeps it until a model is selected.
    custom_model: Option<Arc<dyn Model>>,
    /// The stores the caller gave: where provider keys are fetched from
    /// (`has_keyring_secret`) and where the capabilities read the secrets
    /// they are owed. A rebuild keeps both, and fetches the keys of marked
    /// providers that hold none.
    stores: Arc<Stores>,
    workspace_dirs: Arc<[std::path::PathBuf]>,
    code_intelligence: Option<Arc<dyn CodeIntelligence>>,
    history_maintainer: Option<Arc<dyn HistoryMaintainer>>,
    session_memory: Option<Arc<dyn SessionMemory>>,
    /// Capability state per session id. Inherited from the bundle a rebuild
    /// replaces, cleared at every session boundary.
    session_states: SessionStates,
    /// The capabilities' combined `tools_generation` read just before their
    /// tools were collected for this bundle. See [`Self::tools_are_stale`].
    tools_generation: u64,
}

impl AgentBundle {
    /// Whether a capability has found tools since this bundle collected them
    /// (an MCP server's, discovered in the background after `configure`). The
    /// session then rebuilds the bundle between turns, so the next request
    /// carries them.
    #[must_use]
    pub fn tools_are_stale(&self) -> bool {
        self.runner.capability_set().tools_generation() != self.tools_generation
    }

    /// The capability dispatcher, shared with the agent. Handed to a rebuild
    /// ([`BuildAgentOptions::existing_capabilities`]) so discovery can reuse
    /// live instances. Callers fire hooks through the methods below, never
    /// by iterating capabilities.
    pub(crate) fn capability_set(&self) -> CapabilitySet {
        self.runner.capability_set().clone()
    }

    /// The record of the files the session's tools wrote (the io
    /// capability's). Private to the SDK on purpose: a revert writes, and the
    /// only way to one is [`Self::revert_change`], which asks the permission
    /// gate.
    fn working_set(&self) -> Option<Arc<dyn WorkingSet>> {
        self.runner.capability_set().working_set()
    }

    /// The files `session_id`'s tools wrote that now differ from the content
    /// the session first saw: path, kind, line counts. Empty when no loaded
    /// capability keeps a record.
    pub async fn working_set_changes(&self, session_id: &str) -> Vec<ChangedFile> {
        match self.working_set() {
            Some(working_set) => working_set.changes(&self.session_context(session_id)).await,
            None => Vec::new(),
        }
    }

    /// The changes `session_id`'s record goes through from now on, each as the
    /// row it makes (`AgentOp::WatchChanges` forwards them as events). `None`
    /// when no loaded capability keeps a record.
    pub async fn watch_working_set(
        &self,
        session_id: &str,
    ) -> Option<tokio::sync::mpsc::UnboundedReceiver<capabilities_core::ChangeEvent>> {
        let working_set = self.working_set()?;
        Some(
            working_set
                .subscribe(&self.session_context(session_id))
                .await,
        )
    }

    /// One tracked file of `session_id` as the session first saw it and as it
    /// is now.
    ///
    /// # Errors
    /// [`WorkingSetError`] when no record is kept, the path is not one of the
    /// session's, or a side cannot be read.
    pub async fn file_sides(
        &self,
        session_id: &str,
        path: &str,
    ) -> Result<FileSides, WorkingSetError> {
        self.working_set()
            .ok_or(WorkingSetError::NoRecord)?
            .sides(&self.session_context(session_id), path)
            .await
    }

    /// Put `path` back to the content `session_id` first saw (or remove it,
    /// when the session created it). The revert is a write of the session's:
    /// it goes through the permission gate like any tool call, as a call named
    /// `revert` that says whether it restores or removes (so a rule the user
    /// keeps for it never covers the model's own writes), and `approval`
    /// answers a question the gate asks. `call_id` is the id the frontend shows
    /// the revert's step under: the question carries it. With no gate that
    /// allows it, or a
    /// channel that defers, nothing is written. The record keeps the revert
    /// like any other write.
    ///
    /// # Errors
    /// [`RevertError`] when no record is kept, the gate does not allow the
    /// write, there is nothing to revert, or the write fails.
    pub async fn revert_change(
        &self,
        session_id: &str,
        path: &str,
        call_id: &str,
        approval: Arc<dyn model::ApprovalProvider>,
    ) -> Result<(), RevertError> {
        let working_set = self.working_set().ok_or(WorkingSetError::NoRecord)?;
        let mut ctx = self.detached_context(session_id, "revert");
        ctx.approval = approval;
        ctx.tool_call_id = Arc::from(call_id);
        let plan = working_set.revert_plan(&ctx, path).await?;
        let mut args = if plan.remove {
            serde_json::json!({ "path": plan.path, "action": "remove" })
        } else {
            serde_json::json!({ "path": plan.path, "action": "restore", "content": plan.content })
        };
        match self
            .runner
            .capability_set()
            .gate(&ctx, capabilities_core::REVERT_CALL, false, &mut args)
            .await
        {
            crate::runtime::GateOutcome::Allowed => {}
            // Never `Undecodable`: this gate is given no argument check.
            crate::runtime::GateOutcome::Denied(reason, ..)
            | crate::runtime::GateOutcome::Undecodable(reason) => {
                return Err(RevertError::Denied(reason))
            }
            crate::runtime::GateOutcome::Deferred(_) => return Err(RevertError::Deferred),
        }
        working_set.revert(&ctx, path).await?;
        // The model is told with its next request: its next edit must not
        // build on content that is gone.
        crate::revert_note::note(&ctx.session_state, &plan.path, plan.remove);
        Ok(())
    }

    /// Run `command` in `session_id`'s shell and return the result string the
    /// `bash` tool would give the model (the JSON of its response), for a
    /// frontend to show as a step. The run is gated as a call named `bash`
    /// with `{"command", "timeout"}` (so the permission mode, the rules and the
    /// session's kept rules judge it as they judge the model's), and `approval`
    /// answers a question the gate asks. `call_id` is the id the frontend shows
    /// the run's step under: the question carries it. What the gate leaves in
    /// `command` (it
    /// may rewrite it) is what runs. With no gate that allows it, or a channel
    /// that defers, nothing runs.
    ///
    /// # Errors
    /// [`ShellError`] when no shell backend is loaded, or the gate does not
    /// allow the command.
    pub async fn run_shell(
        &self,
        session_id: &str,
        command: &str,
        timeout_secs: u32,
        call_id: &str,
        approval: Arc<dyn model::ApprovalProvider>,
    ) -> Result<String, ShellError> {
        let shell = self
            .runner
            .capability_set()
            .shell()
            .ok_or(ShellError::NoShell)?;
        let mut ctx = self.detached_context(session_id, "shell");
        ctx.approval = approval;
        ctx.tool_call_id = Arc::from(call_id);
        let mut args = serde_json::json!({ "command": command, "timeout": timeout_secs });
        match self
            .runner
            .capability_set()
            .gate(&ctx, SHELL_CALL, false, &mut args)
            .await
        {
            crate::runtime::GateOutcome::Allowed => {}
            crate::runtime::GateOutcome::Denied(reason, ..)
            | crate::runtime::GateOutcome::Undecodable(reason) => {
                return Err(ShellError::Denied(reason))
            }
            crate::runtime::GateOutcome::Deferred(_) => return Err(ShellError::Deferred),
        }
        // The gate may rewrite the arguments: run what it left.
        let command = args
            .get("command")
            .and_then(serde_json::Value::as_str)
            .unwrap_or(command);
        let timeout = args
            .get("timeout")
            .and_then(serde_json::Value::as_u64)
            .and_then(|secs| u32::try_from(secs).ok())
            .unwrap_or(timeout_secs);
        Ok(shell.run(&ctx, command, timeout).await)
    }

    /// How many capabilities this bundle loaded.
    #[must_use]
    pub fn capability_count(&self) -> usize {
        self.runner.capability_set().len()
    }

    /// Session boundary: every session's capability state is dropped, then
    /// every capability's `reset_session` runs, concurrent and bounded (see
    /// [`CapabilitySet::reset_session`]).
    pub async fn reset_session(&self) {
        self.session_states.end_jobs();
        self.session_states.clear();
        self.runner
            .capability_set()
            .reset_session(SessionSource::New)
            .await;
    }

    /// Session boundary for `session_id` alone: its capability state is
    /// dropped, so its live settings are back at their defaults, while every
    /// other session keeps its own; then every capability's `reset_session`
    /// runs, as in [`Self::reset_session`], told `source`: `Resume` when the
    /// boundary loads a saved session, `New` for every other.
    pub async fn reset_session_of(&self, session_id: &str, source: SessionSource) {
        self.session_states.end_jobs_of(session_id);
        self.session_states.remove(session_id);
        self.runner.capability_set().reset_session(source).await;
    }

    /// End the background job the run `run_id` started in `session_id`, or a
    /// run of the unfinished turn it resumes started, with its whole process
    /// group, and wait a moment for the group to be gone: a run the user
    /// stopped takes its job with it. Safe to call again.
    /// Returns the commands it ended.
    pub async fn end_run_jobs(&self, session_id: &str, run_id: &str) -> Vec<String> {
        let ended = self.session_states.end_jobs_of_run(session_id, run_id);
        for job in &ended {
            job.gone().await;
        }
        ended.into_iter().map(|job| job.command).collect()
    }

    /// Say that a person's deny, not a stop, ended the run `run_id`'s turn:
    /// [`Self::end_run_jobs`] of it ends nothing, and the turn's job stays
    /// for the next message ([`capabilities_core::jobs::JobBoard::note_denied`]).
    pub(crate) fn note_run_denied(&self, session_id: &str, run_id: &str) {
        capabilities_core::jobs::JobBoard::of(&self.session_states.get(session_id))
            .note_denied(run_id);
    }

    /// Say that the run `run_id` resumes the unfinished turn whose earlier
    /// runs are `earlier`: its stop ends their jobs too
    /// ([`capabilities_core::jobs::JobBoard::join_turn`]).
    pub(crate) fn join_turn_jobs(&self, session_id: &str, run_id: &str, earlier: &[String]) {
        capabilities_core::jobs::JobBoard::of(&self.session_states.get(session_id))
            .join_turn(run_id, earlier);
    }

    /// Say that `session_id` runs one prompt and the process ends with it:
    /// see [`crate::AgentOp::OneShot`].
    pub fn mark_one_shot(&self, session_id: &str) {
        capabilities_core::jobs::JobBoard::of(&self.session_states.get(session_id)).set_one_shot();
    }

    /// The per-session state registry, handed to a rebuild
    /// ([`BuildAgentOptions::existing_capabilities`]) so a model or config
    /// switch keeps every session's state.
    #[must_use]
    pub fn session_states(&self) -> SessionStates {
        self.session_states.clone()
    }

    /// Every live setting: the SDK's own first (the reasoning `effort` and the
    /// `thinking` switch, when the model has a provider, see
    /// [`crate::effort`]; then the convention
    /// `profile`, see [`capabilities_core::profile_setting`]), then what the
    /// loaded capabilities declare (see [`CapabilitySet::live_settings`]). The
    /// first declaration of a name owns it, so no capability can take the
    /// SDK's names.
    #[must_use]
    pub fn live_settings(&self) -> Vec<LiveSetting> {
        let mut settings: Vec<LiveSetting> = self
            .runner
            .effort()
            .into_iter()
            .chain(self.runner.thinking())
            .cloned()
            .collect();
        settings.push(capabilities_core::profile_setting(self.config.profile()));
        for setting in self.runner.capability_set().live_settings() {
            if settings.iter().any(|known| known.name == setting.name) {
                tracing::warn!(
                    setting = setting.name,
                    "live setting already declared by the SDK; ignoring the capability's"
                );
            } else {
                settings.push(setting);
            }
        }
        settings
    }

    /// Set `session_id`'s live setting `name` to `value`, in the state a
    /// running turn of that session shares, so its next read sees it. The
    /// config is not touched. Returns the value's canonical spelling, or why
    /// the name or the value is not accepted.
    pub fn set_session_setting(
        &self,
        session_id: &str,
        name: &str,
        value: &str,
    ) -> Result<&'static str, String> {
        let settings = self.live_settings();
        let Some(setting) = settings.iter().find(|setting| setting.name == name) else {
            let known: Vec<&str> = settings.iter().map(|setting| setting.name).collect();
            return Err(format!(
                "unknown setting `{name}`; known settings: {}",
                if known.is_empty() {
                    "none".to_string()
                } else {
                    known.join(", ")
                }
            ));
        };
        // Turning thinking off needs an off switch the engine's profile
        // records; where it records none the setting says so rather than
        // map `off` onto an arbitrary effort level.
        if setting.name == crate::THINKING_SETTING
            && setting.canonical(value) == Some("off")
            && !self
                .runner
                .model()
                .engine_profile()
                .thinking
                .has_off_switch()
        {
            return Err(crate::present::THINKING_UNSUPPORTED.to_string());
        }
        setting
            .set(&self.session_states.get(session_id), value)
            .ok_or_else(|| {
                format!(
                    "`{value}` is not a value of `{name}`; use one of: {}",
                    setting.values.join(", ")
                )
            })
    }

    /// The value `session_id` holds for the live setting `name`: its own
    /// choice, else the default. `None` when no capability declares `name`.
    #[must_use]
    pub fn session_setting(&self, session_id: &str, name: &str) -> Option<&'static str> {
        self.live_settings()
            .into_iter()
            .find(|setting| setting.name == name)
            .map(|setting| setting.current(&self.session_states.get(session_id)))
    }

    /// The capability context for work in `session_id`, derived from the id
    /// alone: the session's state, the session-memory resource, the workspace
    /// roots, and the live model's name, provider, and window. A turn adds its
    /// approval channel and cleanup tracker; the run loop adds run id, step,
    /// and usage. Out-of-turn callers (slash commands, `/status`, the
    /// `/context` dry run) set what they need on top.
    #[must_use]
    pub fn session_context(&self, session_id: &str) -> CapabilityContext {
        self.context_with(session_id, self.session_states.get(session_id))
    }

    /// The capability context for a run whose conversation lives with the
    /// caller, not in memory's store: a host that sends the history on every
    /// request and keeps nothing between them. Like
    /// [`Self::session_context`] with no session id, except that the
    /// capability state is fresh and never registered, so nothing a
    /// capability records survives the run. The approval channel is the
    /// detached default, which defers: a writable call ends the run
    /// [`RunEnd::Deferred`](crate::RunEnd::Deferred) for the caller to decide.
    #[must_use]
    pub fn stateless_context(&self) -> CapabilityContext {
        self.context_with("", SessionState::default())
    }

    fn context_with(&self, session_id: &str, session_state: SessionState) -> CapabilityContext {
        let model = self.runner.model();
        let mut ctx = CapabilityContext::detached();
        ctx.session_id = Arc::from(session_id);
        ctx.session_state = session_state;
        ctx.model_name = Arc::from(model.name().to_string());
        ctx.provider = model.provider().cloned();
        ctx.limits = model.limits();
        ctx.engine_profile = model.engine_profile();
        ctx.workspace_dirs = self.workspace_dirs.clone();
        ctx.session_memory.clone_from(&self.session_memory);
        ctx.history_maintainer.clone_from(&self.history_maintainer);
        ctx.transcript_label = Arc::from(self.model_label());
        ctx
    }

    /// Release every capability's resources, concurrent and bounded (see
    /// [`CapabilitySet::shutdown`]). `boundary` names the reason in the log.
    pub async fn shutdown(&self, boundary: crate::ShutdownBoundary) {
        self.runner.capability_set().shutdown(boundary).await;
    }

    /// Release the capabilities this bundle has that `successor` does not
    /// reuse, when `successor` replaces it after a rebuild.
    pub async fn shutdown_retired(&self, successor: &Self, boundary: crate::ShutdownBoundary) {
        self.runner
            .capability_set()
            .shutdown_retired(successor.runner.capability_set(), boundary)
            .await;
    }

    /// Every capability-contributed slash command, in routing precedence, as
    /// `session_id` sees them (a session's skills follow its profile). An
    /// empty id names no session: the configured defaults apply, and nothing
    /// is registered under the empty id.
    #[must_use]
    pub fn slash_commands(&self, session_id: &str) -> Vec<SlashCommandSpec> {
        let ctx = if session_id.is_empty() {
            self.stateless_context()
        } else {
            self.session_context(session_id)
        };
        self.runner.capability_set().slash_commands(&ctx)
    }

    /// Run a capability slash command through its single owner.
    pub async fn handle_slash(
        &self,
        verb: &str,
        arg: &str,
        ctx: &CapabilityContext,
    ) -> Result<SlashOutcome, String> {
        self.runner
            .capability_set()
            .handle_slash(verb, arg, ctx)
            .await
    }

    /// The reasoning `state`'s session runs at, in the words every frontend
    /// shows (`present::reasoning`): its thinking switch only on an engine
    /// that has one, and its effort. `None` when the model has neither
    /// setting (no provider).
    #[must_use]
    pub fn reasoning_words(&self, state: &SessionState) -> Option<String> {
        let effort = self.runner.effort().map(|setting| setting.current(state));
        let thinking = self
            .runner
            .thinking()
            .filter(|_| {
                self.runner
                    .model()
                    .engine_profile()
                    .thinking
                    .has_off_switch()
            })
            .map(|setting| setting.current(state));
        (effort.is_some() || thinking.is_some())
            .then(|| crate::present::reasoning(thinking, effort))
    }

    /// `/status` rows for `ctx`'s session: its reasoning (thinking and
    /// effort), its profile, then every capability's rows in registration
    /// order.
    #[must_use]
    pub fn status_rows(&self, ctx: &CapabilityContext) -> Vec<StatusRow> {
        let reasoning = self
            .reasoning_words(&ctx.session_state)
            .map(|words| StatusRow::new("reasoning", words));
        let profile = ctx.session_state.profile(self.config.profile());
        reasoning
            .into_iter()
            .chain([StatusRow::new("profile", profile.as_str())])
            .chain(self.runner.capability_set().status_rows(ctx))
            .collect()
    }

    /// An out-of-turn capability context for `session_id`: the session's
    /// context (see [`Self::session_context`]) labelled with `run_id`. Used
    /// for dry runs, headless slash commands, and `/status` rows.
    #[must_use]
    pub fn detached_context(&self, session_id: &str, run_id: &str) -> CapabilityContext {
        let mut ctx = self.session_context(session_id);
        ctx.run_id = Arc::from(run_id);
        ctx
    }

    /// A frontend-friendly `/status` snapshot of this bundle for
    /// `session_id`: model and config, capability count, that session's rows
    /// (its reasoning effort first), code-intelligence backend, and the
    /// workspace root. An empty id names no session, so its rows read a
    /// stateless context and nothing is registered under the empty id.
    pub async fn status_report(&self, session_id: &str) -> StatusReport {
        let ctx = if session_id.is_empty() {
            let mut ctx = self.stateless_context();
            ctx.run_id = Arc::from("status");
            ctx
        } else {
            self.detached_context(session_id, "status")
        };
        crate::status_report::status_report(
            &self.config,
            self.model.as_ref(),
            self.capability_count(),
            self.status_rows(&ctx),
            self.code_intelligence(),
            &self.workspace_dirs(),
        )
        .await
    }

    pub fn workspace_dirs(&self) -> Arc<[std::path::PathBuf]> {
        self.workspace_dirs.clone()
    }

    /// Where the agent keeps what it stores outside the workspace (session
    /// transcripts, for a memory capability that follows it), or `None` when
    /// it was given no storage.
    #[must_use]
    pub fn storage(&self) -> Option<&StorageDirs> {
        self.storage.as_ref()
    }

    /// The caller's own tools ([`BuildAgentOptions::tools`]), for a rebuild.
    pub(crate) fn own_tools(&self) -> Vec<Tool<CapabilityContext>> {
        self.tools.clone()
    }

    /// The caller's own model ([`BuildAgentOptions::model_impl`]), for a
    /// rebuild.
    pub(crate) fn custom_model(&self) -> Option<Arc<dyn Model>> {
        self.custom_model.clone()
    }

    /// The store provider keys are fetched from ([`BuildAgentOptions::credentials`]),
    /// for a rebuild.
    pub(crate) fn credentials(&self) -> Option<Arc<dyn CredentialStore>> {
        self.stores.credentials.clone()
    }

    /// The store the capabilities read secrets from
    /// ([`BuildAgentOptions::secret_store`]), for a rebuild.
    pub(crate) fn secret_store(&self) -> Option<Arc<dyn CredentialStore>> {
        self.stores.secret_store.clone()
    }

    /// The selection rendered for humans and for records that only store a label
    /// — the `session.model` span field, `SessionMeta.model`. Empty when nothing
    /// is selected. Never parse this back: read [`Self::model`] for logic.
    #[must_use]
    pub fn model_label(&self) -> String {
        self.model
            .as_ref()
            .map_or_else(String::new, ToString::to_string)
    }

    /// Code-intelligence provider resolved and validated during bundle
    /// construction. The handle is snapshotted so later reads cannot drift
    /// from the singleton decision made at assembly time.
    pub fn code_intelligence(&self) -> Option<Arc<dyn CodeIntelligence>> {
        self.code_intelligence.clone()
    }

    /// Whether the model's limits are worth reading from its engine again
    /// after a turn in `session_id`: its window is unknown or a training
    /// maximum (an engine may know better once the model is loaded), or a
    /// response reported a prompt larger than the window. Never for a
    /// configured window, which nothing replaces. An advertised window comes
    /// from a gateway's list, which loading changes nothing in: read again
    /// only on a prompt beyond it. Takes the session's
    /// beyond-the-window note, so one report asks once. `None` when not worth
    /// it, else why.
    #[must_use]
    pub fn limits_worth_reading_again(&self, session_id: &str) -> Option<RereadWhy> {
        let model = self.runner.model();
        let window = model.limits().window;
        let state = self.session_context(session_id).session_state;
        let beyond = capabilities_core::budget::RequestCount::for_session(&state)
            .take_beyond_window(model.name());
        let configured =
            window.is_some_and(|window| window.source == model::LimitSource::Configured);
        if beyond && !configured {
            return Some(RereadWhy::BeyondWindow);
        }
        match window.map(|window| window.source) {
            Some(model::LimitSource::Configured) => None,
            None | Some(model::LimitSource::TrainingMax) => Some(RereadWhy::Unsettled),
            // Memory limits only the input, never the window; listed so the
            // match stays whole.
            Some(
                model::LimitSource::Engine
                | model::LimitSource::CloudFacts
                | model::LimitSource::Advertised
                | model::LimitSource::Memory,
            ) => None,
        }
    }

    /// History maintainer resolved and validated during bundle construction.
    pub fn history_maintainer(&self) -> Option<Arc<dyn HistoryMaintainer>> {
        self.history_maintainer.clone()
    }

    /// Session memory resolved and validated during bundle construction: the
    /// one place session identity, transcripts, and the session layout live.
    /// `None` only when no memory capability is loaded (some tests).
    pub fn session_memory(&self) -> Option<Arc<dyn SessionMemory>> {
        self.session_memory.clone()
    }

    /// Construct a bundle around an already-built runner. Primarily useful to
    /// embedders and tests that supply their own model implementation. With no
    /// `registry` the bundle gets its own empty one, as [`build_agent`] does.
    pub fn new(
        runner: Arc<Runner<CapabilityContext, String>>,
        config: Arc<Config>,
        model: Option<ModelRef>,
        registry: Option<Arc<Registry>>,
        workspace_dirs: Vec<std::path::PathBuf>,
    ) -> Result<Self, BuildAgentError> {
        let runner_generation = runner.capability_set().tools_generation();
        let capabilities = runner.capability_set().as_slice();
        let workspace_owners: Vec<_> = capabilities
            .iter()
            .filter(|capability| capability.workspace_dirs().is_some())
            .map(|capability| capability.name())
            .collect();
        ensure_singleton_resource("workspace_dirs", workspace_owners)?;
        let code_intelligence: Vec<_> = capabilities
            .iter()
            .filter_map(|capability| {
                capability
                    .code_intelligence()
                    .map(|service| (capability.name(), service))
            })
            .collect();
        ensure_singleton_resource(
            "code_intelligence",
            code_intelligence.iter().map(|(owner, _)| *owner),
        )?;
        let history_maintainer: Vec<_> = capabilities
            .iter()
            .filter_map(|capability| {
                capability
                    .history_maintainer()
                    .map(|maintainer| (capability.name(), maintainer))
            })
            .collect();
        ensure_singleton_resource(
            "history_maintainer",
            history_maintainer.iter().map(|(owner, _)| *owner),
        )?;
        let session_memory: Vec<_> = capabilities
            .iter()
            .filter_map(|capability| {
                capability
                    .session_memory()
                    .map(|memory| (capability.name(), memory))
            })
            .collect();
        ensure_singleton_resource(
            "session_memory",
            session_memory.iter().map(|(owner, _)| *owner),
        )?;
        ensure_singleton_resource(
            "working_set",
            capabilities
                .iter()
                .filter(|capability| capability.working_set().is_some())
                .map(|capability| capability.name()),
        )?;
        ensure_singleton_resource(
            "shell",
            capabilities
                .iter()
                .filter(|capability| capability.shell().is_some())
                .map(|capability| capability.name()),
        )?;
        let code_intelligence = code_intelligence
            .into_iter()
            .next()
            .map(|(_, service)| service);
        let history_maintainer = history_maintainer
            .into_iter()
            .next()
            .map(|(_, maintainer)| maintainer);
        let session_memory = session_memory.into_iter().next().map(|(_, memory)| memory);

        Ok(Self {
            runner,
            config,
            model,
            registry: registry.unwrap_or_default(),
            storage: None,
            tools: Vec::new(),
            custom_model: None,
            stores: Arc::default(),
            workspace_dirs: Arc::from(workspace_dirs),
            code_intelligence,
            history_maintainer,
            session_memory,
            session_states: SessionStates::default(),
            tools_generation: runner_generation,
        })
    }
}

/// A previous bundle's config + discovered capabilities + per-session state,
/// passed into [`BuildAgentOptions::existing_capabilities`] so a rebuild can
/// reuse the capability set instead of re-discovering it, and always keeps
/// every session's state.
pub type ExistingCapabilities = (Arc<Config>, CapabilitySet, SessionStates);

/// The stores a bundle was built with ([`BuildAgentOptions::credentials`] and
/// [`BuildAgentOptions::secret_store`]), kept for a rebuild, in one allocation
/// so the bundle stays small.
#[derive(Default)]
struct Stores {
    credentials: Option<Arc<dyn CredentialStore>>,
    secret_store: Option<Arc<dyn CredentialStore>>,
}

/// Options for building an agent; [`crate::AgentBuilder`] fills them from
/// code. There is one brain: the system prompt is always composed (the base
/// persona plus every loaded capability's instruction block) and the full
/// discovered tool set, plus [`Self::tools`], is always attached. Nothing is
/// read from disk: a client that wants Lulu's config file loads it and passes
/// it as `config`.
#[derive(Default)]
pub struct BuildAgentOptions {
    /// The model to resolve; `None` takes the config's selection.
    pub model: Option<ModelRef>,
    /// The caller's own model, used as is instead of resolving `model` or
    /// the config's selection. The bundle then has no [`AgentBundle::model`].
    pub model_impl: Option<Arc<dyn Model>>,
    /// The configuration; `None` is [`Config::default`], never a file.
    pub config: Option<Config>,
    /// Where the agent keeps what it stores outside the workspace, handed to
    /// every capability through `CapabilityResources::storage`. `None` keeps
    /// nothing there.
    pub storage: Option<StorageDirs>,
    /// The caller's own tools, attached after the capabilities' tools. A name
    /// must not clash with any other tool's.
    pub tools: Vec<Tool<CapabilityContext>>,
    /// Capability registry to discover from. There is no process-global
    /// registry: `None` gives this agent its own empty one, so it loads no
    /// capabilities. A client fills a registry and passes it here.
    pub registry: Option<Arc<Registry>>,
    /// The previous bundle's config + discovered capabilities, if any. When
    /// `config`'s discovery-relevant fields (slot picks, enable flags) match
    /// this config, `build_agent` reuses the capability set instead of
    /// re-instantiating every registered factory — see
    /// [`capabilities_core::discover_external_cached`]. `None` on the very
    /// first build (no previous bundle to compare against).
    pub existing_capabilities: Option<ExistingCapabilities>,
    /// Where the keys of the providers marked `has_keyring_secret` are
    /// fetched from; `None` fetches none (the keys `config` already holds are
    /// used as they are). The CLIENT picks the store (the SDK picks no
    /// location): the OS keyring for lulu, a `MemoryStore` for a host. The
    /// fetch is blocking, so `build_agent` is called off the async workers, as
    /// ever; a rebuild fetches the keys of marked providers that hold none (a
    /// key the config already holds wins over the keyring).
    pub credentials: Option<Arc<dyn CredentialStore>>,
    /// Where the capabilities read the secrets they are owed
    /// ([`CapabilityResources::credentials`](capabilities_core::CapabilityResources::credentials)):
    /// the MCP capability reads the secret a server declares from it as the
    /// server spawns (`mcp:<server>:<variable>`). `None` gives them none, so
    /// every such secret is missing. The CLIENT picks it, as it picks
    /// `credentials`, and passes the store it reads provider keys from (the
    /// OS keyring for lulu). It is a field of its own because reading a
    /// server's secret must never fetch provider keys again: `credentials`
    /// hydrates the config on every build, and a client that already did so
    /// at boot passes `None` there.
    pub secret_store: Option<Arc<dyn CredentialStore>>,
}

/// Best-effort provider metadata prefetch for a model. Callers may run this in
/// the background: provider getters consult the endpoint-scoped cache again
/// after construction, so a later successful probe updates live accounting.
pub async fn preload_model_metadata(model: Option<&ModelRef>, cfg: &Config) -> Option<usize> {
    let reference = model.or(cfg.model.as_ref())?;
    providers::preload_model_metadata(reference, cfg).await
}

/// Detect the engine behind `model`'s endpoint, or take the one config names
/// (`docs/design/engines.md`). Background work: run it after
/// [`preload_model_metadata`]; the session's first turn after a load waits for
/// it, two seconds at most.
pub async fn detect_model_engine(model: Option<&ModelRef>, cfg: &Config) -> Option<model::Engine> {
    let reference = model.or(cfg.model.as_ref())?;
    providers::detect_model_engine(reference, cfg).await
}

/// Read `model`'s limits from its engine's own endpoint, after
/// [`detect_model_engine`]. Returns the window when one was learned.
pub async fn read_model_engine_limits(model: Option<&ModelRef>, cfg: &Config) -> Option<usize> {
    let reference = model.or(cfg.model.as_ref())?;
    providers::read_model_engine_limits(reference, cfg).await
}

/// Build an agent: a single free-text (`O = String`) capability agent with
/// the full discovered tool set, the composed system prompt, and the approval
/// gateway. There is no role/decision variant — one agent runs every turn.
#[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub fn build_agent(opts: BuildAgentOptions) -> Result<AgentBundle, BuildAgentError> {
    let mut config = opts.config.unwrap_or_default();
    if let Some(store) = &opts.credentials {
        // A key that cannot be fetched stays unset; the frontends report the
        // keyring's state from their own hydration, so this outcome only logs.
        config::credentials::hydrate_keys(&mut config, store.as_ref());
    }
    let cfg = Arc::new(config);
    // The caller's own model serves as given, with no selection. Otherwise no
    // selection is a real state (fresh install, or `model:` removed) with its
    // own model handle instead of an empty-string id that resolved to a live
    // Anthropic client aimed at nothing.
    let custom_model = opts.model_impl;
    let model_ref = if custom_model.is_some() {
        None
    } else {
        opts.model.or_else(|| cfg.model.clone())
    };
    let model_impl = custom_model.clone().unwrap_or_else(|| {
        model_ref
            .as_ref()
            .map_or_else(unconfigured_model, |reference| {
                resolve_model(reference, &cfg)
            })
    });
    // Walk the registered capability factories and filter by config (slot
    // picks for `Slot(_)` caps, enable/disable for `Open` caps) — reusing the
    // previous bundle's capability set when nothing discovery-relevant
    // changed (e.g. a plain `/model` switch).
    let session_states = opts
        .existing_capabilities
        .as_ref()
        .map(|(_, _, states)| states.clone())
        .unwrap_or_default();
    // No registry given: this agent gets its own, empty one. Nothing is shared
    // with another agent in the process unless the caller shares it.
    let registry = opts.registry.unwrap_or_default();
    let loaded_caps = capabilities_core::discover_external_cached(
        &cfg,
        opts.existing_capabilities
            .as_ref()
            .map(|(prev_cfg, prev_caps, _)| (prev_cfg.as_ref(), prev_caps.as_slice())),
        &registry,
    );

    // Resolve singleton resources once per bundle. Registration order must not
    // silently choose between two providers: tools already reject ambiguous
    // names, and typed resources deserve the same fail-loud assembly rule.
    let workspace_providers: Vec<_> = loaded_caps
        .iter()
        .filter_map(|capability| {
            capability
                .workspace_dirs()
                .map(|roots| (capability.name(), roots))
        })
        .collect();
    ensure_singleton_resource(
        "workspace_dirs",
        workspace_providers.iter().map(|(owner, _)| *owner),
    )?;
    let code_intelligence_providers: Vec<_> = loaded_caps
        .iter()
        .filter_map(|capability| {
            capability
                .code_intelligence()
                .map(|service| (capability.name(), service))
        })
        .collect();
    ensure_singleton_resource(
        "code_intelligence",
        code_intelligence_providers.iter().map(|(owner, _)| *owner),
    )?;
    let history_maintainer_providers: Vec<_> = loaded_caps
        .iter()
        .filter_map(|capability| {
            capability
                .history_maintainer()
                .map(|maintainer| (capability.name(), maintainer))
        })
        .collect();
    ensure_singleton_resource(
        "history_maintainer",
        history_maintainer_providers.iter().map(|(owner, _)| *owner),
    )?;
    let plugin_skill_roots_providers: Vec<_> = loaded_caps
        .iter()
        .filter_map(|capability| {
            capability
                .plugin_skill_roots()
                .map(|roots| (capability.name(), roots))
        })
        .collect();
    ensure_singleton_resource(
        "plugin_skill_roots",
        plugin_skill_roots_providers.iter().map(|(owner, _)| *owner),
    )?;
    let plugin_mcp_servers_providers: Vec<_> = loaded_caps
        .iter()
        .filter_map(|capability| {
            capability
                .plugin_mcp_servers()
                .map(|servers| (capability.name(), servers))
        })
        .collect();
    ensure_singleton_resource(
        "plugin_mcp_servers",
        plugin_mcp_servers_providers.iter().map(|(owner, _)| *owner),
    )?;
    let session_memory_providers: Vec<_> = loaded_caps
        .iter()
        .filter_map(|capability| {
            capability
                .session_memory()
                .map(|memory| (capability.name(), memory))
        })
        .collect();
    ensure_singleton_resource(
        "session_memory",
        session_memory_providers.iter().map(|(owner, _)| *owner),
    )?;

    ensure_singleton_resource(
        "working_set",
        loaded_caps
            .iter()
            .filter(|capability| capability.working_set().is_some())
            .map(|capability| capability.name()),
    )?;

    ensure_singleton_resource(
        "shell",
        loaded_caps
            .iter()
            .filter(|capability| capability.shell().is_some())
            .map(|capability| capability.name()),
    )?;

    let tool_claims: Vec<_> = loaded_caps
        .iter()
        .filter_map(|capability| {
            capability
                .tool_claims()
                .map(|claims| (capability.name(), claims))
        })
        .collect();
    ensure_singleton_resource("tool_claims", tool_claims.iter().map(|(owner, _)| *owner))?;

    // Resolve workspace roots once per bundle. The bundle, capability
    // resources, and request contexts all receive this immutable snapshot, so
    // concurrent agents cannot overwrite one another's workspace. Fall back
    // to the process cwd only when no sandbox-style backend reports roots.
    let workspace_roots = workspace_providers.into_iter().next().map_or_else(
        || vec![std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from("."))],
        |(_, roots)| roots,
    );

    // A canonical name a plugin owns is served by the plugin's alias (the MCP
    // capability publishes it). With no owner no tool of that name stands: an
    // alias still standing from before (MCP reads its new servers after this,
    // in `configure`) is withheld, so a plugin just turned off serves nothing.
    // Read where the plugins capability will look once bound to this
    // agent's storage, so the owner here is the one MCP is handed.
    let owners: Option<Vec<CanonicalTool>> = tool_claims.first().map(|(_, claims)| {
        let claims = claims.claims(&cfg, &workspace_roots, opts.storage.as_ref());
        CanonicalTool::ALL
            .iter()
            .copied()
            .filter(|tool| capabilities_core::owner_of(&claims, *tool).is_some())
            .collect()
    });

    // A canonical name the config switches off (a project that forbids web
    // search) has no tool at all, whoever would serve it.
    let switched_off = CanonicalTool::switched_off_in(&cfg);

    // Validate every tool before mutating a reused capability through
    // `bind_resources` or `configure`. If candidate assembly fails, the
    // agent keeps its old bundle, whose shared capability Arcs must remain
    // exactly as they were before the attempted rebuild.
    // Read before the tools are collected: a tool found in between makes the
    // bundle stale, so the next turn collects again, never misses it.
    let tools_generation = crate::runtime::tools_generation_of(&loaded_caps);
    let mut cap_tools: Vec<Tool<CapabilityContext>> = vec![];
    let mut tool_origins: Vec<(String, String)> = vec![];
    let offered: Vec<_> = loaded_caps.iter().map(|cap| (cap, cap.tools())).collect();
    for (cap, tools) in offered {
        for tool in tools {
            if withheld_by_ownership(&tool.def.name, owners.as_deref(), &switched_off) {
                continue;
            }
            tool_origins.push((tool.def.name.clone(), cap.name().to_string()));
            cap_tools.push(tool);
        }
    }
    // The caller's own tools go last and answer to the same rules.
    for tool in &opts.tools {
        tool_origins.push((tool.def.name.clone(), OWN_TOOLS_OWNER.to_string()));
        cap_tools.push(tool.clone());
    }
    ensure_unique_tool_names(&tool_origins)?;
    ensure_tool_metadata(&cap_tools)?;

    let code_intelligence = code_intelligence_providers
        .into_iter()
        .next()
        .map(|(_, service)| service);
    let history_maintainer = history_maintainer_providers
        .into_iter()
        .next()
        .map(|(_, maintainer)| maintainer);
    let session_memory = session_memory_providers
        .into_iter()
        .next()
        .map(|(_, memory)| memory);
    let plugin_skill_roots = plugin_skill_roots_providers
        .into_iter()
        .next()
        .map(|(_, roots)| roots);
    let plugin_mcp_servers = plugin_mcp_servers_providers
        .into_iter()
        .next()
        .map(|(_, servers)| servers);
    // Whose guide files are named and required read is the project's setting,
    // found from the folder the session runs in as every frontend finds it.
    let guide_scope = workspace_roots
        .first()
        .map_or_else(Default::default, |folder| {
            crate::project::Project::find(&cfg, folder).guides
        });
    let resources = CapabilityResources::new(code_intelligence.clone())
        .with_plugin_skill_roots(plugin_skill_roots)
        .with_plugin_mcp_servers(plugin_mcp_servers)
        .with_workspace_dirs(workspace_roots.clone())
        .with_guide_scope(guide_scope)
        .with_session_memory(session_memory.clone())
        .with_storage(opts.storage.clone())
        .with_credentials(opts.secret_store.clone());
    for cap in &loaded_caps {
        cap.bind_resources(&resources);
    }

    // Let capabilities seed/refresh their live state from the merged runtime
    // config after workspace roots are known. Rebuilds call this even when the
    // discovery fingerprint is unchanged and `loaded_caps` were reused, so
    // config reloads can update process-global capability state without a
    // bespoke seeding block in the CLI.
    for cap in &loaded_caps {
        cap.configure(&cfg);
    }

    // Compose the system prompt: the one-line base persona, then the workflow
    // and rules with each loaded capability's guidance in the workflow step
    // where the model uses its tools. The agent receives all tools AND all
    // capability features (e.g. their prompts) — there is no separate
    // instructions doc.
    let capability_instructions: Vec<_> =
        loaded_caps.iter().flat_map(|c| c.instructions()).collect();
    let system = compose_system_prompt(&cfg, &capability_instructions);

    // Approval is no longer wired here: the `permission` capability owns the
    // gate via its `before_tool` hook (it reads each tool's `read_only` bit,
    // supplied per call by the run loop, and the active mode). The agent
    // injects the interactive approval channel onto the per-turn
    // `CapabilityContext`; the run loop denies any writable tool no capability
    // authorizes (fail-safe backstop).

    let mut builder = Runner::<CapabilityContext, String>::builder()
        .model_arc(model_impl)
        .system_prompt(system)
        // Hand the loaded capabilities to the agent so the run loop can fire
        // their lifecycle hooks. AgentBundle exposes this same allocation via
        // accessors rather than keeping a second shadow list.
        .capabilities(loaded_caps);
    // Reasoning effort is the SDK's own live setting, one value per provider
    // name: with no provider, or one whose protocol is unresolved, there is no
    // level to send.
    if let Some(setting) = model_ref
        .as_ref()
        .and_then(|reference| crate::effort_setting(&cfg, &reference.provider))
    {
        builder = builder.effort(setting);
    }
    if let Some(setting) = model_ref
        .as_ref()
        .and_then(|reference| crate::thinking_setting(&cfg, &reference.provider))
    {
        builder = builder.thinking(setting);
    }
    // The turn's step limit is the user's (`agent.max_iterations`); unset is
    // the runner's own default.
    if let Some(steps) = cfg.agent.max_iterations() {
        builder = builder.max_iterations(steps);
    }
    for t in cap_tools {
        builder = builder.tool(t);
    }
    let runner = Arc::new(builder.build()?);

    Ok(AgentBundle {
        runner,
        config: cfg,
        model: model_ref,
        registry,
        storage: opts.storage,
        tools: opts.tools,
        custom_model,
        stores: Arc::new(Stores {
            credentials: opts.credentials,
            secret_store: opts.secret_store,
        }),
        workspace_dirs: Arc::from(workspace_roots),
        code_intelligence,
        history_maintainer,
        session_memory,
        session_states,
        tools_generation,
    })
}

/// Why the model's limits are worth reading from its engine again after a
/// turn ([`AgentBundle::limits_worth_reading_again`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RereadWhy {
    /// The window is unknown or a training maximum: an engine may name it
    /// once the model is loaded.
    Unsettled,
    /// A response reported a prompt larger than the window: the server
    /// serves more than lulu thought.
    BeyondWindow,
}

#[cfg(test)]
mod tests {
    #![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    use super::*;

    /// One handler per canonical name, or none: an owner's alias serves it; with
    /// no owner (or no plugins capability) an alias from before is withheld, so
    /// there is no `web_search` and no name collision.
    #[test]
    fn ownership_decides_which_tool_serves_a_canonical_name() {
        let owned = [CanonicalTool::WebSearch];
        let none = BTreeSet::new();
        let check =
            |name, owned: Option<&[CanonicalTool]>| withheld_by_ownership(name, owned, &none);
        assert!(!check("web_search", Some(&owned)));
        assert!(check("web_search", Some(&[])));
        assert!(check("web_search", None));
        // A name that is not canonical is never withheld here.
        assert!(!check("web_fetch", Some(&owned)));
        assert!(!check("web_fetch", None));

        // Switched off by the config: nobody serves the name, with or
        // without a plugins capability, owner or not.
        let off = BTreeSet::from([CanonicalTool::WebSearch]);
        for owned in [None, Some(&[][..]), Some(&owned[..])] {
            assert!(withheld_by_ownership("web_search", owned, &off));
        }
        assert!(!withheld_by_ownership("web_fetch", None, &off));
    }
    use capabilities_core::{
        AstSearchRequest, Capability, CodeIntelligence, DetectLanguagesRequest,
        HistoryMaintenanceContext, HistoryMaintenanceOutcome, RepoMapRequest,
    };
    use std::sync::{
        atomic::{AtomicBool, Ordering},
        Mutex, PoisonError,
    };

    struct CollisionCodeIntelligence;

    #[async_trait::async_trait]
    impl CodeIntelligence for CollisionCodeIntelligence {
        async fn repo_map(&self, _request: RepoMapRequest) -> Result<serde_json::Value, String> {
            Err("unused in singleton collision test".to_string())
        }

        async fn detect_languages(
            &self,
            _request: DetectLanguagesRequest,
        ) -> Result<serde_json::Value, String> {
            Err("unused in singleton collision test".to_string())
        }

        async fn ast_search(
            &self,
            _request: AstSearchRequest,
        ) -> Result<serde_json::Value, String> {
            Err("unused in singleton collision test".to_string())
        }
    }

    struct CollisionHistoryMaintainer;

    #[async_trait::async_trait]
    impl HistoryMaintainer for CollisionHistoryMaintainer {
        async fn maintain(&self, _ctx: &HistoryMaintenanceContext) -> HistoryMaintenanceOutcome {
            HistoryMaintenanceOutcome::Unchanged
        }
    }

    struct CodeProviderCap(&'static str);

    impl Capability for CodeProviderCap {
        fn name(&self) -> &'static str {
            self.0
        }

        fn code_intelligence(&self) -> Option<Arc<dyn CodeIntelligence>> {
            Some(Arc::new(CollisionCodeIntelligence))
        }
    }

    struct HistoryProviderCap(&'static str);

    impl Capability for HistoryProviderCap {
        fn name(&self) -> &'static str {
            self.0
        }

        fn history_maintainer(&self) -> Option<Arc<dyn HistoryMaintainer>> {
            Some(Arc::new(CollisionHistoryMaintainer))
        }
    }

    fn assert_singleton_collision(
        error: BuildAgentError,
        expected_resource: &'static str,
        expected_first: &str,
        expected_second: &str,
    ) {
        assert!(matches!(
            error,
            BuildAgentError::SingletonResourceCollision {
                resource,
                first_capability,
                second_capability,
            } if resource == expected_resource
                && first_capability == expected_first
                && second_capability == expected_second
        ));
    }

    fn test_agent(
        capabilities: Vec<Arc<dyn Capability>>,
    ) -> Arc<Runner<CapabilityContext, String>> {
        let config = Config::default();
        let model = resolve_model(&"openai:test-model".parse().unwrap(), &config);
        Arc::new(
            Runner::<CapabilityContext, String>::builder()
                .model_arc(model)
                .capabilities(capabilities)
                .build()
                .expect("test agent builds"),
        )
    }

    /// The tool-name collision detector returns the clashing name + both owners
    /// when two coexisting capabilities declare the same tool, and `None` when
    /// every name is unique. The assembly-time check turns the same collision
    /// into a typed build error.
    #[test]
    fn find_tool_name_collision_flags_duplicates_only() {
        let unique = [
            ("read".to_string(), "io-local".to_string()),
            ("web_fetch".to_string(), "web-fetch-direct".to_string()),
        ];
        assert!(find_tool_name_collision(&unique).is_none());

        let clash = [
            ("read".to_string(), "io-local".to_string()),
            ("read".to_string(), "rogue-cap".to_string()),
        ];
        let (name, a, b) = find_tool_name_collision(&clash).expect("collision detected");
        assert_eq!(name, "read");
        assert_eq!(a, "io-local");
        assert_eq!(b, "rogue-cap");

        let error = ensure_unique_tool_names(&clash).expect_err("collision must fail assembly");
        assert!(matches!(
            error,
            BuildAgentError::ToolNameCollision {
                tool_name,
                first_capability,
                second_capability
            } if tool_name == "read"
                && first_capability == "io-local"
                && second_capability == "rogue-cap"
        ));
    }

    #[test]
    fn singleton_resource_collision_names_both_providers() {
        ensure_singleton_resource("workspace_dirs", ["io-local", "io-remote"])
            .expect_err("two providers must be rejected");
        let error = ensure_singleton_resource("history_maintainer", ["compact-a", "compact-b"])
            .expect_err("two maintainers must be rejected");
        assert!(matches!(
            error,
            BuildAgentError::SingletonResourceCollision {
                resource: "history_maintainer",
                first_capability,
                second_capability,
            } if first_capability == "compact-a" && second_capability == "compact-b"
        ));
        ensure_singleton_resource("code_intelligence", std::iter::empty())
            .expect("an absent optional provider is valid");
        ensure_singleton_resource("code_intelligence", ["io-local"])
            .expect("one provider is valid");
    }

    #[test]
    fn build_agent_rejects_ambiguous_workspace_providers() {
        struct WorkspaceCap(&'static str);

        impl Capability for WorkspaceCap {
            fn name(&self) -> &'static str {
                self.0
            }

            fn workspace_dirs(&self) -> Option<Vec<std::path::PathBuf>> {
                Some(vec![std::path::PathBuf::from(self.0)])
            }
        }

        let registry = Arc::new(Registry::new());
        capabilities_core::register_capability(&registry, |_| {
            Arc::new(WorkspaceCap("workspace-a")) as Arc<dyn Capability>
        });
        capabilities_core::register_capability(&registry, |_| {
            Arc::new(WorkspaceCap("workspace-b")) as Arc<dyn Capability>
        });

        let error = build_agent(BuildAgentOptions {
            model: Some("openai:test-model".parse().unwrap()),
            config: Some(Config::default()),
            registry: Some(registry),
            existing_capabilities: None,
            ..BuildAgentOptions::default()
        })
        .err()
        .expect("ambiguous workspace providers must fail assembly");

        assert!(matches!(
            error,
            BuildAgentError::SingletonResourceCollision {
                resource: "workspace_dirs",
                first_capability,
                second_capability,
            } if first_capability == "workspace-a" && second_capability == "workspace-b"
        ));
    }

    #[test]
    fn build_agent_rejects_ambiguous_code_intelligence_providers() {
        let registry = Arc::new(Registry::new());
        capabilities_core::register_capability(&registry, |_| {
            Arc::new(CodeProviderCap("code-a")) as Arc<dyn Capability>
        });
        capabilities_core::register_capability(&registry, |_| {
            Arc::new(CodeProviderCap("code-b")) as Arc<dyn Capability>
        });

        let error = build_agent(BuildAgentOptions {
            model: Some("openai:test-model".parse().unwrap()),
            config: Some(Config::default()),
            registry: Some(registry),
            existing_capabilities: None,
            ..BuildAgentOptions::default()
        })
        .err()
        .expect("ambiguous code-intelligence providers must fail assembly");

        assert_singleton_collision(error, "code_intelligence", "code-a", "code-b");
    }

    #[test]
    fn build_agent_rejects_ambiguous_history_maintainers() {
        let registry = Arc::new(Registry::new());
        capabilities_core::register_capability(&registry, |_| {
            Arc::new(HistoryProviderCap("history-a")) as Arc<dyn Capability>
        });
        capabilities_core::register_capability(&registry, |_| {
            Arc::new(HistoryProviderCap("history-b")) as Arc<dyn Capability>
        });

        let error = build_agent(BuildAgentOptions {
            model: Some("openai:test-model".parse().unwrap()),
            config: Some(Config::default()),
            registry: Some(registry),
            existing_capabilities: None,
            ..BuildAgentOptions::default()
        })
        .err()
        .expect("ambiguous history maintainers must fail assembly");

        assert_singleton_collision(error, "history_maintainer", "history-a", "history-b");
    }

    #[test]
    fn agent_bundle_new_rejects_ambiguous_capability_resources() {
        let code_agent = test_agent(vec![
            Arc::new(CodeProviderCap("code-a")),
            Arc::new(CodeProviderCap("code-b")),
        ]);
        let code_error = AgentBundle::new(
            code_agent,
            Arc::new(Config::default()),
            Some("openai:test-model".parse().unwrap()),
            None,
            Vec::new(),
        )
        .err()
        .expect("public bundle constructor must reject ambiguous code providers");
        assert_singleton_collision(code_error, "code_intelligence", "code-a", "code-b");

        let history_agent = test_agent(vec![
            Arc::new(HistoryProviderCap("history-a")),
            Arc::new(HistoryProviderCap("history-b")),
        ]);
        let history_error = AgentBundle::new(
            history_agent,
            Arc::new(Config::default()),
            Some("openai:test-model".parse().unwrap()),
            None,
            Vec::new(),
        )
        .err()
        .expect("public bundle constructor must reject ambiguous history maintainers");
        assert_singleton_collision(
            history_error,
            "history_maintainer",
            "history-a",
            "history-b",
        );
    }

    #[test]
    fn build_agent_rejects_ambiguous_session_memory_and_binds_the_sole_one() {
        struct MemoryCap(&'static str, Arc<dyn SessionMemory>);

        impl Capability for MemoryCap {
            fn name(&self) -> &'static str {
                self.0
            }

            fn session_memory(&self) -> Option<Arc<dyn SessionMemory>> {
                Some(self.1.clone())
            }
        }

        struct Probe(Arc<Mutex<bool>>);

        impl Capability for Probe {
            fn name(&self) -> &'static str {
                "memory-probe"
            }

            fn bind_resources(&self, resources: &CapabilityResources) {
                *self.0.lock().unwrap_or_else(PoisonError::into_inner) =
                    resources.session_memory().is_some();
            }
        }

        let home = tempfile::TempDir::new().unwrap();
        let memory: Arc<dyn SessionMemory> =
            Arc::new(capability_memory::FileMemory::at(home.path().to_path_buf()));
        let registry = Arc::new(Registry::new());
        let first = memory.clone();
        capabilities_core::register_capability(&registry, move |_| {
            Arc::new(MemoryCap("memory-a", first.clone())) as Arc<dyn Capability>
        });
        let bound = Arc::new(Mutex::new(false));
        let probe_bound = bound.clone();
        capabilities_core::register_capability(&registry, move |_| {
            Arc::new(Probe(probe_bound.clone())) as Arc<dyn Capability>
        });
        let bundle = build_agent(BuildAgentOptions {
            model: Some("openai:test-model".parse().unwrap()),
            config: Some(Config::default()),
            registry: Some(registry.clone()),
            existing_capabilities: None,
            ..BuildAgentOptions::default()
        })
        .expect("one memory provider is valid");
        assert!(bundle.session_memory().is_some());
        assert!(*bound.lock().unwrap_or_else(PoisonError::into_inner));

        let second = memory.clone();
        capabilities_core::register_capability(&registry, move |_| {
            Arc::new(MemoryCap("memory-b", second.clone())) as Arc<dyn Capability>
        });
        let error = build_agent(BuildAgentOptions {
            model: Some("openai:test-model".parse().unwrap()),
            config: Some(Config::default()),
            registry: Some(registry),
            existing_capabilities: None,
            ..BuildAgentOptions::default()
        })
        .err()
        .expect("two memory providers must fail assembly");
        assert_singleton_collision(error, "session_memory", "memory-a", "memory-b");
    }

    #[test]
    fn invalid_tool_metadata_is_a_typed_build_error() {
        let invalid = Tool::from_def(
            model::ToolDef::new(
                "bad_tool",
                "",
                serde_json::json!({"type": "object", "properties": {}}),
            ),
            |_ctx: CapabilityContext, _args| async { Ok("{}".to_string()) },
        );

        let error = ensure_tool_metadata(&[invalid]).expect_err("empty description must fail");
        assert!(matches!(
            error,
            BuildAgentError::InvalidToolMetadata(message)
                if message.contains("bad_tool") && message.contains("empty description")
        ));
    }

    /// The former `build_agent_propagates_model_resolution_errors` test is gone:
    /// `BuildAgentOptions::model` is a `ModelRef`, so a malformed selection
    /// cannot reach `build_agent`: its shape is checked where the string is
    /// accepted (`model::provider`'s parse tests), and a provider nothing
    /// configures resolves to a handle that says so on every request.
    #[test]
    fn build_agent_configures_reused_capabilities_on_reload() {
        struct ConfigureCap {
            seen: Arc<Mutex<Vec<String>>>,
        }
        impl Capability for ConfigureCap {
            fn name(&self) -> &'static str {
                "configure-test-cap"
            }
            fn configure(&self, cfg: &Config) {
                self.seen
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push(cfg.capability_config_str("configure-test-cap", "value", ""));
            }
        }

        let registry = Arc::new(Registry::new());
        let seen = Arc::new(Mutex::new(Vec::new()));
        let seen_for_factory = seen.clone();
        capabilities_core::register_capability(&registry, move |_| {
            Arc::new(ConfigureCap {
                seen: seen_for_factory.clone(),
            }) as Arc<dyn Capability>
        });

        let mut cfg1 = Config::default();
        cfg1.set_capability_config_str("configure-test-cap", "value", "first");
        let bundle1 = build_agent(BuildAgentOptions {
            model: Some("openai:test-model".parse().unwrap()),
            config: Some(cfg1),
            registry: Some(registry.clone()),
            existing_capabilities: None,
            ..BuildAgentOptions::default()
        })
        .expect("valid first bundle");

        let mut cfg2 = (*bundle1.config).clone();
        cfg2.set_capability_config_str("configure-test-cap", "value", "second");
        let _bundle2 = build_agent(BuildAgentOptions {
            model: Some("openai:test-model".parse().unwrap()),
            config: Some(cfg2),
            registry: Some(registry),
            existing_capabilities: Some((
                bundle1.config.clone(),
                bundle1.capability_set(),
                bundle1.session_states(),
            )),
            ..BuildAgentOptions::default()
        })
        .expect("valid rebuilt bundle");

        let got = seen.lock().unwrap_or_else(PoisonError::into_inner).clone();
        assert_eq!(got, ["first", "second"]);
    }

    /// The secret store the client gave reaches the capabilities, and a
    /// rebuild (a model or config switch) binds it again: one that dropped it
    /// would leave every MCP server's key missing from then on.
    #[test]
    fn a_rebuild_binds_the_secret_store_again() {
        struct StoreCap {
            bound: Arc<Mutex<Vec<bool>>>,
        }
        impl Capability for StoreCap {
            fn name(&self) -> &'static str {
                "secret-store-test-cap"
            }

            fn bind_resources(&self, resources: &CapabilityResources) {
                self.bound
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push(resources.credentials().is_some());
            }
        }

        let registry = Arc::new(Registry::new());
        let bound = Arc::new(Mutex::new(Vec::new()));
        let for_factory = bound.clone();
        capabilities_core::register_capability(&registry, move |_| {
            Arc::new(StoreCap {
                bound: for_factory.clone(),
            }) as Arc<dyn Capability>
        });
        let store: Arc<dyn CredentialStore> = Arc::new(config::credentials::MemoryStore::new());
        let first = build_agent(BuildAgentOptions {
            model: Some("openai:test-model".parse().unwrap()),
            config: Some(Config::default()),
            registry: Some(registry),
            secret_store: Some(store),
            ..BuildAgentOptions::default()
        })
        .expect("valid first bundle");
        let cfg = (*first.config).clone();
        build_agent(crate::session::support::build_main_agent_options(
            Some("openai:other-model".parse().unwrap()),
            cfg,
            Some(&first),
        ))
        .expect("valid rebuilt bundle");

        assert_eq!(
            *bound.lock().unwrap_or_else(PoisonError::into_inner),
            [true, true]
        );
    }

    #[test]
    fn build_agent_binds_typed_resources_before_configuration() {
        struct TestCodeIntelligence;

        #[async_trait::async_trait]
        impl CodeIntelligence for TestCodeIntelligence {
            async fn repo_map(
                &self,
                _request: RepoMapRequest,
            ) -> Result<serde_json::Value, String> {
                Err("unused in resource binding test".to_string())
            }

            async fn detect_languages(
                &self,
                _request: DetectLanguagesRequest,
            ) -> Result<serde_json::Value, String> {
                Err("unused in resource binding test".to_string())
            }

            async fn ast_search(
                &self,
                _request: AstSearchRequest,
            ) -> Result<serde_json::Value, String> {
                Err("unused in resource binding test".to_string())
            }
        }

        struct ProviderCap;
        impl Capability for ProviderCap {
            fn name(&self) -> &'static str {
                "resource-provider-test-cap"
            }

            fn code_intelligence(&self) -> Option<Arc<dyn CodeIntelligence>> {
                Some(Arc::new(TestCodeIntelligence))
            }
        }

        struct ConsumerCap {
            events: Arc<Mutex<Vec<&'static str>>>,
        }
        impl Capability for ConsumerCap {
            fn name(&self) -> &'static str {
                "resource-consumer-test-cap"
            }

            fn bind_resources(&self, resources: &CapabilityResources) {
                if resources.code_intelligence().is_some() {
                    self.events
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .push("bind");
                }
            }

            fn configure(&self, _cfg: &Config) {
                self.events
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push("configure");
            }
        }

        let registry = Arc::new(Registry::new());
        capabilities_core::register_capability(&registry, |_| {
            Arc::new(ProviderCap) as Arc<dyn Capability>
        });
        let events = Arc::new(Mutex::new(Vec::new()));
        let consumer_events = events.clone();
        capabilities_core::register_capability(&registry, move |_| {
            Arc::new(ConsumerCap {
                events: consumer_events.clone(),
            }) as Arc<dyn Capability>
        });

        build_agent(BuildAgentOptions {
            model: Some("openai:test-model".parse().unwrap()),
            config: Some(Config::default()),
            registry: Some(registry),
            existing_capabilities: None,
            ..BuildAgentOptions::default()
        })
        .expect("valid bundle with typed resource provider");

        assert_eq!(
            *events.lock().unwrap_or_else(PoisonError::into_inner),
            ["bind", "configure"]
        );
    }

    #[test]
    fn failed_rebuild_does_not_mutate_reused_capability_bindings() {
        struct MutableWorkspaceCap {
            root: Arc<Mutex<std::path::PathBuf>>,
        }
        impl Capability for MutableWorkspaceCap {
            fn name(&self) -> &'static str {
                "mutable-workspace-test-cap"
            }

            fn workspace_dirs(&self) -> Option<Vec<std::path::PathBuf>> {
                Some(vec![self
                    .root
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .clone()])
            }
        }

        struct BindingProbeCap {
            bindings: Arc<Mutex<Vec<std::path::PathBuf>>>,
        }
        impl Capability for BindingProbeCap {
            fn name(&self) -> &'static str {
                "binding-probe-test-cap"
            }

            fn bind_resources(&self, resources: &CapabilityResources) {
                let workspace_dirs = resources.workspace_dirs();
                if let Some(root) = workspace_dirs.first() {
                    self.bindings
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .push(root.clone());
                }
            }
        }

        struct ConditionalToolCap {
            invalid: Arc<AtomicBool>,
        }
        impl Capability for ConditionalToolCap {
            fn name(&self) -> &'static str {
                "conditional-tool-test-cap"
            }

            fn tools(&self) -> Vec<Tool<CapabilityContext>> {
                let description = if self.invalid.load(Ordering::SeqCst) {
                    ""
                } else {
                    "A valid test tool."
                };
                vec![Tool::from_def(
                    model::ToolDef::new(
                        "conditional_test_tool",
                        description,
                        serde_json::json!({"type": "object", "properties": {}}),
                    ),
                    |_ctx: CapabilityContext, _args| async { Ok("{}".to_string()) },
                )]
            }
        }

        let root = Arc::new(Mutex::new(std::path::PathBuf::from("old-root")));
        let bindings = Arc::new(Mutex::new(Vec::new()));
        let invalid = Arc::new(AtomicBool::new(false));
        let registry = Arc::new(Registry::new());

        let workspace: Arc<dyn Capability> = Arc::new(MutableWorkspaceCap { root: root.clone() });
        let probe: Arc<dyn Capability> = Arc::new(BindingProbeCap {
            bindings: bindings.clone(),
        });
        let conditional_tool: Arc<dyn Capability> = Arc::new(ConditionalToolCap {
            invalid: invalid.clone(),
        });
        capabilities_core::register_capability(&registry, move |_| workspace.clone());
        capabilities_core::register_capability(&registry, move |_| probe.clone());
        capabilities_core::register_capability(&registry, move |_| conditional_tool.clone());

        let bundle = build_agent(BuildAgentOptions {
            model: Some("openai:test-model".parse().unwrap()),
            config: Some(Config::default()),
            registry: Some(registry.clone()),
            existing_capabilities: None,
            ..BuildAgentOptions::default()
        })
        .expect("initial bundle should bind the original workspace");
        assert_eq!(
            *bindings.lock().unwrap_or_else(PoisonError::into_inner),
            [std::path::PathBuf::from("old-root")]
        );

        *root.lock().unwrap_or_else(PoisonError::into_inner) =
            std::path::PathBuf::from("candidate-root");
        invalid.store(true, Ordering::SeqCst);
        let error = build_agent(BuildAgentOptions {
            model: Some("openai:test-model".parse().unwrap()),
            config: Some((*bundle.config).clone()),
            registry: Some(registry),
            existing_capabilities: Some((
                bundle.config.clone(),
                bundle.capability_set(),
                bundle.session_states(),
            )),
            ..BuildAgentOptions::default()
        })
        .err()
        .expect("invalid candidate metadata must reject the rebuild");

        assert!(matches!(error, BuildAgentError::InvalidToolMetadata(_)));
        assert_eq!(
            *bindings.lock().unwrap_or_else(PoisonError::into_inner),
            [std::path::PathBuf::from("old-root")],
            "failed candidate assembly must not rebind the live capability Arc"
        );
    }

    #[test]
    fn bundle_capabilities_are_agent_owned_allocation() {
        struct MarkerCap;
        impl Capability for MarkerCap {
            fn name(&self) -> &'static str {
                "marker-cap"
            }
        }

        let registry = Arc::new(Registry::new());
        capabilities_core::register_capability(&registry, |_| {
            Arc::new(MarkerCap) as Arc<dyn Capability>
        });

        let bundle = build_agent(BuildAgentOptions {
            model: Some("openai:test-model".parse().unwrap()),
            config: Some(Config::default()),
            registry: Some(registry),
            existing_capabilities: None,
            ..BuildAgentOptions::default()
        })
        .expect("valid bundle");

        let bundle_set = bundle.capability_set();
        let agent_set = bundle.runner.capability_set();
        assert!(std::ptr::eq(
            bundle_set.as_slice().as_ptr(),
            agent_set.as_slice().as_ptr()
        ));
        assert_eq!(bundle.capability_count(), 1);
        assert_eq!(bundle_set.as_slice()[0].name(), "marker-cap");
    }

    /// The SDK declares `effort` itself, for the model's provider and at the
    /// configured default; no capability can take the name, and `/status`
    /// shows the session's level. With no model there is no effort.
    #[test]
    fn the_sdk_declares_effort_for_the_models_provider() {
        struct EffortCap;
        impl Capability for EffortCap {
            fn name(&self) -> &'static str {
                "effort-cap"
            }
            fn live_settings(&self) -> Vec<LiveSetting> {
                vec![LiveSetting::new(crate::EFFORT_SETTING, vec!["x"], "x")]
            }
        }
        let registry = Arc::new(Registry::new());
        capabilities_core::register_capability(&registry, |_| {
            Arc::new(EffortCap) as Arc<dyn Capability>
        });
        let mut cfg = Config::default();
        cfg.set_effort(&model::ProviderName::anthropic(), "max");
        let build = |model: Option<ModelRef>| {
            build_agent(BuildAgentOptions {
                model,
                config: Some(cfg.clone()),
                registry: Some(registry.clone()),
                existing_capabilities: None,
                ..BuildAgentOptions::default()
            })
            .expect("valid bundle")
        };

        let bundle = build(Some("anthropic:test-model".parse().unwrap()));
        let settings = bundle.live_settings();
        assert_eq!(settings.len(), 3, "the capability's `effort` is ignored");
        assert_eq!(settings[1].name, crate::THINKING_SETTING);
        assert_eq!(settings[1].default, "on");
        assert_eq!(
            settings[1].key,
            crate::thinking_key(&model::ProviderName::anthropic())
        );
        assert_eq!(settings[2].name, capabilities_core::PROFILE_SETTING);
        assert_eq!(settings[0].default, "max");
        assert_eq!(
            settings[0].key,
            crate::effort_key(&model::ProviderName::anthropic())
        );
        assert_eq!(
            bundle.set_session_setting("s", "effort", "HIGH"),
            Ok("high")
        );
        assert_eq!(bundle.session_setting("s", "effort"), Some("high"));
        assert_eq!(bundle.session_setting("other", "effort"), Some("max"));
        // `off` is not a level, and an engine with no recorded off switch
        // cannot be told thinking is off: the setting says so.
        assert!(bundle.set_session_setting("s", "effort", "off").is_err());
        let refused = bundle
            .set_session_setting("s", "thinking", "off")
            .expect_err("no off switch is recorded for this engine");
        assert!(refused.contains("off switch"), "{refused}");
        assert_eq!(bundle.session_setting("s", "thinking"), Some("on"));
        assert_eq!(bundle.set_session_setting("s", "thinking", "on"), Ok("on"));
        assert_eq!(
            bundle.status_rows(&bundle.session_context("s")),
            vec![
                StatusRow::new("reasoning", "Effort: high"),
                StatusRow::new("profile", "agents")
            ]
        );

        let unset = build(None);
        let effort = unset.live_settings();
        let effort = effort.iter().find(|s| s.name == crate::EFFORT_SETTING);
        assert_eq!(effort.map(|s| s.default), Some("x"), "the capability's");
        assert!(unset.set_session_setting("s", "effort", "high").is_err());
    }

    /// The SDK declares `profile` itself, at the configured default, for
    /// every bundle; no capability can take the name. Each session keeps its
    /// own, which its `/status` rows and its slash commands follow.
    #[test]
    fn the_sdk_declares_the_profile_and_each_session_keeps_its_own() {
        struct ProfileCap;
        impl Capability for ProfileCap {
            fn name(&self) -> &'static str {
                "profile-cap"
            }
            fn live_settings(&self) -> Vec<LiveSetting> {
                vec![LiveSetting::new(
                    capabilities_core::PROFILE_SETTING,
                    vec!["x"],
                    "x",
                )]
            }
            fn dynamic_slash_commands(&self, ctx: &CapabilityContext) -> Vec<SlashCommandSpec> {
                // A real capability keeps the configured default from `configure`.
                let profile = ctx.session_state.profile(config::Profile::Claude);
                vec![SlashCommandSpec::new(
                    format!("{}-skill", profile.as_str()),
                    "a skill",
                )]
            }
        }
        let registry = Arc::new(Registry::new());
        capabilities_core::register_capability(&registry, |_| {
            Arc::new(ProfileCap) as Arc<dyn Capability>
        });
        let mut cfg = Config::default();
        cfg.set_profile(config::Profile::Claude);
        let bundle = build_agent(BuildAgentOptions {
            model: None,
            config: Some(cfg),
            registry: Some(registry),
            existing_capabilities: None,
            ..BuildAgentOptions::default()
        })
        .expect("valid bundle");

        let settings = bundle.live_settings();
        assert_eq!(settings.len(), 1, "the capability's `profile` is ignored");
        assert_eq!(settings[0].default, "claude");
        assert_eq!(
            bundle.set_session_setting("a", "profile", "AGENTS"),
            Ok("agents")
        );
        assert!(bundle.set_session_setting("a", "profile", "x").is_err());
        assert_eq!(bundle.session_setting("a", "profile"), Some("agents"));
        assert_eq!(bundle.session_setting("b", "profile"), Some("claude"));
        assert_eq!(
            bundle.status_rows(&bundle.session_context("a")),
            vec![StatusRow::new("profile", "agents")]
        );
        let skills = |session_id: &str| -> Vec<String> {
            bundle
                .slash_commands(session_id)
                .into_iter()
                .map(|command| command.name)
                .collect()
        };
        assert_eq!(skills("a"), ["agents-skill"]);
        assert_eq!(skills("b"), ["claude-skill"]);
        assert_eq!(skills(""), ["claude-skill"], "no session: the default");
    }

    fn plain_bundle(registry: Arc<Registry>) -> AgentBundle {
        build_agent(BuildAgentOptions {
            model: Some("openai:test-model".parse().unwrap()),
            config: Some(Config::default()),
            registry: Some(registry),
            existing_capabilities: None,
            ..BuildAgentOptions::default()
        })
        .expect("valid bundle")
    }

    #[tokio::test]
    async fn session_context_derives_state_from_the_id_and_reset_drops_it() {
        let bundle = plain_bundle(Arc::new(Registry::new()));
        let first = bundle.session_context("session-a");
        assert_eq!(first.session_id.as_ref(), "session-a");
        first.session_state.set("cap", "key", 1_u32);

        let again = bundle.session_context("session-a");
        assert_eq!(*again.session_state.get::<u32>("cap", "key").unwrap(), 1);
        assert!(bundle
            .session_context("session-b")
            .session_state
            .get::<u32>("cap", "key")
            .is_none());
        assert_eq!(again.workspace_dirs, bundle.workspace_dirs());

        // A boundary for another session leaves this one's state alone.
        bundle
            .reset_session_of("session-b", SessionSource::New)
            .await;
        assert_eq!(
            *bundle
                .session_context("session-a")
                .session_state
                .get::<u32>("cap", "key")
                .unwrap(),
            1
        );
        bundle
            .reset_session_of("session-a", SessionSource::New)
            .await;
        assert!(bundle
            .session_context("session-a")
            .session_state
            .get::<u32>("cap", "key")
            .is_none());

        bundle
            .session_context("session-a")
            .session_state
            .set("cap", "key", 1_u32);
        bundle.reset_session().await;
        assert!(bundle
            .session_context("session-a")
            .session_state
            .get::<u32>("cap", "key")
            .is_none());
    }

    #[test]
    fn a_stateless_context_keeps_nothing_between_runs() {
        let bundle = plain_bundle(Arc::new(Registry::new()));
        let first = bundle.stateless_context();
        first.session_state.set("cap", "key", 1_u32);

        let second = bundle.stateless_context();
        assert!(second.session_state.get::<u32>("cap", "key").is_none());
        assert!(bundle
            .session_context("")
            .session_state
            .get::<u32>("cap", "key")
            .is_none());
        assert!(second.session_id.is_empty());
        assert_eq!(second.workspace_dirs, bundle.workspace_dirs());
    }

    #[tokio::test]
    async fn a_status_report_registers_no_session_state() {
        let bundle = plain_bundle(Arc::new(Registry::new()));
        let _ = bundle.status_report("").await;
        assert!(!bundle.session_states.contains(""));
    }

    #[test]
    fn a_rebuild_keeps_every_sessions_state() {
        let registry = Arc::new(Registry::new());
        let bundle = plain_bundle(registry.clone());
        bundle
            .session_context("session-a")
            .session_state
            .set("cap", "key", 7_u32);
        let rebuilt = build_agent(BuildAgentOptions {
            model: Some("openai:other-model".parse().unwrap()),
            config: Some((*bundle.config).clone()),
            registry: Some(registry),
            existing_capabilities: Some((
                bundle.config.clone(),
                bundle.capability_set(),
                bundle.session_states(),
            )),
            ..BuildAgentOptions::default()
        })
        .expect("valid rebuild");
        assert_eq!(
            *rebuilt
                .session_context("session-a")
                .session_state
                .get::<u32>("cap", "key")
                .unwrap(),
            7
        );
    }
}

#[cfg(test)]
mod revert_tests;
#[cfg(test)]
mod shell_tests;
