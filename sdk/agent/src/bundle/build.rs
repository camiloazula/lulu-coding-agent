//! [`build_bundle`]: the options it takes, the errors it returns, and its
//! phases, which assemble an [`AgentBundle`].

use std::collections::BTreeSet;
use std::sync::Arc;

use capabilities_core::{
    CanonicalTool, Capability, CapabilityContext, CapabilityResources, CodeIntelligence,
    HistoryMaintainer, PluginMcpServers, PluginSkillRoots, Provided, Registry, Resource,
    SessionMemory, Shell, ToolClaims, WorkingSet, WorkspaceDirs,
};
use config::credentials::CredentialStore;
use config::{Config, StorageDirs};
use model::{Model, ModelRef, Tool};
use providers::{resolve_model, unconfigured_model};
use thiserror::Error;

use super::{AgentBundle, Stores};
use crate::bundle::session_states::SessionStates;
use crate::bundle::system_prompt::compose_system_prompt;
use crate::conversation::Keeping;
use crate::run::{CapabilitySet, Runner};

/// First `(tool_name, owner_a, owner_b)` where two entries share a tool name,
/// or `None` if every name in `tools` (a list of `(tool_name, capability_name)`)
/// is unique. Pure so the collision logic is unit-testable without a
/// capability registry.
pub(super) fn find_tool_name_collision(
    tools: &[(String, String)],
) -> Option<(String, String, String)> {
    let mut owner: std::collections::HashMap<&str, &str> = std::collections::HashMap::new();
    for (name, capability) in tools {
        if let Some(previous) = owner.insert(name.as_str(), capability.as_str()) {
            return Some((name.clone(), previous.to_string(), capability.clone()));
        }
    }
    None
}

/// The owner a tool-name collision names for the caller's own tools
/// ([`BundleOptions::tools`]).
const OWN_TOOLS_OWNER: &str = "agent";

pub(super) fn ensure_unique_tool_names(tools: &[(String, String)]) -> Result<(), BundleBuildError> {
    if let Some((tool_name, first_capability, second_capability)) = find_tool_name_collision(tools)
    {
        return Err(BundleBuildError::ToolNameCollision {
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
pub(super) fn withheld_by_ownership(
    name: &str,
    owned: Option<&[CanonicalTool]>,
    switched_off: &BTreeSet<CanonicalTool>,
) -> bool {
    let Some(tool) = CanonicalTool::parse(name) else {
        return false;
    };
    switched_off.contains(&tool) || !owned.is_some_and(|owned| owned.contains(&tool))
}

pub(super) fn ensure_tool_metadata(
    tools: &[Tool<CapabilityContext>],
) -> Result<(), BundleBuildError> {
    capabilities_core::check_tool_metadata(tools).map_err(BundleBuildError::InvalidToolMetadata)
}

pub(super) fn ensure_singleton_resource<'a>(
    resource: &'static str,
    owners: impl IntoIterator<Item = &'a str>,
) -> Result<(), BundleBuildError> {
    let mut owners = owners.into_iter();
    let Some(first_capability) = owners.next() else {
        return Ok(());
    };
    if let Some(second_capability) = owners.next() {
        return Err(BundleBuildError::SingletonResourceCollision {
            resource,
            first_capability: first_capability.to_string(),
            second_capability: second_capability.to_string(),
        });
    }
    Ok(())
}

/// Expected configuration and assembly failures returned by [`build_bundle`].
/// Programming panics from capability implementations are deliberately not
/// folded into this type; callers can distinguish those from invalid config.
#[derive(Debug, Error)]
pub enum BundleBuildError {
    // There is no `ModelResolution` variant. Routing a selection to a provider
    // used to be a fallible parse discovered here, at build time; `ModelRef`
    // validates the provider where it is accepted, so `resolve_model` is
    // infallible and this whole failure mode no longer exists.
    #[error(transparent)]
    AgentConstruction(#[from] crate::run::RunnerBuildError),
    #[error("invalid tool metadata: {0}")]
    InvalidToolMetadata(capabilities_core::ToolMetadataError),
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

/// A previous bundle's config + discovered capabilities + per-session state,
/// passed into [`BundleOptions::existing_capabilities`] so a rebuild can
/// reuse the capability set instead of re-discovering it, and always keeps
/// every session's state.
pub type ExistingCapabilities = (Arc<Config>, CapabilitySet, SessionStates);

/// Options for building an agent; [`crate::AgentBuilder`] fills them from
/// code. There is one brain: the system prompt is always composed (the base
/// persona plus every loaded capability's instruction block) and the full
/// discovered tool set, plus [`Self::tools`], is always attached. Nothing is
/// read from disk: a client that wants Lulu's config file loads it and passes
/// it as `config`.
#[derive(Default)]
pub struct BundleOptions {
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
    /// this config, `build_bundle` reuses the capability set instead of
    /// re-instantiating every registered factory — see
    /// [`capabilities_core::discover_external_cached`]. `None` on the very
    /// first build (no previous bundle to compare against).
    pub existing_capabilities: Option<ExistingCapabilities>,
    /// Where the keys of the providers marked `has_keyring_secret` are
    /// fetched from; `None` fetches none (the keys `config` already holds are
    /// used as they are). The CLIENT picks the store (the SDK picks no
    /// location): the OS keyring for lulu, a `MemoryStore` for a host. The
    /// fetch is blocking, so `build_bundle` is called off the async workers, as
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

/// The name [`BundleOptions`] had before it was the bundle's.
#[deprecated(since = "0.1.0", note = "renamed `BundleOptions`")]
pub type BuildAgentOptions = BundleOptions;

/// The name [`BundleBuildError`] had before it was the bundle's.
#[deprecated(since = "0.1.0", note = "renamed `BundleBuildError`")]
pub type BuildAgentError = BundleBuildError;

/// [`build_bundle`] under the name it had before.
#[deprecated(since = "0.1.0", note = "renamed `build_bundle`")]
pub fn build_agent(options: BundleOptions) -> Result<AgentBundle, BundleBuildError> {
    build_bundle(options)
}

/// Build an agent: a single free-text (`O = String`) capability agent with
/// the full discovered tool set, the composed system prompt, and the approval
/// gateway. There is no role/decision variant — one agent runs every turn.
///
/// The phases run in this order on purpose: nothing is bound or configured
/// until the singletons and the tools are validated, so a failed rebuild
/// leaves a reused capability untouched.
pub fn build_bundle(options: BundleOptions) -> Result<AgentBundle, BundleBuildError> {
    let mut config = options.config.unwrap_or_default();
    if let Some(store) = &options.credentials {
        // A key that cannot be fetched stays unset; the frontends report the
        // keyring's state from their own hydration, so this outcome only logs.
        config::credentials::hydrate_keys(&mut config, store.as_ref());
    }
    let cfg = Arc::new(config);
    let chosen = choose_model(options.model_impl, options.model, &cfg);
    let loaded = load_capabilities(
        options.registry,
        options.existing_capabilities.as_ref(),
        &cfg,
    );
    let singletons = singletons_of(&loaded.capabilities)?;
    let tools = collect_tools(
        &loaded.capabilities,
        &options.tools,
        &singletons,
        options.storage.as_ref(),
        &cfg,
    )?;
    bind_and_configure(
        &loaded.capabilities,
        &singletons,
        options.storage.clone(),
        options.secret_store.clone(),
        &cfg,
    );
    let runner = assemble_runner(
        &cfg,
        chosen.model,
        chosen.reference.as_ref(),
        loaded.capabilities,
        tools.tools,
    )?;

    Ok(AgentBundle {
        runner,
        config: cfg,
        model: chosen.reference,
        registry: loaded.registry,
        storage: options.storage,
        tools: options.tools,
        custom_model: chosen.custom,
        stores: Arc::new(Stores {
            credentials: options.credentials,
            secret_store: options.secret_store,
        }),
        workspace_dirs: Arc::from(singletons.workspace_dirs),
        code_intelligence: singletons.offered.get::<dyn CodeIntelligence>(),
        keeping: Keeping {
            maintainer: singletons.offered.get::<dyn HistoryMaintainer>(),
            memory: singletons.offered.get::<dyn SessionMemory>(),
        },
        session_states: loaded.session_states,
        tools_generation: tools.generation,
    })
}

/// The model a bundle runs ([`choose_model`]).
struct ChosenModel {
    /// The caller's own model ([`BundleOptions::model_impl`]), when it
    /// gave one.
    custom: Option<Arc<dyn Model>>,
    /// The selection, `None` for the caller's own model or when nothing is
    /// selected.
    reference: Option<ModelRef>,
    /// The model the runner sends to.
    model: Arc<dyn Model>,
}

/// The caller's own model, or the one `model` (else the config) selects.
fn choose_model(
    custom_model: Option<Arc<dyn Model>>,
    model: Option<ModelRef>,
    cfg: &Config,
) -> ChosenModel {
    // The caller's own model serves as given, with no selection. Otherwise no
    // selection is a real state (fresh install, or `model:` removed) with its
    // own model handle instead of an empty-string id that resolved to a live
    // Anthropic client aimed at nothing.
    let model_ref = if custom_model.is_some() {
        None
    } else {
        model.or_else(|| cfg.model.clone())
    };
    let model_impl = custom_model.clone().unwrap_or_else(|| {
        model_ref
            .as_ref()
            .map_or_else(unconfigured_model, |reference| {
                resolve_model(reference, cfg)
            })
    });
    ChosenModel {
        custom: custom_model,
        reference: model_ref,
        model: model_impl,
    }
}

/// The capabilities a bundle loads ([`load_capabilities`]).
struct LoadedCapabilities {
    /// The registry they were discovered from.
    registry: Arc<Registry>,
    /// The loaded capabilities, in registration order.
    capabilities: Vec<Arc<dyn Capability>>,
    /// Every session's state, the previous bundle's when there is one.
    session_states: SessionStates,
}

/// Walk the registered capability factories and filter by config (slot
/// picks for `Slot(_)` caps, enable/disable for `Open` caps) — reusing the
/// previous bundle's capability set when nothing discovery-relevant
/// changed (e.g. a plain `/model` switch).
fn load_capabilities(
    registry: Option<Arc<Registry>>,
    existing: Option<&ExistingCapabilities>,
    cfg: &Config,
) -> LoadedCapabilities {
    let session_states = existing
        .map(|(_, _, states)| states.clone())
        .unwrap_or_default();
    // No registry given: this agent gets its own, empty one. Nothing is shared
    // with another agent in the process unless the caller shares it.
    let registry = registry.unwrap_or_default();
    let loaded_caps = capabilities_core::discover_external_cached(
        cfg,
        existing.map(|(prev_cfg, prev_caps, _)| (prev_cfg.as_ref(), prev_caps.as_slice())),
        &registry,
    );
    LoadedCapabilities {
        registry,
        capabilities: loaded_caps,
        session_states,
    }
}

/// The singleton resources of a bundle, each from the one capability that
/// provides it ([`singletons_of`]).
struct Singletons {
    /// The workspace roots: the provider's, else the process's folder.
    workspace_dirs: Vec<std::path::PathBuf>,
    /// Every resource a capability offered, each its sole owner's handle.
    offered: CapabilityResources,
}

/// The singleton resources in the order bundle assembly checks them, which is
/// the order a doubly wrong bundle's error depends on: with two collisions,
/// the one first in this list is reported.
pub(super) const CHECK_ORDER: [&str; 9] = [
    WorkspaceDirs::NAME,
    <dyn CodeIntelligence>::NAME,
    <dyn HistoryMaintainer>::NAME,
    <dyn PluginSkillRoots>::NAME,
    <dyn PluginMcpServers>::NAME,
    <dyn SessionMemory>::NAME,
    <dyn WorkingSet>::NAME,
    <dyn Shell>::NAME,
    <dyn ToolClaims>::NAME,
];

/// What each of `capabilities` offers ([`Capability::provide`]), beside its name, in
/// registration order.
pub(super) fn offers(capabilities: &[Arc<dyn Capability>]) -> Vec<(&str, Provided)> {
    capabilities
        .iter()
        .map(|capability| (capability.name(), Provided::of(capability.as_ref())))
        .collect()
}

/// Refuse a resource two capabilities offer. Registration order must not
/// silently choose between two providers: tools already reject ambiguous
/// names, and typed resources deserve the same fail-loud assembly rule. The
/// resources of [`CHECK_ORDER`] are checked in its order, then any other
/// resource in the order first offered; the first collision is the error.
/// [`build_bundle`] and [`AgentBundle::new`](super::AgentBundle::new) both
/// check this way.
pub(super) fn check_singletons(offers: &[(&str, Provided)]) -> Result<(), BundleBuildError> {
    let mut names: Vec<&'static str> = CHECK_ORDER.to_vec();
    for (_, provided) in offers {
        for name in provided.names() {
            if !CHECK_ORDER.contains(&name) && !names.contains(&name) {
                names.push(name);
            }
        }
    }
    for name in names {
        ensure_singleton_resource(
            name,
            offers
                .iter()
                .filter(|(_, provided)| provided.names().any(|offered| offered == name))
                .map(|(owner, _)| *owner),
        )?;
    }
    Ok(())
}

/// Every resource `offers` holds, each the first owner's handle.
pub(super) fn offered(offers: Vec<(&str, Provided)>) -> CapabilityResources {
    offers.into_iter().fold(
        CapabilityResources::default(),
        |resources, (_, provided)| resources.with_offered(provided),
    )
}

/// Resolve singleton resources once per bundle: each capability is asked
/// what it offers, no resource may have two owners ([`check_singletons`]),
/// and each one's handle is its sole owner's.
fn singletons_of(loaded_caps: &[Arc<dyn Capability>]) -> Result<Singletons, BundleBuildError> {
    let offers = offers(loaded_caps);
    check_singletons(&offers)?;
    let offered = offered(offers);

    // Resolve workspace roots once per bundle. The bundle, capability
    // resources, and request contexts all receive this immutable snapshot, so
    // concurrent agents cannot overwrite one another's workspace. Fall back
    // to the process cwd only when no sandbox-style backend reports roots.
    let workspace_roots = offered.get::<WorkspaceDirs>().unwrap_or_else(|| {
        vec![std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from("."))]
    });

    Ok(Singletons {
        workspace_dirs: workspace_roots,
        offered,
    })
}

/// The tools a bundle offers ([`collect_tools`]).
struct CollectedTools {
    /// The capabilities' tools, then the caller's own.
    tools: Vec<Tool<CapabilityContext>>,
    /// The capabilities' tool generation, read before the tools were.
    generation: u64,
}

/// Collect the capabilities' tools that stand, then the caller's own
/// `own_tools`, and validate them: names unique, metadata whole.
fn collect_tools(
    loaded_caps: &[Arc<dyn Capability>],
    own_tools: &[Tool<CapabilityContext>],
    singletons: &Singletons,
    storage: Option<&StorageDirs>,
    cfg: &Config,
) -> Result<CollectedTools, BundleBuildError> {
    // A canonical name a plugin owns is served by the plugin's alias (the MCP
    // capability publishes it). With no owner no tool of that name stands: an
    // alias still standing from before (MCP reads its new servers after this,
    // in `configure`) is withheld, so a plugin just turned off serves nothing.
    // Read where the plugins capability will look once bound to this
    // agent's storage, so the owner here is the one MCP is handed.
    let owners: Option<Vec<CanonicalTool>> =
        singletons.offered.get::<dyn ToolClaims>().map(|claims| {
            let claims = claims.claims(cfg, &singletons.workspace_dirs, storage);
            CanonicalTool::ALL
                .iter()
                .copied()
                .filter(|tool| capabilities_core::owner_of(&claims, *tool).is_some())
                .collect()
        });

    // A canonical name the config switches off (a project that forbids web
    // search) has no tool at all, whoever would serve it.
    let switched_off = CanonicalTool::switched_off_in(cfg);

    // Validate every tool before mutating a reused capability through
    // `bind_resources` or `configure`. If candidate assembly fails, the
    // agent keeps its old bundle, whose shared capability Arcs must remain
    // exactly as they were before the attempted rebuild.
    // Read before the tools are collected: a tool found in between makes the
    // bundle stale, so the next turn collects again, never misses it.
    // A panicked read counts as 0: the first generation read whole
    // afterwards then differs, and the next turn collects again.
    let tools_generation = crate::run::tools_generation_of(loaded_caps).unwrap_or(0);
    let mut cap_tools: Vec<Tool<CapabilityContext>> = vec![];
    let mut tool_origins: Vec<(String, String)> = vec![];
    let offered: Vec<_> = loaded_caps
        .iter()
        .map(|capability| (capability, capability.tools()))
        .collect();
    for (capability, tools) in offered {
        for tool in tools {
            if withheld_by_ownership(&tool.def.name, owners.as_deref(), &switched_off) {
                continue;
            }
            tool_origins.push((tool.def.name.clone(), capability.name().to_string()));
            cap_tools.push(tool);
        }
    }
    // The caller's own tools go last and answer to the same rules.
    for tool in own_tools {
        tool_origins.push((tool.def.name.clone(), OWN_TOOLS_OWNER.to_string()));
        cap_tools.push(tool.clone());
    }
    ensure_unique_tool_names(&tool_origins)?;
    ensure_tool_metadata(&cap_tools)?;
    Ok(CollectedTools {
        tools: cap_tools,
        generation: tools_generation,
    })
}

/// Hand every capability the bundle's resources, then let it configure
/// itself from `cfg`.
fn bind_and_configure(
    loaded_caps: &[Arc<dyn Capability>],
    singletons: &Singletons,
    storage: Option<StorageDirs>,
    secret_store: Option<Arc<dyn CredentialStore>>,
    cfg: &Config,
) {
    // Whose guide files are named and required read is the project's setting,
    // found from the folder the session runs in as every frontend finds it.
    let guide_scope = singletons
        .workspace_dirs
        .first()
        .map_or_else(Default::default, |folder| {
            crate::commands::project::Project::find(cfg, folder).guides
        });
    let resources = singletons
        .offered
        .clone()
        .with_workspace_dirs(singletons.workspace_dirs.clone())
        .with_guide_scope(guide_scope)
        .with_storage(storage)
        .with_credentials(secret_store);
    for capability in loaded_caps {
        capability.bind_resources(&resources);
    }

    // Let capabilities seed/refresh their live state from the merged runtime
    // config after workspace roots are known. Rebuilds call this even when the
    // discovery fingerprint is unchanged and `loaded_caps` were reused, so
    // config reloads can update process-global capability state without a
    // bespoke seeding block in the CLI.
    for capability in loaded_caps {
        capability.configure(cfg);
    }
}

/// The runner: the composed system prompt, `model`, the capabilities, the
/// live reasoning settings of `chosen_model`'s provider, the iteration limit and the
/// tools.
fn assemble_runner(
    cfg: &Config,
    model: Arc<dyn Model>,
    chosen_model: Option<&ModelRef>,
    loaded_caps: Vec<Arc<dyn Capability>>,
    tools: Vec<Tool<CapabilityContext>>,
) -> Result<Arc<Runner<CapabilityContext, String>>, BundleBuildError> {
    // Compose the system prompt: the one-line base persona, then the workflow
    // and rules with each loaded capability's guidance in the workflow step
    // where the model uses its tools. The agent receives all tools AND all
    // capability features (e.g. their prompts) — there is no separate
    // instructions doc.
    let capability_instructions: Vec<_> = loaded_caps
        .iter()
        .flat_map(|capability| capability.instructions())
        .collect();
    let system = compose_system_prompt(cfg, &capability_instructions);

    // Approval is no longer wired here: the `permission` capability owns the
    // gate via its `before_tool` hook (it reads each tool's `read_only` bit,
    // supplied per call by the run loop, and the active mode). The agent
    // injects the interactive approval channel onto the per-turn
    // `CapabilityContext`; the run loop denies any writable tool no capability
    // authorizes (fail-safe backstop).

    let mut builder = Runner::<CapabilityContext, String>::builder()
        .model_arc(model)
        .system_prompt(system)
        // Hand the loaded capabilities to the agent so the run loop can fire
        // their lifecycle hooks. AgentBundle exposes this same allocation via
        // accessors rather than keeping a second shadow list.
        .capabilities(loaded_caps);
    // Reasoning effort is the SDK's own live setting, one value per provider
    // name: with no provider, or one whose protocol is unresolved, there is no
    // level to send.
    if let Some(setting) =
        chosen_model.and_then(|chosen_model| crate::effort_setting(cfg, &chosen_model.provider))
    {
        builder = builder.effort(setting);
    }
    if let Some(setting) =
        chosen_model.and_then(|chosen_model| crate::thinking_setting(cfg, &chosen_model.provider))
    {
        builder = builder.thinking(setting);
    }
    // The turn's iteration limit is the user's (`agent.max_iterations`); unset is
    // the runner's own default.
    if let Some(steps) = cfg.agent.max_iterations() {
        builder = builder.max_iterations(steps);
    }
    for tool in tools {
        builder = builder.tool(tool);
    }
    Ok(Arc::new(builder.build()?))
}
