//! Core capability abstractions, shared across `agent` and every
//! `capability-*` crate. Defines the trait, runtime context, and registry
//! primitives. Anything more application-specific (the `discover`
//! orchestration) lives in `agent`.

pub mod budget;
pub mod history;
mod hooks;
mod registry;
mod session_state;
pub mod spill;
mod tool_identity;
mod tool_response;
mod workspace;
pub mod workspace_fs;

pub use hooks::{Compactor, DeniedApproval, OutputVerdict, RequestEdit, ToolGate};
pub use registry::{
    discover_external, discover_external_cached, discover_external_cached_with_registry,
    discover_external_with_registry, instantiate_all, instantiate_all_with_registry,
    register_capability, register_capability_in, Registry,
};
pub use session_state::SessionState;
pub use tool_identity::ToolIdentity;
pub use tool_response::{ToolCode, ToolResponse};
pub use workspace::{set_workspace_dirs, workspace_dirs};

use async_trait::async_trait;
use config::Config;
use model::{ApprovalProvider, StopReason, Tool, Usage};
use std::path::PathBuf;
use std::sync::Arc;

/// Capability typing: capabilities of the same `Slot(s)` are
/// mutually-exclusive — exactly one is loaded per session (the user
/// picks via `/capabilities`). `Open` capabilities coexist freely, while
/// `Mandatory` capabilities are loaded regardless of user toggles.
///
/// Slot identifiers are `&'static str` for now — all slots are known at
/// compile time. Widen to `String` if a plugin system arrives.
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

/// A user-facing slash command this capability contributes to the
/// palette. The capability owns the handler; the CLI is just a
/// dispatcher.
#[derive(Debug, Clone, Copy)]
pub struct SlashCmd {
    /// Verb without the leading slash. e.g. `"model"` for `/model`.
    pub name: &'static str,
    /// One-line description shown in the palette + `/help`.
    pub desc: &'static str,
}

/// Result of a slash invocation. The capability returns *what it wants
/// done* — the CLI executes the side effect. Lets capabilities live in
/// a crate that doesn't depend on `cli` / `App`.
pub enum SlashOutcome {
    /// Show a system message in scrollback.
    SysMsg(String),
    /// Send this text to the model as a chat turn.
    Chat(String),
    /// This capability does not handle this verb; try the next one (or
    /// fall through to the built-in dispatcher).
    Unhandled,
}

/// A capability can add tools, modify requests, react to responses,
/// and contribute slash commands.
#[async_trait]
pub trait Capability: Send + Sync + 'static {
    fn name(&self) -> &str;

    /// The capability's kind — defaults to `Open` (coexists freely).
    /// Override to `Slot(name)` for swappable backends.
    fn kind(&self) -> CapabilityKind {
        CapabilityKind::Open
    }

    fn description(&self) -> &'static str {
        ""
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
    /// May also be called with a config in which THIS capability is disabled: on
    /// a rebuild that removes a capability, `build_agent` gives the outgoing
    /// instance one final `configure(&cfg)` so it can observe its disabled state
    /// and tear down process-global resources (e.g. persistent subprocess or
    /// client sessions). Implementations that own such resources must check
    /// `cfg.capability_enabled(self.name())` and release them when it is false;
    /// a stateless capability can ignore the disabled case.
    fn configure(&self, _cfg: &Config) {}

    /// Reset per-session process state when the engine starts a new session.
    /// Default no-op for stateless capabilities.
    fn reset_session(&self) {}

    /// Optional instruction text contributed to the agent's system prompt —
    /// usage guidance for this capability's tools that spans more than any
    /// single tool description. `None` when the tool descriptions suffice.
    fn instructions(&self) -> Option<String> {
        None
    }

    /// Workspace roots this capability anchors, when it is the active
    /// sandbox-style backend. `build_agent` installs the first `Some` it
    /// finds into [`set_workspace_dirs`] after discovery. Capabilities
    /// must not write that global from their constructors — construction
    /// happens on every discovery pass, including side-effect-free
    /// listings.
    fn workspace_dirs(&self) -> Option<Vec<PathBuf>> {
        None
    }

    /// Tools this capability contributes. Each [`Tool`] carries its own schema
    /// (name + description + parameters) alongside its Rust handler. Built by
    /// hand or, more usually, via the `#[tool]` macro.
    fn tools(&self) -> Vec<Tool<CapabilityContext>> {
        vec![]
    }

    /// Slash commands this capability contributes to the palette. The
    /// CLI merges these with the built-in commands; the same capability
    /// receives the invocation via `handle_slash`.
    fn slash_commands(&self) -> &[SlashCmd] {
        &[]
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
    // The agent run loop fires these over every loaded capability, in
    // discovery order, at fixed points in a turn. Each is defaulted so an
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

    /// Tear down what [`Capability::before_turn`] opened. Runs on EVERY
    /// turn-exit path — normal completion, error, and task cancellation — so it
    /// must be idempotent and safe to run at most once. On cancellation, this
    /// hook may run detached and overlap with the next turn's
    /// [`Capability::before_turn`]; scope per-turn resources by turn/session id
    /// or avoid sharing mutable bracket state unless the capability can tolerate
    /// that overlap. Default: no-op.
    async fn after_turn(&self, _ctx: &CapabilityContext) {}

    /// Edit the messages / system text / tool list sent to the model for THIS
    /// request, through the bounded [`RequestEdit`] facade (never the durable
    /// history). Runs before every model request, so it is re-evaluated each
    /// iteration — the home for history compaction, per-turn prompt injection,
    /// and per-step tool filtering. Default: no-op.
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
        _args: &mut serde_json::Value,
    ) -> ToolGate {
        ToolGate::Proceed
    }

    /// Interactive approval gate phase. Runs only after every pure gate has
    /// abstained or allowed, so deterministic denies can block a call before
    /// the user is prompted. Default: [`ToolGate::Proceed`] (abstain).
    async fn before_tool_interactive(
        &self,
        _ctx: &CapabilityContext,
        _name: &str,
        _read_only: bool,
        _args: &mut serde_json::Value,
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
        _args: &mut serde_json::Value,
    ) -> ToolGate {
        ToolGate::Proceed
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
        _args: &serde_json::Value,
        _result: &mut String,
    ) {
    }

    /// Validate the final answer before the turn is allowed to finish.
    /// [`OutputVerdict::Retry`] sends the model back for another pass (bounded
    /// by a per-run budget in the loop). Default: [`OutputVerdict::Accept`].
    async fn before_finish(&self, _ctx: &CapabilityContext, _output: &str) -> OutputVerdict {
        OutputVerdict::Accept
    }

    /// Contribute a session-[`Compactor`] the engine installs to rewrite the
    /// durable conversation when it grows too long — a typed-resource
    /// contributor, exactly parallel to [`Capability::workspace_dirs`]. The
    /// engine takes the first `Some` it finds. Default: `None`.
    fn compactor(&self) -> Option<Arc<dyn Compactor>> {
        None
    }

    /// This capability's own config keys + default values, materialized into
    /// `capabilities.<name>.configurations` at boot (see [`materialize_defaults`]).
    /// Default: no config. A capability that owns settings (e.g. permission's
    /// `mode`, thinking's `depth`/`display`) returns them here so the defaults
    /// live with the capability rather than scattered as hard-coded fallbacks.
    fn default_config(&self) -> serde_json::Map<String, serde_json::Value> {
        serde_json::Map::new()
    }
}

/// Fill each registered capability's declared [`Capability::default_config`]
/// into `cfg.capabilities.<name>.configurations` (creating the entry when
/// absent), without overwriting values the user already set. Run at boot before
/// the global config is written back, so the file lists every capability with
/// its defaults made explicit.
///
/// Returns `true` when it actually added a capability entry or config key — the
/// caller persists only when dirty, so steady-state boots don't rewrite the file.
pub fn materialize_defaults(cfg: &mut Config) -> bool {
    let defaults: Vec<(String, serde_json::Map<String, serde_json::Value>)> = instantiate_all(cfg)
        .iter()
        .map(|c| (c.name().to_string(), c.default_config()))
        .collect();
    materialize_defaults_from(cfg, defaults)
}

pub fn materialize_defaults_with_registry(cfg: &mut Config, registry: &Registry) -> bool {
    // Instantiate every registered capability to read its defaults, collecting
    // into owned data first so the immutable borrow of `cfg` ends before we
    // mutate it.
    let defaults: Vec<(String, serde_json::Map<String, serde_json::Value>)> =
        instantiate_all_with_registry(cfg, registry)
            .iter()
            .map(|c| (c.name().to_string(), c.default_config()))
            .collect();
    materialize_defaults_from(cfg, defaults)
}

fn materialize_defaults_from(
    cfg: &mut Config,
    defaults: Vec<(String, serde_json::Map<String, serde_json::Value>)>,
) -> bool {
    let mut dirty = false;
    for (name, dflt) in defaults {
        let existed = cfg.capabilities.contains_key(&name);
        let entry = cfg.capabilities.entry(name).or_default();
        if !existed {
            dirty = true;
        }
        for (key, value) in dflt {
            if let std::collections::hash_map::Entry::Vacant(slot) = entry.configurations.entry(key)
            {
                slot.insert(value);
                dirty = true;
            }
        }
    }
    dirty
}

/// Live run state threaded to every capability tool/slash handler and lifecycle
/// hook. Cheap to clone (the run loop clones it once per tool dispatch). The
/// always-present run-scoped fields are owned/`Arc`; per-call details
/// (tool name, args, `read_only`) are passed as hook *parameters* rather than
/// stored here, so the struct needs no lifetime and the
/// `Tool<CapabilityContext>` / `Agent<CapabilityContext, _>` call sites are
/// unchanged.
#[derive(Clone)]
pub struct CapabilityContext {
    /// Stable identity of the active conversation/session. Empty only for
    /// detached, out-of-turn contexts.
    pub session_id: Arc<str>,
    /// Unique identity for the active agent run. Empty only for detached,
    /// out-of-turn contexts.
    pub run_id: Arc<str>,
    /// The active model's name.
    pub model_name: Arc<str>,
    /// The effective context window (tokens) for this run — the model's window
    /// (which already incorporates its per-model `context_window` config). `0`
    /// when unknown (out-of-turn).
    pub context_window: usize,
    /// Cumulative token usage so far this run (a snapshot, refreshed per fire).
    pub usage: Usage,
    /// The current run iteration (turn step), starting at 1; `0` out-of-turn.
    pub step: u32,
    /// Why the model's most recent generation stopped, when known. Only
    /// populated for [`Capability::before_finish`] (the one hook that fires
    /// after a generation completes); `None` everywhere else and out-of-turn.
    /// `Some(StopReason::MaxTokens)` lets a grounding/abstention validator tell a
    /// truncated, likely-incomplete answer from a natural stop before trusting
    /// (or bouncing) it.
    pub stop_reason: Option<StopReason>,
    /// The interactive "ask the user" channel a gate delegates to when it needs
    /// confirmation. Defaults to a fail-safe [`DeniedApproval`] until a real
    /// provider is injected.
    pub approval: Arc<dyn ApprovalProvider>,
    /// Per-session capability state owned by the engine and cleared on session
    /// boundaries. Detached contexts get an empty private store.
    pub session_state: SessionState,
    /// True when the runtime is previewing the next request for accounting or
    /// display. Hooks should still edit the request copy, but skip publishing
    /// durable/live state.
    pub dry_run: bool,
}

impl CapabilityContext {
    /// A context for out-of-turn handlers (slash commands, tests) that don't run
    /// inside the agent loop: no live run state, and a fail-safe deny-all
    /// approval channel.
    #[must_use]
    pub fn detached() -> Self {
        Self {
            session_id: Arc::from(""),
            run_id: Arc::from(""),
            model_name: Arc::from(""),
            context_window: 0,
            usage: Usage::default(),
            step: 0,
            stop_reason: None,
            approval: Arc::new(DeniedApproval),
            session_state: SessionState::new(),
            dry_run: false,
        }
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
/// so a field added without a doc-comment (or `#[schemars(description = ...)]`)
/// would silently ship an undocumented parameter to the model. Agent assembly
/// also debug-asserts this over the final loaded tool set; the per-crate tests
/// remain because they point the failure at the owning capability before a full
/// bundle is assembled. Returns the first problem found, or `Ok(())` when all
/// tool + parameter descriptions are present.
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

#[cfg(test)]
mod tests {
    use super::*;
    use config::Config;

    struct CfgCap;
    impl Capability for CfgCap {
        fn name(&self) -> &'static str {
            "cfgcap-test"
        }
        fn default_config(&self) -> serde_json::Map<String, serde_json::Value> {
            let mut m = serde_json::Map::new();
            m.insert("k".into(), serde_json::Value::String("v".into()));
            m.insert("k2".into(), serde_json::Value::String("d2".into()));
            m
        }
    }

    struct MandatoryCap;
    impl Capability for MandatoryCap {
        fn name(&self) -> &'static str {
            "mandatory-cap-test"
        }
        fn kind(&self) -> CapabilityKind {
            CapabilityKind::Mandatory
        }
    }

    #[test]
    fn materialize_fills_missing_keys_without_overwriting() {
        let registry = Registry::new();
        register_capability_in(&registry, |_| Arc::new(CfgCap) as Arc<dyn Capability>);
        let mut cfg = Config::default();
        // Pre-set one key; materialize must keep it and add the missing one.
        cfg.capabilities
            .entry("cfgcap-test".into())
            .or_default()
            .configurations
            .insert("k".into(), serde_json::Value::String("user".into()));

        // First pass adds the missing key -> dirty; a second pass is a no-op.
        assert!(
            materialize_defaults_with_registry(&mut cfg, &registry),
            "added a key -> dirty"
        );
        assert!(
            !materialize_defaults_with_registry(&mut cfg, &registry),
            "nothing left to add -> not dirty"
        );

        let conf = &cfg.capabilities["cfgcap-test"].configurations;
        assert_eq!(conf["k"], serde_json::json!("user"), "user value preserved");
        assert_eq!(
            conf["k2"],
            serde_json::json!("d2"),
            "missing default filled"
        );
    }

    #[test]
    fn mandatory_capability_survives_master_and_per_capability_disable() {
        let registry = Registry::new();
        register_capability_in(&registry, |_| Arc::new(MandatoryCap) as Arc<dyn Capability>);
        let mut cfg = Config {
            capabilities_active: Some(false),
            ..Config::default()
        };
        cfg.capabilities
            .entry("mandatory-cap-test".into())
            .or_default()
            .enabled = false;

        let discovered = discover_external_with_registry(&cfg, &registry);
        assert!(
            discovered
                .iter()
                .any(|cap| cap.name() == "mandatory-cap-test"),
            "mandatory capabilities must not be disabled by /capabilities or the master switch"
        );
    }

    #[test]
    fn duplicate_capability_names_are_deduped_first_wins() {
        struct DupCap(&'static str);
        impl Capability for DupCap {
            fn name(&self) -> &'static str {
                "duplicate-test-cap"
            }
            fn description(&self) -> &'static str {
                self.0
            }
        }

        let registry = Registry::new();
        register_capability_in(&registry, |_| {
            Arc::new(DupCap("first")) as Arc<dyn Capability>
        });
        register_capability_in(&registry, |_| {
            Arc::new(DupCap("second")) as Arc<dyn Capability>
        });

        let discovered = discover_external_with_registry(&Config::default(), &registry);
        assert_eq!(discovered.len(), 1);
        assert_eq!(discovered[0].name(), "duplicate-test-cap");
        assert_eq!(discovered[0].description(), "first");
    }

    #[test]
    fn scoped_registries_do_not_see_each_others_capabilities() {
        struct NamedCap(&'static str);
        impl Capability for NamedCap {
            fn name(&self) -> &'static str {
                self.0
            }
        }

        let left = Registry::new();
        let right = Registry::new();
        register_capability_in(&left, |_| {
            Arc::new(NamedCap("left-cap")) as Arc<dyn Capability>
        });
        register_capability_in(&right, |_| {
            Arc::new(NamedCap("right-cap")) as Arc<dyn Capability>
        });

        let left_caps = discover_external_with_registry(&Config::default(), &left);
        let right_caps = discover_external_with_registry(&Config::default(), &right);

        assert_eq!(left_caps.len(), 1);
        assert_eq!(left_caps[0].name(), "left-cap");
        assert_eq!(right_caps.len(), 1);
        assert_eq!(right_caps[0].name(), "right-cap");
    }

    #[test]
    fn unknown_configured_slot_pick_leaves_slot_unfilled() {
        struct IoCap(&'static str);
        impl Capability for IoCap {
            fn name(&self) -> &'static str {
                self.0
            }
            fn kind(&self) -> CapabilityKind {
                CapabilityKind::Slot("io")
            }
        }

        let registry = Registry::new();
        register_capability_in(&registry, |_| {
            Arc::new(IoCap("local-io")) as Arc<dyn Capability>
        });
        let mut cfg = Config::default();
        cfg.set_capability_slot("io", "remote-io-typo");

        let discovered = discover_external_with_registry(&cfg, &registry);
        assert!(
            discovered.iter().all(|cap| cap.name() != "local-io"),
            "a configured-but-unknown io slot pick must not fall back to local io"
        );
        assert!(discovered.is_empty(), "the io slot should be left unfilled");
    }

    #[test]
    fn missing_slot_pick_uses_first_registered_enabled_default() {
        struct IoCap(&'static str);
        impl Capability for IoCap {
            fn name(&self) -> &'static str {
                self.0
            }
            fn kind(&self) -> CapabilityKind {
                CapabilityKind::Slot("io")
            }
        }

        let registry = Registry::new();
        register_capability_in(&registry, |_| {
            Arc::new(IoCap("local-io-default")) as Arc<dyn Capability>
        });
        register_capability_in(&registry, |_| {
            Arc::new(IoCap("remote-io")) as Arc<dyn Capability>
        });

        let discovered = discover_external_with_registry(&Config::default(), &registry);
        assert_eq!(discovered.len(), 1);
        assert_eq!(discovered[0].name(), "local-io-default");
    }

    #[test]
    fn disabled_configured_slot_pick_leaves_slot_unfilled() {
        struct IoCap;
        impl Capability for IoCap {
            fn name(&self) -> &'static str {
                "local-io"
            }
            fn kind(&self) -> CapabilityKind {
                CapabilityKind::Slot("io")
            }
        }

        let registry = Registry::new();
        register_capability_in(&registry, |_| Arc::new(IoCap) as Arc<dyn Capability>);
        let mut cfg = Config::default();
        cfg.set_capability_slot("io", "local-io");
        cfg.capabilities
            .entry("local-io".into())
            .or_default()
            .enabled = false;

        let discovered = discover_external_with_registry(&cfg, &registry);
        assert!(
            discovered.is_empty(),
            "disabled Slot capabilities are not loaded"
        );
    }

    #[test]
    fn locked_open_capability_survives_disable() {
        struct LockedOpenCap;
        impl Capability for LockedOpenCap {
            fn name(&self) -> &'static str {
                "locked-open"
            }
            fn locked(&self) -> bool {
                true
            }
        }

        let registry = Registry::new();
        register_capability_in(&registry, |_| {
            Arc::new(LockedOpenCap) as Arc<dyn Capability>
        });
        let mut cfg = Config::default();
        cfg.capabilities
            .entry("locked-open".into())
            .or_default()
            .enabled = false;

        let discovered = discover_external_with_registry(&cfg, &registry);
        assert_eq!(discovered.len(), 1);
        assert_eq!(discovered[0].name(), "locked-open");
    }

    #[test]
    fn locked_slot_capability_survives_disable() {
        struct LockedSlotCap;
        impl Capability for LockedSlotCap {
            fn name(&self) -> &'static str {
                "locked-slot"
            }
            fn kind(&self) -> CapabilityKind {
                CapabilityKind::Slot("locked")
            }
            fn locked(&self) -> bool {
                true
            }
        }

        let registry = Registry::new();
        register_capability_in(&registry, |_| {
            Arc::new(LockedSlotCap) as Arc<dyn Capability>
        });
        let mut cfg = Config::default();
        cfg.set_capability_slot("locked", "locked-slot");
        cfg.capabilities
            .entry("locked-slot".into())
            .or_default()
            .enabled = false;

        let discovered = discover_external_with_registry(&cfg, &registry);
        assert_eq!(discovered.len(), 1);
        assert_eq!(discovered[0].name(), "locked-slot");
    }
}
