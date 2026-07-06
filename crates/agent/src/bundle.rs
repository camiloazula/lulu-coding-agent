use crate::{
    runtime::{Agent, CapabilitySet},
    system_prompt::effective_system_prompt,
};
use capabilities_core::{Capability, CapabilityContext, Registry};
use config::Config;
use model::Tool;
use providers::resolve_model;
use std::sync::Arc;

/// First `(tool_name, owner_a, owner_b)` where two entries share a tool name,
/// or `None` if every name in `tools` (a list of `(tool_name, capability_name)`)
/// is unique. Pure so the collision logic is unit-testable without the global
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

/// Panic if two coexisting capabilities expose the same tool name. A collision
/// is an unrecoverable build/config error (not a runtime condition), so it is
/// surfaced loudly at agent assembly rather than producing an ambiguous tool
/// set the model would choke on.
#[allow(
    clippy::panic,
    reason = "a tool-name collision is an unrecoverable build-time config error; fail loudly at startup"
)]
fn assert_unique_tool_names(tools: &[(String, String)]) {
    if let Some((name, a, b)) = find_tool_name_collision(tools) {
        panic!(
            "tool name collision: '{name}' is declared by both capability '{a}' and capability \
             '{b}'; two coexisting capabilities must not expose the same tool name"
        );
    }
}

pub struct AgentBundle {
    pub agent: Arc<Agent<CapabilityContext, String>>,
    pub config: Arc<Config>,
    pub model_name: String,
    pub registry: Option<Arc<Registry>>,
}

impl AgentBundle {
    pub fn capabilities(&self) -> &[Arc<dyn Capability>] {
        self.agent.capabilities()
    }

    pub fn capability_set(&self) -> CapabilitySet {
        self.agent.capability_set()
    }
}

/// A previous bundle's config + discovered capabilities, passed into
/// [`BuildAgentOptions::existing_capabilities`] so a rebuild can reuse the
/// capability set instead of re-discovering it.
pub type ExistingCapabilities = (Arc<Config>, CapabilitySet);

/// Options for building lulu's single agent. There is one brain, so the only
/// knobs are the model selection and the config; the system prompt is always
/// composed (the base persona plus every loaded capability's instruction
/// block) and the full discovered tool set is always attached.
#[derive(Default)]
pub struct BuildAgentOptions {
    pub model: Option<String>,
    pub config: Option<Config>,
    /// Capability registry to discover from. Production uses the process-global
    /// registry; tests can pass an isolated registry to avoid cross-test
    /// pollution.
    pub registry: Option<Arc<Registry>>,
    /// The previous bundle's config + discovered capabilities, if any. When
    /// `config`'s discovery-relevant fields (slot picks, enable flags) match
    /// this config, `build_agent` reuses the capability set instead of
    /// re-instantiating every registered factory — see
    /// [`capabilities_core::discover_external_cached`]. `None` on the very
    /// first build (no previous bundle to compare against).
    pub existing_capabilities: Option<ExistingCapabilities>,
}

/// Best-effort provider metadata prefetch for the model that will be built.
/// This lets local/OpenAI-compatible endpoints advertise an active context
/// window before the synchronous bundle construction asks the model for it.
pub async fn preload_model_metadata(model: Option<&str>, cfg: &Config) -> Option<usize> {
    let model_str = model.or(cfg.model.as_deref())?;
    providers::preload_model_metadata(model_str, cfg).await
}

/// Build lulu's agent: a single free-text (`O = String`) capability agent with
/// the full discovered tool set, the composed system prompt, and the approval
/// gateway. There is no role/decision variant — one agent runs every turn.
pub fn build_agent(opts: BuildAgentOptions) -> AgentBundle {
    let cfg = Arc::new(opts.config.unwrap_or_else(config::load_config));
    let model_str = opts.model.or_else(|| cfg.model.clone()).unwrap_or_default();
    let model_impl = resolve_model(&model_str, &cfg);
    // Walk the registered capability factories and filter by config (slot
    // picks for `Slot(_)` caps, enable/disable for `Open` caps) — reusing the
    // previous bundle's capability set when nothing discovery-relevant
    // changed (e.g. a plain `/model` switch).
    let loaded_caps = match &opts.existing_capabilities {
        Some((prev_cfg, prev_caps)) => match opts.registry.as_deref() {
            Some(registry) => capabilities_core::discover_external_cached_with_registry(
                &cfg,
                Some((prev_cfg.as_ref(), prev_caps.as_ref())),
                registry,
            ),
            None => capabilities_core::discover_external_cached(
                &cfg,
                Some((prev_cfg.as_ref(), prev_caps.as_ref())),
            ),
        },
        None => match opts.registry.as_deref() {
            Some(registry) => capabilities_core::discover_external_with_registry(&cfg, registry),
            None => capabilities_core::discover_external(&cfg),
        },
    };

    // Install the workspace roots into the shared store the permission
    // gateway / `@file` expansion / path resolution read from, BEFORE the
    // returned bundle can dispatch any tool. Doing it here — the single
    // writer — keeps capability construction side-effect-free and removes
    // registration-order coupling; a bundle rebuild simply re-installs.
    //
    // Unconditional by design: take the active sandbox backend's roots if it
    // reports any, else fall back to the process cwd. This guarantees the
    // workspace is never left uninitialized (empty) when a tool runs.
    let workspace_roots = loaded_caps
        .iter()
        .find_map(|c| c.workspace_dirs())
        .unwrap_or_else(|| {
            vec![std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from("."))]
        });
    capabilities_core::set_workspace_dirs(workspace_roots);

    // A capability may own process-global resources that outlive its Arc
    // allocation (for example persistent subprocess/client sessions). When a
    // rebuild disables a capability, it will not appear in `loaded_caps`, so it
    // would otherwise miss the normal configure pass below. Give removed
    // capabilities one final configure call with the new config so they can
    // observe their disabled state and tear down cleanly.
    if let Some((_prev_cfg, prev_caps)) = &opts.existing_capabilities {
        for prev_cap in prev_caps.iter() {
            if !loaded_caps.iter().any(|cap| cap.name() == prev_cap.name()) {
                prev_cap.configure(&cfg);
            }
        }
    }

    // Let capabilities seed/refresh their live state from the merged runtime
    // config after workspace roots are known. Rebuilds call this even when the
    // discovery fingerprint is unchanged and `loaded_caps` were reused, so
    // config reloads can update process-global capability state without a
    // bespoke seeding block in the CLI.
    for cap in &loaded_caps {
        cap.configure(&cfg);
    }

    // Each capability contributes a set of fully-formed tools (schema + Rust
    // handler in one `Tool`) via `tools()`; gather them into the agent's tool
    // set. The capability `Arc`s move into the agent as the single owner.
    let mut cap_tools: Vec<Tool<CapabilityContext>> = vec![];
    let mut tool_origins: Vec<(String, String)> = vec![];
    for cap in &loaded_caps {
        for t in cap.tools() {
            tool_origins.push((t.def.name.clone(), cap.name().to_string()));
            cap_tools.push(t);
        }
    }
    // A tool name reaching the model twice would be a provider error / ambiguous
    // dispatch. It can only happen by construction — two *coexisting* capabilities
    // declaring the same `#[tool(name = ...)]` — so fail loudly at assembly rather
    // than ship an ambiguous tool set.
    assert_unique_tool_names(&tool_origins);
    #[cfg(debug_assertions)]
    {
        if let Err(error) = capabilities_core::check_tool_metadata(&cap_tools) {
            debug_assert!(false, "tool metadata incomplete at agent assembly: {error}");
        }
    }

    // Compose the system prompt: the one-line base persona plus each loaded
    // capability's own instruction block. The agent receives all tools AND all
    // capability features (e.g. their prompts) — there is no separate
    // instructions doc.
    let mut system = effective_system_prompt(&cfg);
    let cap_instructions: Vec<String> = loaded_caps
        .iter()
        .filter_map(|c| c.instructions())
        .collect();
    if !cap_instructions.is_empty() {
        system.push_str("\n\n# Capabilities\n\n");
        system.push_str(&cap_instructions.join("\n\n"));
    }

    // Approval is no longer wired here: the `permission` capability owns the
    // gate via its `before_tool` hook (it reads each tool's `read_only` bit,
    // supplied per call by the run loop, and the active mode). The engine
    // injects the interactive approval channel onto the per-turn
    // `CapabilityContext`; the run loop denies any writable tool no capability
    // authorizes (fail-safe backstop).

    let mut builder = Agent::<CapabilityContext, String>::builder()
        .model_arc(model_impl)
        .system_prompt(system)
        // Hand the loaded capabilities to the agent so the run loop can fire
        // their lifecycle hooks. AgentBundle exposes this same allocation via
        // accessors rather than keeping a second shadow list.
        .capabilities(loaded_caps);
    for t in cap_tools {
        builder = builder.tool(t);
    }
    let agent = Arc::new(builder.build());

    AgentBundle {
        agent,
        config: cfg,
        model_name: model_str,
        registry: opts.registry,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Mutex, PoisonError};

    /// The tool-name collision detector returns the clashing name + both owners
    /// when two coexisting capabilities declare the same tool, and `None` when
    /// every name is unique. (The assembly-time `assert_unique_tool_names`
    /// panics on the `Some` case; this exercises the pure logic in isolation.)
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
    }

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
        capabilities_core::register_capability_in(&registry, move |_| {
            Arc::new(ConfigureCap {
                seen: seen_for_factory.clone(),
            }) as Arc<dyn Capability>
        });

        let mut cfg1 = Config::default();
        cfg1.set_capability_config_str("configure-test-cap", "value", "first");
        let bundle1 = build_agent(BuildAgentOptions {
            model: Some("openai:test-model".into()),
            config: Some(cfg1),
            registry: Some(registry.clone()),
            existing_capabilities: None,
        });

        let mut cfg2 = (*bundle1.config).clone();
        cfg2.set_capability_config_str("configure-test-cap", "value", "second");
        let _bundle2 = build_agent(BuildAgentOptions {
            model: Some("openai:test-model".into()),
            config: Some(cfg2),
            registry: Some(registry),
            existing_capabilities: Some((bundle1.config.clone(), bundle1.capability_set())),
        });

        let got = seen.lock().unwrap_or_else(PoisonError::into_inner).clone();
        assert_eq!(got, ["first", "second"]);
    }

    #[test]
    fn build_agent_configures_removed_capabilities_for_teardown() {
        struct TeardownCap {
            seen_enabled: Arc<Mutex<Vec<bool>>>,
        }
        impl Capability for TeardownCap {
            fn name(&self) -> &'static str {
                "teardown-test-cap"
            }
            fn configure(&self, cfg: &Config) {
                self.seen_enabled
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push(cfg.capability_enabled("teardown-test-cap"));
            }
        }

        let registry = Arc::new(Registry::new());
        let seen_enabled = Arc::new(Mutex::new(Vec::new()));
        let seen_for_factory = seen_enabled.clone();
        capabilities_core::register_capability_in(&registry, move |_| {
            Arc::new(TeardownCap {
                seen_enabled: seen_for_factory.clone(),
            }) as Arc<dyn Capability>
        });

        let bundle1 = build_agent(BuildAgentOptions {
            model: Some("openai:test-model".into()),
            config: Some(Config::default()),
            registry: Some(registry.clone()),
            existing_capabilities: None,
        });

        let mut cfg2 = (*bundle1.config).clone();
        cfg2.capabilities
            .entry("teardown-test-cap".to_string())
            .or_default()
            .enabled = false;
        let _bundle2 = build_agent(BuildAgentOptions {
            model: Some("openai:test-model".into()),
            config: Some(cfg2),
            registry: Some(registry),
            existing_capabilities: Some((bundle1.config.clone(), bundle1.capability_set())),
        });

        let got = seen_enabled
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        assert_eq!(got, [true, false]);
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
        capabilities_core::register_capability_in(&registry, |_| {
            Arc::new(MarkerCap) as Arc<dyn Capability>
        });

        let bundle = build_agent(BuildAgentOptions {
            model: Some("openai:test-model".into()),
            config: Some(Config::default()),
            registry: Some(registry),
            existing_capabilities: None,
        });

        let bundle_set = bundle.capability_set();
        let agent_set = bundle.agent.capability_set();
        assert!(Arc::ptr_eq(&bundle_set, &agent_set));
        assert_eq!(bundle.capabilities().len(), 1);
        assert_eq!(bundle.capabilities()[0].name(), "marker-cap");
    }
}
