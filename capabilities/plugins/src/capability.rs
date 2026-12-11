use std::collections::{BTreeSet, HashMap, HashSet};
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
    CanonicalTool, Capability, CapabilityContext, CapabilityKind, EgressProxy, EgressProxyHost,
    OutputVerdict, PluginMcpServer, PluginMcpServers, PluginMcpTransport, PluginSkillRoot,
    PluginSkillRoots, RequestEdit, SlashCmd, SlashOutcome, StatusRow, ToolClaim, ToolClaims,
    ToolGate, WithheldTool,
};
use config::{Profile, StorageDirs};
use serde::Serialize;
use serde_json::Value;

use crate::config_access::PluginsConfigExt as _;
use crate::discovery::{discover, Roots};
use crate::hooks::HookSpec;
use crate::plugin::{Found, Plugin};
use crate::runner::{run_hook, AsyncProcesses, AsyncStart, Outcome, RunContext};
use crate::status::{list_table, state_of, status_rows, PluginState};
use crate::trust::{hash_pinned, PinWatch};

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
    ctx.call_owner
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
                .unwrap_or_else(PoisonError::into_inner)
                .clone()
                .unwrap_or_default(),
        )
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
        let found = self
            .found_now()
            .into_iter()
            .find(|entry| entry.dir == found.dir)
            .unwrap_or_else(|| found.clone());
        let found = &found;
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
                watch: PinWatch::of(plugin),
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
            secret_env: active.plugin.secret_env(
                &self
                    .state
                    .secret_env
                    .read()
                    .unwrap_or_else(PoisonError::into_inner),
            ),
            sandbox: self.sandbox(),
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

    /// Whether `spec`'s hook, a hook of `plugin`, is asked about the call of
    /// `name`: by the name the tool has now, or, when the tool is one of this
    /// plugin's own servers, by the one it has at home
    /// (`CapabilityContext::call_home`: a plugin's main server goes by another
    /// name while the user has a server of the plugin's name, and the hooks
    /// written for the first still apply). Another plugin's hooks, and hooks
    /// written for the user's own server, match the name it has now only.
    fn asked_about(spec: &HookSpec, ctx: &CapabilityContext, plugin: &str, name: &str) -> bool {
        spec.asks_about(name)
            || ctx
                .call_home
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
    #[expect(clippy::too_many_arguments, reason = "over the 6-parameter limit")]
    async fn observe(
        &self,
        active: &Active,
        point: HookPoint,
        spec: &HookSpec,
        run: &RunContext,
        status: Option<&capabilities_core::HookStatus>,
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
                call_id: ctx.tool_call_id.to_string(),
                name: name.to_owned(),
                read_only,
                args: args.clone(),
            };
            let run = self.run_context(active, &ctx.session_id);
            let _word = Self::word(active, phase, ctx.hook_status.as_ref());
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
            self.observe(active, HookPoint::SessionStart, spec, &run, None, input)
                .await;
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

    /// The plugins last scanned, a project plugin whose trust was dropped
    /// since the scan (its folder changed) shown unhashed, so it reads as
    /// untrusted everywhere it is shown.
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    fn found_now(&self) -> Vec<Found> {
        let mut found = self.found();
        let active = self.active();
        for entry in &mut found {
            let dropped = active.iter().any(|a| {
                a.plugin.dir == entry.dir && a.watch.as_ref().is_some_and(|w| w.dropped())
            });
            if dropped {
                if let crate::plugin::Outcome::Loaded(plugin) = &mut entry.outcome {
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
        let workspace = self
            .state
            .workspace_dirs
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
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
                .unwrap_or_else(PoisonError::into_inner)
                .clone()
        });
        match self.storage.clone().or(given) {
            Some(dirs) => Roots::in_storage(&dirs, workspace),
            None => Roots::lulu(workspace),
        }
    }
}

impl PluginSkillRoots for PluginsCapability {
    fn skill_roots(&self, cfg: &config::Config) -> Vec<PluginSkillRoot> {
        crate::skill_roots::skill_roots(cfg, &self.roots())
    }
}

impl ToolClaims for PluginsCapability {
    fn claims(
        &self,
        cfg: &config::Config,
        workspace_dirs: &[PathBuf],
        storage: Option<&StorageDirs>,
    ) -> Vec<ToolClaim> {
        crate::tool_claims::claims(cfg, &self.roots_with(workspace_dirs, storage))
            .into_iter()
            .map(|(_, claim)| claim)
            .collect()
    }

    fn choose(
        &self,
        cfg: &mut config::Config,
        workspace_dirs: &[PathBuf],
        tool: CanonicalTool,
        plugin: Option<&str>,
    ) -> bool {
        crate::tool_claims::choose(cfg, &self.roots_in(workspace_dirs), tool, plugin)
    }
}

impl PluginMcpServers for PluginsCapability {
    fn mcp_servers(&self, cfg: &config::Config) -> Vec<PluginMcpServer> {
        let mut servers = Vec::new();
        let claims = crate::tool_claims::claims(cfg, &self.roots());
        // A server runs only once its plugin's data folder exists, and MCP
        // starts it in the background right after this returns, ahead of this
        // capability's own `configure` (it is configured last). A folder that
        // cannot be made stops the stdio servers at their spawn, which says so
        // on each server's row.
        for mut plugin in crate::skill_roots::plugins_with_servers(cfg, &self.roots()) {
            if let Err(error) = plugin.ensure_data_dir() {
                tracing::warn!(
                    plugin = %plugin.name,
                    error = %error,
                    "cannot create the plugin's data folder"
                );
            }
            // The server a plugin asked to have guarded gets the way to the
            // proxy. The proxy itself starts when that server spawns.
            if let Some(stanza) = plugin.hooks.egress_proxy.clone() {
                let host: Arc<dyn EgressProxyHost> = self.state.egress.clone();
                for server in &mut plugin.mcp_servers {
                    if let PluginMcpTransport::Stdio { egress, .. } = &mut server.transport {
                        if server.name == stanza.server {
                            *egress = Some(EgressProxy::new(stanza.how.clone(), Arc::clone(&host)));
                        }
                    }
                }
            }
            // The server that serves a canonical name the plugin owns gets
            // the alias; a shadowed claimant's server gets none.
            let owned: Vec<CanonicalTool> =
                crate::tool_claims::owned_by(&claims, &plugin.name).collect();
            // The tool an alias names for a name the config switches off, or
            // that another plugin owns, is withheld on its server under every
            // name: there is one way to search.
            let withheld: Vec<(String, WithheldTool)> =
                crate::tool_claims::withheld_by(&claims, &plugin)
                    .map(|(server, tool, reason)| {
                        (
                            server.to_owned(),
                            WithheldTool {
                                tool: tool.to_owned(),
                                reason,
                            },
                        )
                    })
                    .collect();
            for server in &mut plugin.mcp_servers {
                server.aliases = plugin
                    .hooks
                    .tools
                    .iter()
                    .filter(|alias| alias.server == server.name && owned.contains(&alias.canonical))
                    .cloned()
                    .collect();
                server.withheld_tools = withheld
                    .iter()
                    .filter(|(of, _)| *of == server.name)
                    .map(|(_, held)| held.clone())
                    .collect();
            }
            // Each server gets the secrets the plugin declares for it; MCP
            // reads their values from the credential store as it spawns.
            for server in &mut plugin.mcp_servers {
                if let PluginMcpTransport::Stdio { secrets, .. } = &mut server.transport {
                    *secrets = plugin
                        .hooks
                        .secrets
                        .iter()
                        .filter(|declared| declared.server == server.name)
                        .map(capabilities_core::SecretDeclaration::secret)
                        .collect();
                }
            }
            // Each stdio server starts in the OS sandbox, but one the plugin
            // declared outside it (a browser, which runs its own). The
            // settings are `cfg`'s: MCP spawns ahead of this capability's own
            // `configure`.
            let sandbox = (!self.unsandboxed)
                .then(|| capabilities_core::sandbox::Settings::from_config(cfg))
                .filter(|settings| {
                    settings.enabled && capabilities_core::sandbox::PLATFORM_HAS_SANDBOX
                });
            for server in &mut plugin.mcp_servers {
                let outside = plugin
                    .hooks
                    .outside_sandbox
                    .iter()
                    .any(|declared| declared.server == server.name);
                if let PluginMcpTransport::Stdio {
                    root,
                    data,
                    sandbox: slot,
                    ..
                } = &mut server.transport
                {
                    if let (Some(settings), false) = (&sandbox, outside) {
                        *slot = Some(spawn_sandbox(settings.clone(), root.clone(), data.clone()));
                    }
                }
            }
            servers.extend(plugin.mcp_servers);
        }
        servers
    }
}

/// How a plugin's stdio server in `root`, with its data in `data`, starts in
/// the OS sandbox under `settings`: it reads its folder, writes its data
/// folder and may use the network (a server reaches its service; the egress
/// proxy filters a browser's). The key changes with what the plan reads from
/// the settings, so a change of them restarts the server.
fn spawn_sandbox(
    settings: capabilities_core::sandbox::Settings,
    root: PathBuf,
    data: PathBuf,
) -> capabilities_core::SpawnSandbox {
    let key = format!(
        "sandbox credentials {}",
        if settings.secrets {
            "hidden"
        } else {
            "readable"
        }
    );
    let access = capability_io::sandbox::ProgramAccess {
        reads: vec![root],
        cache: Some(data.join(".cache")),
        writes: vec![data],
        network: true,
    };
    capabilities_core::SpawnSandbox::new(key, move |command, args| {
        let launch = capability_io::sandbox::Launch::program(command, args, &access, &settings)?;
        Ok(launch.map(|launch| capabilities_core::SandboxedSpawn {
            program: launch.launcher().to_path_buf(),
            env: launch.env(),
            failure_mark: launch.failure_mark(),
        }))
    })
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

    fn tool_claims(&self) -> Option<Arc<dyn ToolClaims>> {
        Some(Arc::new(self.clone()))
    }

    /// Binding a capability that was shut down opens it again (`reopen`): an
    /// assembly binds every capability before it configures any, and MCP, configured first, may spawn a
    /// guarded server that asks the proxy for its address at once.
    fn bind_resources(&self, resources: &capabilities_core::CapabilityResources) {
        self.reopen();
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
    ///
    /// A capability that was shut down opens again here too, as when it is
    /// bound (`reopen`).
    fn configure(&self, cfg: &config::Config) {
        self.reopen();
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
        *self
            .state
            .switched_off
            .write()
            .unwrap_or_else(PoisonError::into_inner) = CanonicalTool::switched_off_in(cfg);
        *self
            .state
            .sandbox
            .write()
            .unwrap_or_else(PoisonError::into_inner) =
            Some(capabilities_core::sandbox::Settings::from_config(cfg));
        self.scan(cfg.plugins_off(), cfg.plugins_trusted_pins());
    }

    fn slash_commands(&self) -> &[SlashCmd] {
        &PLUGINS_SLASH
    }

    async fn handle_slash(&self, verb: &str, arg: &str, _ctx: &CapabilityContext) -> SlashOutcome {
        if verb != "plugins" {
            return SlashOutcome::Unhandled;
        }
        match crate::ops::parse(arg) {
            crate::ops::Command::Open(filter) => {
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
                SlashOutcome::SysMsg(list_table(&self.found_now(), &off, &pins, &filter))
            }
            crate::ops::Command::Reload => {
                // The switches and pins last configured, on the folders as
                // they are now. A client that writes the config rebuilds the
                // agent instead (`ops::run`).
                let (off, pins) = (
                    self.state
                        .off
                        .read()
                        .unwrap_or_else(PoisonError::into_inner)
                        .clone(),
                    self.state
                        .pins
                        .read()
                        .unwrap_or_else(PoisonError::into_inner)
                        .clone(),
                );
                self.scan(off.clone(), pins.clone());
                let found = self.found_now();
                let on = found
                    .iter()
                    .filter(|entry| state_of(entry, &off, &pins) == PluginState::On)
                    .count();
                SlashOutcome::SysMsg(format!("Reloaded plugins: {} found, {on} on.", found.len()))
            }
            _ => SlashOutcome::SysMsg(ELSEWHERE.to_owned()),
        }
    }

    fn status_rows(&self, _ctx: &CapabilityContext) -> Vec<StatusRow> {
        let found = self.found_now();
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
        let switched_off = self
            .state
            .switched_off
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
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

    async fn reset_session(&self, source: SessionSource) {
        self.state.started.store(true, Ordering::SeqCst);
        self.next_turn();
        self.session_start(source).await;
    }

    /// Close the door on `async` hooks, kill the ones that run, then run
    /// every plugin's `session_end` once, an `async` one waited for up to its
    /// timeout and then killed. Called again, it only kills again.
    async fn shutdown(&self, reason: SessionEndReason) {
        let first = !self.state.closed.swap(true, Ordering::SeqCst);
        self.state.egress.shutdown().await;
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
        // Each pinned project plugin's folder is looked at once this turn, at
        // its first hook: a change made mid-turn counts from the next turn.
        self.next_turn();
        // A capability a rebuild created after the session began has not been
        // told it: its plugins' `session_start` runs before their first turn.
        if !self.state.started.swap(true, Ordering::SeqCst) {
            self.session_start(SessionSource::New).await;
        }
        for active in self.active().iter() {
            let Some(spec) = active.spec(HookPoint::BeforeTurn) else {
                continue;
            };
            let input = BeforeTurnIn {
                common: self.common(active, ctx),
            };
            let run = self.run_context(active, &ctx.session_id);
            let _word = Self::word(active, HookPoint::BeforeTurn, ctx.hook_status.as_ref());
            match run_hook::<BeforeTurnReply>(&run, HookPoint::BeforeTurn, spec, input).await {
                Outcome::Reply(reply) => reply.into_result().map_err(|reason| {
                    format!("plugin {}: {}", active.plugin.name, clean_reason(&reason))
                })?,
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
            self.observe(
                active,
                HookPoint::AfterTurn,
                spec,
                &run,
                ctx.hook_status.as_ref(),
                input,
            )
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
            let _word = Self::word(active, HookPoint::BeforeRequest, ctx.hook_status.as_ref());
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
            if !Self::asked_about(spec, ctx, &active.plugin.name, name) {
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
                self.observe(
                    active,
                    HookPoint::AfterTool,
                    spec,
                    &run,
                    ctx.hook_status.as_ref(),
                    input,
                )
                .await;
            } else if let Outcome::Reply(reply) = {
                let _word = Self::word(active, HookPoint::AfterTool, ctx.hook_status.as_ref());
                run_hook::<AfterToolReply>(&run, HookPoint::AfterTool, spec, input).await
            } {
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
            let _word = Self::word(active, HookPoint::BeforeFinish, ctx.hook_status.as_ref());
            // A failed hook is `Accept`, the in-tree fail-safe.
            if let Outcome::Reply(reply) =
                run_hook::<BeforeFinishReply>(&run, HookPoint::BeforeFinish, spec, input).await
            {
                if let OutputVerdict::Retry(feedback) = reply.into_verdict() {
                    return OutputVerdict::Retry(clean_reason(&feedback));
                }
            }
        }
        OutputVerdict::Accept
    }

    /// A plugin hook on a tool point (`before_tool`, `before_tool_egress`,
    /// `after_tool`) whose matcher names `from` and not `to` would be skipped
    /// by a call sent to `to` in its place: a `matcher: "bash"` hook that
    /// guards shell lines does not see the `read` the harness serves a plain
    /// file read with.
    async fn tool_hooks_skip(&self, ctx: &CapabilityContext, from: &str, to: &str) -> bool {
        self.active().iter().any(|active| {
            [
                HookPoint::BeforeTool,
                HookPoint::BeforeToolEgress,
                HookPoint::AfterTool,
            ]
            .into_iter()
            .filter_map(|point| active.spec(point))
            .any(|spec| {
                Self::asked_about(spec, ctx, &active.plugin.name, from)
                    && !Self::asked_about(spec, ctx, &active.plugin.name, to)
            })
        })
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
            let _word = Self::word(active, HookPoint::AfterFinish, ctx.hook_status.as_ref());
            if let Outcome::Reply(reply) =
                run_hook::<AfterFinishReply>(&run, HookPoint::AfterFinish, spec, input).await
            {
                reply.apply(answer);
            }
        }
    }
}

/// The command every client lists. Its own forms are the clients' (they write
/// the config and rebuild the agent: `ops::run`); here only the list and a
/// reload answer, which is all a run with no client of its own has.
const PLUGINS_SLASH: [SlashCmd; 1] = [SlashCmd {
    name: "plugins",
    desc: "List, switch, trust, remove or reload plugins",
    aliases: &[],
    input_hint: Some("text | reload | on | off | trust | untrust | remove <name>"),
    starts_model_turn: false,
}];

/// What `/plugins` says where it is not a client's own command (a one-shot
/// run): the forms that change a plugin need a client to write the config.
const ELSEWHERE: &str = "Usage: /plugins [text | reload]. To turn a plugin on or off, trust \
     or remove one, use /plugins in lulu's terminal, app or editor session.";

/// The longest reason a plugin may give the model, in characters.
const MAX_REASON_CHARS: usize = 500;

/// A plugin's reason for a refusal as the model sees it: its control
/// characters (a newline included) become spaces or are dropped, and it is cut
/// at [`MAX_REASON_CHARS`]. A plugin's words are data, not a way to put a
/// screen's worth of text or an escape sequence into the conversation.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(crate) fn clean_reason(reason: &str) -> String {
    let plain: String = reason
        .chars()
        .filter_map(|c| match c {
            '\n' | '\r' | '\t' => Some(' '),
            c if c.is_control() => None,
            c => Some(c),
        })
        .collect();
    let plain = plain.trim();
    if plain.chars().count() <= MAX_REASON_CHARS {
        return plain.to_owned();
    }
    let mut cut: String = plain.chars().take(MAX_REASON_CHARS).collect();
    cut.push('…');
    cut
}

/// What a plugin's gate that failed counts as: a refusal that says so and
/// nothing of why (the log has that). A failed gate has not cleared the call.
fn gate_failed(plugin: &str, phase: HookPoint) -> ToolGate {
    ToolGate::deny(format!(
        "the {plugin} plugin's {} gate failed and did not clear this call, so it was not run",
        phase.as_str()
    ))
}
