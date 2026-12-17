//! The plugins capability: its type, its state, how it finds and runs the plugins it holds,
//! and `impl Capability`; its hook and resource impls are in `capability/`.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};

use capabilities_core::plugin_wire::{
    AckReply, EgressGateReply, HookPoint, SessionSource, SessionStartIn, ToolGateIn, ToolGateReply,
    ToolPhase, TurnCommon,
};
use capabilities_core::RecoverPoisonedLock;
use capabilities_core::{
    CanonicalTool, Capability, CapabilityContext, CapabilityKind, PluginMcpServers,
    PluginSkillRoots, Provided, StatusRow, ToolClaims, ToolGate,
};
use config::{Profile, StorageDirs};
use serde::Serialize;
use serde_json::Value;

use crate::config_access::PluginsConfigExt as _;
use crate::discovery::{discover, Roots};
use crate::hooks::HookSpec;
use crate::plugin::{Found, Plugin};
use crate::runner::{run_hook, AsyncProcesses, HookOutcome, RunContext};
use crate::status::{state_of, status_rows, PluginState};
use crate::trust::{hash_pinned, PinWatch};

mod finish;
mod lifecycle;
mod resources;
mod slash;
mod tool_hooks;
mod turn;

pub(crate) use tool_hooks::clean_reason;
use tool_hooks::gate_failed;

/// A plugin that runs: loaded, switched on and trusted. The dispatcher's
/// order is the order of the list: global before project, then by name.
struct Active {
    plugin: Plugin,
    /// Its `async` processes, kept across a reload while it stays on.
    processes: Arc<AsyncProcesses>,
    /// For a project plugin: the check that its folder is still what was
    /// pinned, made at the plugin's first hook of each turn.
    watch: Option<Arc<PinWatch>>,
}

/// Whether the tool of the call belongs to a server of `plugin`: its owner is
/// `<server id>\n<tool>`, and a plugin's server id is `<plugin>/<server>`.
fn owned_by_plugin(ctx: &CapabilityContext, plugin: &str) -> bool {
    ctx.call
        .owner
        .as_deref()
        .and_then(|owner| owner.split('\n').next())
        .and_then(|server| server.split_once('/'))
        .is_some_and(|(owner, _)| owner == plugin)
}

impl Active {
    /// Whether the plugin may run now: a global plugin always; a project plugin
    /// while its folder is what its pin says, looked at once a turn (see
    /// [`PinWatch`]).
    fn trusted(&self) -> bool {
        self.watch
            .as_ref()
            .is_none_or(|watch| watch.holds_this_turn())
    }

    /// A turn (or a session) begins: the plugin's next hook looks at its
    /// folder again.
    fn next_turn(&self) {
        if let Some(watch) = &self.watch {
            watch.next_turn();
        }
    }

    /// The entry for `point`, when it is one that runs. The folder is looked
    /// at only for a plugin that has the entry.
    fn spec(&self, point: HookPoint) -> Option<&HookSpec> {
        let spec = self
            .plugin
            .hooks
            .entries
            .get(&point)
            .filter(|spec| spec.runs())?;
        self.trusted().then_some(spec)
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
    /// The canonical names the config switches off, as the last configure
    /// read them: no plugin owns one.
    switched_off: RwLock<BTreeSet<CanonicalTool>>,
    /// The OS sandbox's settings (the io capability's), as the last
    /// `configure` read them; the defaults (the sandbox on) before it.
    sandbox: RwLock<Option<capabilities_core::sandbox::Settings>>,
    /// Each running plugin's `async` processes, by plugin name.
    processes: Mutex<HashMap<String, Arc<AsyncProcesses>>>,
    /// Set by `shutdown`: no `async` hook starts after it, so nothing is
    /// started that the kill has already passed.
    closed: AtomicBool,
    /// Set when a session boundary reached this capability. A capability a
    /// rebuild created after the boundary has none, and starts the session
    /// for its plugins at its first turn.
    started: AtomicBool,
    /// Lulu's egress proxy for the servers plugins ask to have guarded:
    /// shared by every such plugin, and alive as long as this capability,
    /// which is as long as the MCP servers it hands over. A server's
    /// `EgressProxy` names this hub, and MCP tells servers apart by it, so a
    /// frontend that runs several agents on one MCP capability shares this
    /// capability between them too (the app's fleet, per folder).
    egress: Arc<crate::egress::EgressHub>,
}

/// The observe-only hook [`PluginsCapability::observe`] runs: the `point` it
/// is for, its `spec`, and the frontend `status` that shows it running, if
/// any.
struct ObservedHook<'hook> {
    point: HookPoint,
    spec: &'hook HookSpec,
    status: Option<&'hook capabilities_core::HookStatus>,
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
    /// Set by [`Self::without_sandbox`]: this host isolates its programs
    /// itself, and the plugins' programs run as they are.
    unsandboxed: bool,
}

impl PluginsCapability {
    /// A capability that reads plugins under `dirs` instead of Lulu's home.
    #[must_use]
    pub fn with_storage(dirs: StorageDirs) -> Self {
        Self {
            state: Arc::default(),
            storage: Some(dirs),
            unsandboxed: false,
        }
    }

    /// The same capability, its plugins' programs (hooks, MCP stdio servers)
    /// started as they are, outside the OS sandbox: for a host that isolates
    /// them itself (a container, a test binary, which cannot be the
    /// sandbox's launcher), as `LocalIo::without_sandbox` is for commands.
    #[must_use]
    pub fn without_sandbox(mut self) -> Self {
        self.unsandboxed = true;
        self
    }

    /// The sandbox settings a plugin's program runs under, or `None` to run
    /// it as it is.
    fn sandbox(&self) -> Option<capabilities_core::sandbox::Settings> {
        if self.unsandboxed {
            return None;
        }
        Some(
            self.state
                .sandbox
                .read()
                .recover_poisoned()
                .clone()
                .unwrap_or_default(),
        )
    }

    /// Every plugin the last scan found, in the order the dispatcher runs them:
    /// global before project, then by name.
    #[must_use]
    pub fn found(&self) -> Vec<Found> {
        self.state.found.read().recover_poisoned().clone()
    }

    /// The state of `found` under the config the last [`Capability::configure`]
    /// read.
    #[must_use]
    pub fn state_of(&self, found: &Found) -> PluginState {
        let found = self
            .found_now()
            .into_iter()
            .find(|entry| entry.dir == found.dir)
            .unwrap_or_else(|| found.clone());
        let found = &found;
        let off = self.state.off.read().recover_poisoned();
        let pins = self.state.pins.read().recover_poisoned();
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
        let mut processes = self.state.processes.lock().recover_poisoned();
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
                watch: PinWatch::of(plugin),
            });
        }
        *processes = kept;
        drop(processes);
        *self.state.active.write().recover_poisoned() = Arc::new(active);
    }

    fn active(&self) -> Arc<Vec<Active>> {
        Arc::clone(&self.state.active.read().recover_poisoned())
    }

    /// The profile `ctx`'s session uses: its own choice, else the configured one.
    fn profile_of(&self, ctx: &CapabilityContext) -> &'static str {
        let default = self
            .state
            .default_profile
            .read()
            .recover_poisoned()
            .unwrap_or(config::DEFAULT_PROFILE);
        ctx.session.state.profile(default).as_str()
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
            secret_env: active
                .plugin
                .secret_env(&self.state.secret_env.read().recover_poisoned()),
            sandbox: self.sandbox(),
        }
    }

    /// The first workspace folder: the `cwd` a boundary hook is told.
    fn workspace_cwd(&self) -> String {
        self.state
            .workspace_dirs
            .read()
            .recover_poisoned()
            .first()
            .map(|dir| dir.to_string_lossy().into_owned())
            .unwrap_or_default()
    }

    /// Whether `spec`'s hook, a hook of `plugin`, is asked about the call of
    /// `name`: by the name the tool has now, or, when the tool is one of this
    /// plugin's own servers, by the one it has at home
    /// (`CallScope::home`: a plugin's main server goes by another
    /// name while the user has a server of the plugin's name, and the hooks
    /// written for the first still apply). Another plugin's hooks, and hooks
    /// written for the user's own server, match the name it has now only.
    fn asked_about(spec: &HookSpec, ctx: &CapabilityContext, plugin: &str, name: &str) -> bool {
        spec.asks_about(name)
            || ctx
                .call
                .home
                .as_deref()
                .is_some_and(|home| owned_by_plugin(ctx, plugin) && spec.asks_about(home))
    }

    /// The word a frontend shows if the hook for `point` of `active` runs
    /// past 300 ms, up until the returned guard drops: the plugin's
    /// `status_message`, else `<plugin> · <hook>`
    /// ([`Plugin::hook_label`](crate::plugin::Plugin::hook_label)). Nothing
    /// where the run has no frontend to tell.
    fn word(
        active: &Active,
        point: HookPoint,
        status: Option<&capabilities_core::HookStatus>,
    ) -> Option<capabilities_core::HookStatusGuard> {
        status.map(|status| status.running(&active.plugin.hook_label(point)))
    }

    /// Run an observe-only hook: an `async` one is started in the background
    /// (never after `shutdown`) and the reply of a synchronous one is read
    /// and dropped. A failure is logged by the runner and changes nothing.
    async fn observe(
        &self,
        active: &Active,
        hook: ObservedHook<'_>,
        run: &RunContext,
        input: impl Serialize + Send,
    ) {
        let ObservedHook {
            point,
            spec,
            status,
        } = hook;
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
            let _word = Self::word(active, point, status);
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
                // A project plugin changed since it was trusted runs nothing,
                // and its gate is gone as an untrusted plugin's is.
                if !active.trusted() {
                    continue;
                }
                return ToolGate::deny(reason.to_owned());
            }
            let Some(spec) = active.spec(phase) else {
                continue;
            };
            if !Self::asked_about(spec, ctx, &active.plugin.name, name) {
                continue;
            }
            let input = ToolGateIn {
                common: self.common(active, ctx),
                phase: tool_phase,
                call_id: ctx.call.id.to_string(),
                name: name.to_owned(),
                read_only,
                args: args.clone(),
            };
            let run = self.run_context(active, &ctx.session.id);
            let _word = Self::word(active, phase, ctx.run.hook_status.as_ref());
            let (verdict, updated) = if phase == HookPoint::BeforeTool {
                match run_hook::<ToolGateReply>(&run, phase, spec, input).await {
                    HookOutcome::Reply(reply) => reply.into_gate(),
                    HookOutcome::Failed(_) => (gate_failed(&active.plugin.name, phase), None),
                }
            } else {
                match run_hook::<EgressGateReply>(&run, phase, spec, input).await {
                    HookOutcome::Reply(reply) => (reply.into_gate(), None),
                    HookOutcome::Failed(_) => (gate_failed(&active.plugin.name, phase), None),
                }
            };
            if let Some(new_args) = updated {
                *args = new_args;
            }
            if let ToolGate::Deny { reason, .. } = verdict {
                return ToolGate::deny(clean_reason(&reason));
            }
        }
        ToolGate::Proceed
    }

    /// Every running plugin's next hook looks at its folder again.
    fn next_turn(&self) {
        for active in self.active().iter() {
            active.next_turn();
        }
    }

    /// Run every plugin's `session_start` hook.
    async fn session_start(&self, source: SessionSource) {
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
            let hook = ObservedHook {
                point: HookPoint::SessionStart,
                spec,
                status: None,
            };
            self.observe(active, hook, &run, input).await;
        }
    }

    /// Scan the plugin folders and make `off` and `pins` the switches and
    /// pins in force. It only reads the file system, and creates the data
    /// folder of each plugin that is on: no process starts and nothing waits
    /// on the network. A folder is hashed only when `pins` pin it.
    fn scan(&self, off: HashSet<String>, pins: HashMap<String, String>) {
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
        *self.state.found.write().recover_poisoned() = found;
        *self.state.off.write().recover_poisoned() = off;
        *self.state.pins.write().recover_poisoned() = pins;
    }

    /// The plugins last scanned, a project plugin whose trust was dropped
    /// since the scan (its folder changed) shown unhashed, so it reads as
    /// untrusted everywhere it is shown.
    fn found_now(&self) -> Vec<Found> {
        let mut found = self.found();
        let active = self.active();
        for entry in &mut found {
            let dropped = active.iter().any(|loaded| {
                loaded.plugin.dir == entry.dir
                    && loaded.watch.as_ref().is_some_and(|watch| watch.dropped())
            });
            if dropped {
                if let crate::plugin::Discovered::Loaded(plugin) = &mut entry.discovered {
                    plugin.content_hash = None;
                }
            }
        }
        found
    }

    /// A capability that was shut down opens again, as a new one would: a
    /// shared instance (the app's, per folder) that a rebuild retired, the
    /// capability switched off, comes back when it is switched on, with its
    /// proxy and its `async` hooks, and its plugins' `session_start` runs
    /// before its next turn. Nothing waits.
    fn reopen(&self) {
        if self.state.closed.swap(false, Ordering::SeqCst) {
            self.state.started.store(false, Ordering::SeqCst);
            self.state.egress.reopen();
        }
    }

    fn roots(&self) -> Roots {
        let workspace = self.state.workspace_dirs.read().recover_poisoned().clone();
        self.roots_in(&workspace)
    }

    /// The roots for a session in `workspace`: this capability's storage,
    /// else the one it was bound to, else Lulu's home.
    fn roots_in(&self, workspace: &[PathBuf]) -> Roots {
        self.roots_with(workspace, None)
    }

    /// [`Self::roots_in`], with `storage` in place of the one it was bound
    /// to: what bundle assembly will bind, read before it binds.
    fn roots_with(&self, workspace: &[PathBuf], storage: Option<&StorageDirs>) -> Roots {
        let given = storage.cloned().or_else(|| {
            self.state
                .resource_storage
                .read()
                .recover_poisoned()
                .clone()
        });
        match self.storage.clone().or(given) {
            Some(dirs) => Roots::in_storage(&dirs, workspace),
            None => Roots::lulu(workspace),
        }
    }
}

impl Capability for PluginsCapability {
    fn name(&self) -> &'static str {
        crate::ID
    }

    fn kind(&self) -> CapabilityKind {
        CapabilityKind::Open
    }

    fn description(&self) -> &'static str {
        "Skills, MCP servers and hooks from plugin folders"
    }

    fn provide(&self, out: &mut Provided) {
        out.provide::<dyn PluginSkillRoots>(Arc::new(self.clone()));
        out.provide::<dyn PluginMcpServers>(Arc::new(self.clone()));
        out.provide::<dyn ToolClaims>(Arc::new(self.clone()));
    }

    /// Binding a capability that was shut down opens it again (`reopen`): an
    /// assembly binds every capability before it configures any, and MCP, configured first, may spawn a
    /// guarded server that asks the proxy for its address at once.
    fn bind_resources(&self, resources: &capabilities_core::CapabilityResources) {
        self.reopen();
        *self.state.workspace_dirs.write().recover_poisoned() = resources.workspace_dirs();
        *self.state.resource_storage.write().recover_poisoned() = resources.storage().cloned();
    }

    /// Scan the plugin folders again and read the switches and pins. It only
    /// reads the file system, and creates the data folder of each plugin that
    /// is on: no process starts and nothing waits on the network. A folder is
    /// hashed only when the config pins it.
    ///
    /// A capability that was shut down opens again here too, as when it is
    /// bound (`reopen`).
    fn configure(&self, cfg: &config::Config) {
        self.reopen();
        *self.state.default_profile.write().recover_poisoned() = Some(cfg.profile());
        *self.state.secret_env.write().recover_poisoned() = cfg.secret_env_vars();
        *self.state.switched_off.write().recover_poisoned() = CanonicalTool::switched_off_in(cfg);
        *self.state.sandbox.write().recover_poisoned() =
            Some(capabilities_core::sandbox::Settings::from_config(cfg));
        self.scan(cfg.plugins_off(), cfg.plugins_trusted_pins());
    }

    fn status_rows(&self, _ctx: &CapabilityContext) -> Vec<StatusRow> {
        let found = self.found_now();
        let off = self.state.off.read().recover_poisoned();
        let pins = self.state.pins.read().recover_poisoned();
        let switched_off = self.state.switched_off.read().recover_poisoned().clone();
        let mut rows = status_rows(&found, &off, &pins, &switched_off);
        // Who serves `web_search` while a plugin does; with none, nobody does.
        for (_, claim) in crate::tool_claims::claims_of(&found, &off, &pins, &switched_off) {
            if claim.state == capabilities_core::ClaimState::Owns {
                rows.push(StatusRow::new(
                    crate::tool_claims::status_field(claim.tool),
                    claim.plugin,
                ));
            }
        }
        if let Some(address) = self.state.egress.running_at() {
            rows.push(StatusRow::new("plugins", format!("egress proxy {address}")));
        }
        rows
    }

    fn hooks(&self) -> capabilities_core::Hooks<'_> {
        capabilities_core::Hooks {
            turn: Some(self),
            request: Some(self),
            gates: Some(self),
            results: Some(self),
            finish: Some(self),
            slash: Some(self),
            lifecycle: Some(self),
        }
    }
}
