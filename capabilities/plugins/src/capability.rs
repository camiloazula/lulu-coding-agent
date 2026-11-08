use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError, RwLock};

use async_trait::async_trait;
use capabilities_core::plugin_wire::{
    AckReply, AfterFinishIn, AfterFinishReply, AfterToolIn, AfterToolReply, BeforeFinishIn,
    BeforeFinishReply, BeforeRequestIn, BeforeRequestReply, BeforeTurnIn, BeforeTurnReply,
    EgressGateReply, HookPoint, SessionEndIn, SessionEndReason, SessionSource, SessionStartIn,
    ToolGateIn, ToolGateReply, ToolPhase, TurnCommon,
};
use capabilities_core::{
    Capability, CapabilityContext, CapabilityKind, OutputVerdict, PluginMcpServer,
    PluginMcpServers, PluginSkillRoot, PluginSkillRoots, RequestEdit, StatusRow, ToolGate,
};
use config::{Profile, StorageDirs};
use serde::Serialize;
use serde_json::Value;

use crate::config_access::PluginsConfigExt as _;
use crate::discovery::{discover, Roots};
use crate::hooks::HookSpec;
use crate::plugin::{Found, Plugin};
use crate::runner::{run_hook, AsyncProcesses, AsyncStart, Outcome, RunContext};
use crate::status::{state_of, status_rows, PluginState};
use crate::trust::hash_pinned;

/// A plugin that runs: loaded, switched on and trusted. The dispatcher's
/// order is the order of the list: global before project, then by name.
struct Active {
    plugin: Plugin,
    /// Its `async` processes, kept across a reload while it stays on.
    processes: Arc<AsyncProcesses>,
}

impl Active {
    /// The entry for `point`, when it is one that runs.
    fn spec(&self, point: HookPoint) -> Option<&HookSpec> {
        self.plugin
            .hooks
            .entries
            .get(&point)
            .filter(|spec| spec.runs())
    }
}

/// What a scan found and the config said about it, shared by the capability
/// and everything that reads it. A reload replaces it whole.
#[derive(Default)]
struct PluginsState {
    found: RwLock<Vec<Found>>,
    off: RwLock<HashSet<String>>,
    pins: RwLock<HashMap<String, String>>,
    workspace_dirs: RwLock<Arc<[PathBuf]>>,
    /// The storage the agent was built with, when it was given one.
    resource_storage: RwLock<Option<StorageDirs>>,
    /// The plugins that run, in order, as the last [`Capability::configure`]
    /// left them.
    active: RwLock<Arc<Vec<Active>>>,
    /// The configured profile, for a session that chose none.
    default_profile: RwLock<Option<Profile>>,
    /// What the credential store names, removed from a hook's environment.
    secret_env: RwLock<Vec<String>>,
    /// Each running plugin's `async` processes, by plugin name.
    processes: Mutex<HashMap<String, Arc<AsyncProcesses>>>,
    /// Set by `shutdown`: no `async` hook starts after it, so nothing is
    /// started that the kill has already passed.
    closed: AtomicBool,
}

/// The plugins capability: finds Agent Plugins folders and reports them. It
/// is registered after every other capability, so what it will run sees a
/// request each of them has edited.
#[derive(Clone, Default)]
pub struct PluginsCapability {
    state: Arc<PluginsState>,
    /// Where plugins live, when a client names it here; else the storage the
    /// agent was built with, else Lulu's home.
    storage: Option<StorageDirs>,
}

impl PluginsCapability {
    /// A capability that reads plugins under `dirs` instead of Lulu's home.
    #[must_use]
    pub fn with_storage(dirs: StorageDirs) -> Self {
        Self {
            state: Arc::default(),
            storage: Some(dirs),
        }
    }

    /// Every plugin the last scan found, in the order the dispatcher runs them:
    /// global before project, then by name.
    #[must_use]
    pub fn found(&self) -> Vec<Found> {
        self.state
            .found
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// The state of `found` under the config the last [`Capability::configure`]
    /// read.
    #[must_use]
    pub fn state_of(&self, found: &Found) -> PluginState {
        let off = self
            .state
            .off
            .read()
            .unwrap_or_else(PoisonError::into_inner);
        let pins = self
            .state
            .pins
            .read()
            .unwrap_or_else(PoisonError::into_inner);
        state_of(found, &off, &pins)
    }

    /// Make the plugins that are on and trusted the ones the hooks run, in
    /// the order of `found`. A plugin that stays on keeps its `async`
    /// processes; one that is turned off or gone loses them (dropping them
    /// kills them).
    fn publish_active(
        &self,
        found: &[Found],
        off: &HashSet<String>,
        pins: &HashMap<String, String>,
    ) {
        let mut processes = self
            .state
            .processes
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let mut kept = HashMap::new();
        let mut active = Vec::new();
        for entry in found {
            let Some(plugin) = entry.plugin() else {
                continue;
            };
            if state_of(entry, off, pins) != PluginState::On {
                continue;
            }
            let handle = processes.remove(&plugin.name).unwrap_or_default();
            kept.insert(plugin.name.clone(), Arc::clone(&handle));
            active.push(Active {
                plugin: plugin.clone(),
                processes: handle,
            });
        }
        *processes = kept;
        drop(processes);
        *self
            .state
            .active
            .write()
            .unwrap_or_else(PoisonError::into_inner) = Arc::new(active);
    }

    fn active(&self) -> Arc<Vec<Active>> {
        Arc::clone(
            &self
                .state
                .active
                .read()
                .unwrap_or_else(PoisonError::into_inner),
        )
    }

    /// The profile `ctx`'s session uses: its own choice, else the configured one.
    fn profile_of(&self, ctx: &CapabilityContext) -> &'static str {
        let default = self
            .state
            .default_profile
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .unwrap_or(config::DEFAULT_PROFILE);
        ctx.session_state.profile(default).as_str()
    }

    fn common(&self, active: &Active, ctx: &CapabilityContext) -> TurnCommon {
        TurnCommon::new(&active.plugin.name, self.profile_of(ctx), ctx)
    }

    /// What a run of one of `active`'s hooks needs, for the session `session`
    /// (empty at a boundary, which has none).
    fn run_context(&self, active: &Active, session: &str) -> RunContext {
        RunContext {
            plugin: active.plugin.name.clone(),
            dir: active.plugin.plugin_root().to_path_buf(),
            data_dir: active.plugin.plugin_data().to_path_buf(),
            session: session.to_owned(),
            secret_env: self
                .state
                .secret_env
                .read()
                .unwrap_or_else(PoisonError::into_inner)
                .clone(),
        }
    }

    /// The first workspace folder: the `cwd` a boundary hook is told.
    fn workspace_cwd(&self) -> String {
        self.state
            .workspace_dirs
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .first()
            .map(|dir| dir.to_string_lossy().into_owned())
            .unwrap_or_default()
    }

    /// Run an observe-only hook: an `async` one is started in the background
    /// (never after `shutdown`) and the reply of a synchronous one is read
    /// and dropped. A failure is logged by the runner and changes nothing.
    async fn observe(
        &self,
        active: &Active,
        point: HookPoint,
        spec: &HookSpec,
        run: &RunContext,
        input: impl Serialize + Send,
    ) {
        if spec.is_async {
            if self.state.closed.load(Ordering::SeqCst) {
                tracing::debug!(
                    plugin = %active.plugin.name, hook = %point.as_str(),
                    "async hook not started: the plugins capability is shut down"
                );
                return;
            }
            let _ = active.processes.start(run, point, spec, input);
        } else {
            let _ = run_hook::<AckReply>(run, point, spec, input).await;
        }
    }

    /// One walk of `phase`'s gates over every plugin that runs: the first
    /// `Deny` wins and `Proceed` abstains. A plugin whose gate entry the
    /// loader refused denies every call, and one whose hook failed is a
    /// panicking gate, a `Deny` that says the gate failed. Only `before_tool`
    /// may rewrite the arguments.
    async fn gate(
        &self,
        phase: HookPoint,
        ctx: &CapabilityContext,
        name: &str,
        read_only: bool,
        args: &mut Value,
    ) -> ToolGate {
        let tool_phase = if phase == HookPoint::BeforeTool {
            ToolPhase::BeforeTool
        } else {
            ToolPhase::BeforeToolEgress
        };
        for active in self.active().iter() {
            if let Some(reason) = active.plugin.gate_refusal(phase) {
                return ToolGate::Deny(reason.to_owned());
            }
            let Some(spec) = active.spec(phase) else {
                continue;
            };
            if !spec.asks_about(name) {
                continue;
            }
            let input = ToolGateIn {
                common: self.common(active, ctx),
                phase: tool_phase,
                call_id: ctx.tool_call_id.to_string(),
                name: name.to_owned(),
                read_only,
                args: args.clone(),
            };
            let run = self.run_context(active, &ctx.session_id);
            let (verdict, updated) = if phase == HookPoint::BeforeTool {
                match run_hook::<ToolGateReply>(&run, phase, spec, input).await {
                    Outcome::Reply(reply) => reply.into_gate(),
                    Outcome::Failed(_) => (gate_failed(&active.plugin.name, phase), None),
                }
            } else {
                match run_hook::<EgressGateReply>(&run, phase, spec, input).await {
                    Outcome::Reply(reply) => (reply.into_gate(), None),
                    Outcome::Failed(_) => (gate_failed(&active.plugin.name, phase), None),
                }
            };
            if let Some(new_args) = updated {
                *args = new_args;
            }
            if matches!(verdict, ToolGate::Deny(_)) {
                return verdict;
            }
        }
        ToolGate::Proceed
    }

    fn roots(&self) -> Roots {
        let workspace = self
            .state
            .workspace_dirs
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        let given = self
            .state
            .resource_storage
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        match self.storage.clone().or(given) {
            Some(dirs) => Roots::in_storage(&dirs, &workspace),
            None => Roots::lulu(&workspace),
        }
    }
}

impl PluginSkillRoots for PluginsCapability {
    fn skill_roots(&self, cfg: &config::Config) -> Vec<PluginSkillRoot> {
        crate::skill_roots::skill_roots(cfg, &self.roots())
    }
}

impl PluginMcpServers for PluginsCapability {
    fn mcp_servers(&self, cfg: &config::Config) -> Vec<PluginMcpServer> {
        let mut servers = Vec::new();
        // A server runs only once its plugin's data folder exists, and MCP
        // starts it in the background right after this returns, ahead of this
        // capability's own `configure` (it is configured last). A folder that
        // cannot be made stops the stdio servers at their spawn, which says so
        // on each server's row.
        for plugin in crate::skill_roots::plugins_with_servers(cfg, &self.roots()) {
            if let Err(error) = plugin.ensure_data_dir() {
                tracing::warn!(
                    plugin = %plugin.name,
                    error = %error,
                    "cannot create the plugin's data folder"
                );
            }
            servers.extend(plugin.mcp_servers);
        }
        servers
    }
}

#[async_trait]
impl Capability for PluginsCapability {
    fn name(&self) -> &'static str {
        crate::config_access::CAPABILITY_ID
    }

    fn kind(&self) -> CapabilityKind {
        CapabilityKind::Open
    }

    fn description(&self) -> &'static str {
        "Skills, MCP servers and hooks from plugin folders"
    }

    fn plugin_skill_roots(&self) -> Option<Arc<dyn PluginSkillRoots>> {
        Some(Arc::new(self.clone()))
    }

    fn plugin_mcp_servers(&self) -> Option<Arc<dyn PluginMcpServers>> {
        Some(Arc::new(self.clone()))
    }

    fn bind_resources(&self, resources: &capabilities_core::CapabilityResources) {
        *self
            .state
            .workspace_dirs
            .write()
            .unwrap_or_else(PoisonError::into_inner) = resources.workspace_dirs();
        *self
            .state
            .resource_storage
            .write()
            .unwrap_or_else(PoisonError::into_inner) = resources.storage().cloned();
    }

    /// Scan the plugin folders again and read the switches and pins. It only
    /// reads the file system, and creates the data folder of each plugin that
    /// is on: no process starts and nothing waits on the network. A folder is
    /// hashed only when the config pins it.
    fn configure(&self, cfg: &config::Config) {
        *self
            .state
            .default_profile
            .write()
            .unwrap_or_else(PoisonError::into_inner) = Some(cfg.profile());
        *self
            .state
            .secret_env
            .write()
            .unwrap_or_else(PoisonError::into_inner) = cfg.secret_env_vars();
        let off = cfg.plugins_off();
        let pins = cfg.plugins_trusted_pins();
        let mut found = discover(&self.roots());
        hash_pinned(&mut found, &pins);
        for entry in &found {
            let Some(plugin) = entry.plugin() else {
                continue;
            };
            if state_of(entry, &off, &pins) != PluginState::On {
                continue;
            }
            if let Err(error) = plugin.ensure_data_dir() {
                tracing::warn!(
                    plugin = %plugin.name,
                    error = %error,
                    "cannot create the plugin's data folder"
                );
            }
        }
        self.publish_active(&found, &off, &pins);
        *self
            .state
            .found
            .write()
            .unwrap_or_else(PoisonError::into_inner) = found;
        *self
            .state
            .off
            .write()
            .unwrap_or_else(PoisonError::into_inner) = off;
        *self
            .state
            .pins
            .write()
            .unwrap_or_else(PoisonError::into_inner) = pins;
    }

    fn status_rows(&self, _ctx: &CapabilityContext) -> Vec<StatusRow> {
        let found = self
            .state
            .found
            .read()
            .unwrap_or_else(PoisonError::into_inner);
        let off = self
            .state
            .off
            .read()
            .unwrap_or_else(PoisonError::into_inner);
        let pins = self
            .state
            .pins
            .read()
            .unwrap_or_else(PoisonError::into_inner);
        status_rows(&found, &off, &pins)
    }

    async fn reset_session(&self, source: SessionSource) {
        let cwd = self.workspace_cwd();
        for active in self.active().iter() {
            let Some(spec) = active.spec(HookPoint::SessionStart) else {
                continue;
            };
            let input = SessionStartIn {
                protocol: capabilities_core::plugin_wire::Protocol,
                plugin: active.plugin.name.clone(),
                cwd: cwd.clone(),
                source,
            };
            let run = self.run_context(active, "");
            self.observe(active, HookPoint::SessionStart, spec, &run, input)
                .await;
        }
    }

    /// Close the door on `async` hooks, kill the ones that run, then run
    /// every plugin's `session_end` once, an `async` one waited for up to its
    /// timeout and then killed. Called again, it only kills again.
    async fn shutdown(&self, reason: SessionEndReason) {
        let first = !self.state.closed.swap(true, Ordering::SeqCst);
        let active = self.active();
        for entry in active.iter() {
            entry.processes.kill_all().await;
        }
        if !first {
            return;
        }
        let cwd = self.workspace_cwd();
        for entry in active.iter() {
            let Some(spec) = entry.spec(HookPoint::SessionEnd) else {
                continue;
            };
            let input = SessionEndIn {
                protocol: capabilities_core::plugin_wire::Protocol,
                plugin: entry.plugin.name.clone(),
                cwd: cwd.clone(),
                reason,
            };
            let run = self.run_context(entry, "");
            if spec.is_async {
                // The event that closes the session: started after the kill
                // above, its reply unread. Nothing outlives lulu, so it is
                // waited for up to its timeout, and then its group is killed;
                // the dispatcher's deadline, cancelling this, kills it too.
                if let AsyncStart::Started = entry.processes.start_for(
                    &run,
                    HookPoint::SessionEnd,
                    spec,
                    input,
                    spec.timeout,
                ) {
                    entry.processes.wait_all().await;
                }
            } else {
                let _ = run_hook::<AckReply>(&run, HookPoint::SessionEnd, spec, input).await;
            }
        }
    }

    async fn before_turn(&self, ctx: &CapabilityContext) -> Result<(), String> {
        for active in self.active().iter() {
            let Some(spec) = active.spec(HookPoint::BeforeTurn) else {
                continue;
            };
            let input = BeforeTurnIn {
                common: self.common(active, ctx),
            };
            let run = self.run_context(active, &ctx.session_id);
            match run_hook::<BeforeTurnReply>(&run, HookPoint::BeforeTurn, spec, input).await {
                Outcome::Reply(reply) => reply
                    .into_result()
                    .map_err(|reason| format!("plugin {}: {reason}", active.plugin.name))?,
                // A broken hook is a panicking hook: it aborts the turn.
                Outcome::Failed(_) => {
                    return Err(format!(
                        "the {} plugin's before_turn hook failed",
                        active.plugin.name
                    ));
                }
            }
        }
        Ok(())
    }

    async fn after_turn(&self, ctx: &CapabilityContext) {
        for active in self.active().iter() {
            let Some(spec) = active.spec(HookPoint::AfterTurn) else {
                continue;
            };
            let input = capabilities_core::plugin_wire::AfterTurnIn {
                common: self.common(active, ctx),
            };
            let run = self.run_context(active, &ctx.session_id);
            self.observe(active, HookPoint::AfterTurn, spec, &run, input)
                .await;
        }
    }

    async fn before_request(&self, ctx: &CapabilityContext, edit: &mut RequestEdit<'_>) {
        // The tools the plugins dropped from this request, for `add_tools`.
        let mut taken_off = Vec::new();
        for active in self.active().iter() {
            let Some(spec) = active.spec(HookPoint::BeforeRequest) else {
                continue;
            };
            let input = BeforeRequestIn::from_edit(self.common(active, ctx), ctx.dry_run, edit);
            let run = self.run_context(active, &ctx.session_id);
            if let Outcome::Reply(reply) =
                run_hook::<BeforeRequestReply>(&run, HookPoint::BeforeRequest, spec, input).await
            {
                reply.apply(edit, &mut taken_off);
            }
        }
    }

    async fn before_tool(
        &self,
        ctx: &CapabilityContext,
        name: &str,
        read_only: bool,
        args: &mut Value,
    ) -> ToolGate {
        self.gate(HookPoint::BeforeTool, ctx, name, read_only, args)
            .await
    }

    async fn before_tool_egress(
        &self,
        ctx: &CapabilityContext,
        name: &str,
        read_only: bool,
        args: &mut Value,
    ) -> ToolGate {
        self.gate(HookPoint::BeforeToolEgress, ctx, name, read_only, args)
            .await
    }

    async fn after_tool(
        &self,
        ctx: &CapabilityContext,
        name: &str,
        args: &Value,
        result: &mut String,
    ) {
        for active in self.active().iter() {
            let Some(spec) = active.spec(HookPoint::AfterTool) else {
                continue;
            };
            if !spec.asks_about(name) {
                continue;
            }
            let input = AfterToolIn {
                common: self.common(active, ctx),
                call_id: ctx.tool_call_id.to_string(),
                name: name.to_owned(),
                args: args.clone(),
                result: result.clone(),
            };
            let run = self.run_context(active, &ctx.session_id);
            if spec.is_async {
                self.observe(active, HookPoint::AfterTool, spec, &run, input)
                    .await;
            } else if let Outcome::Reply(reply) =
                run_hook::<AfterToolReply>(&run, HookPoint::AfterTool, spec, input).await
            {
                reply.apply(result);
            }
        }
    }

    async fn before_finish(&self, ctx: &CapabilityContext, output: &str) -> OutputVerdict {
        for active in self.active().iter() {
            let Some(spec) = active.spec(HookPoint::BeforeFinish) else {
                continue;
            };
            let input = BeforeFinishIn {
                common: self.common(active, ctx),
                draft: output.to_owned(),
            };
            let run = self.run_context(active, &ctx.session_id);
            // A failed hook is `Accept`, the in-tree fail-safe.
            if let Outcome::Reply(reply) =
                run_hook::<BeforeFinishReply>(&run, HookPoint::BeforeFinish, spec, input).await
            {
                if let verdict @ OutputVerdict::Retry(_) = reply.into_verdict() {
                    return verdict;
                }
            }
        }
        OutputVerdict::Accept
    }

    async fn after_finish(&self, ctx: &CapabilityContext, answer: &mut String) {
        for active in self.active().iter() {
            let Some(spec) = active.spec(HookPoint::AfterFinish) else {
                continue;
            };
            let input = AfterFinishIn {
                common: self.common(active, ctx),
                answer: answer.clone(),
            };
            let run = self.run_context(active, &ctx.session_id);
            if let Outcome::Reply(reply) =
                run_hook::<AfterFinishReply>(&run, HookPoint::AfterFinish, spec, input).await
            {
                reply.apply(answer);
            }
        }
    }
}

/// What a plugin's gate that failed counts as: a refusal that says so and
/// nothing of why (the log has that). A failed gate has not cleared the call.
fn gate_failed(plugin: &str, phase: HookPoint) -> ToolGate {
    ToolGate::Deny(format!(
        "the {plugin} plugin's {} gate failed and did not clear this call, so it was not run",
        phase.as_str()
    ))
}
