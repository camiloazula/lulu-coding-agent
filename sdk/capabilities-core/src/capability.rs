//! Capability contract and metadata validation.

use crate::{
    CapabilityContext, CapabilityResources, CapabilitySetting, Hooks, Instruction, LiveSetting,
    Provided, StatusRow,
};
use config::Config;
use model::{TemplateError, Tool};
use serde_json::Value;

mod folder_programs;

pub use folder_programs::{register_folder_programs, stop_programs_in, FolderPrograms};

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
    /// Mutex slot: of the capabilities that fill one, one is loaded per
    /// session. `Slot("io")` is the files and shell (`io-local`),
    /// `Slot("approval")` the gate that asks for a decision.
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

/// A capability can add tools, modify requests, react to responses,
/// and contribute slash commands. Where it acts on a run is the hook traits
/// it names in [`Capability::hooks`]; [`Hooks`] says the order they run in.
pub trait Capability: Send + Sync + 'static {
    // What it is.
    /// The capability's id (`io-local`, `web-fetch-direct`): the name a
    /// config file writes it under (`capabilities.<id>`) and the one the
    /// set and its frontends key it by. Its crate declares it as `ID`, and
    /// the type is named from it (GUIDELINES.md, "Structure"), never the
    /// other way: it is in people's config files, so it does not change.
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

    // Its settings.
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
    /// Default: the default of each of its [`settings`](Self::settings). A
    /// capability that owns settings (e.g. permission's `mode`, io's sandbox
    /// settings) has their defaults here, with the capability rather than
    /// scattered as hard-coded fallbacks.
    fn default_config(&self) -> serde_json::Map<String, Value> {
        self.settings()
            .iter()
            .map(|setting| (setting.key().to_string(), setting.default_config_value()))
            .collect()
    }

    /// Apply the current merged runtime config to any live state this
    /// capability owns. Called by the framework after discovery on initial
    /// build and every config-driven rebuild. Live switch paths may still call
    /// capability-specific setters directly between rebuilds.
    ///
    /// Only loaded capabilities are configured. When a rebuild removes one,
    /// the bundle releases its resources through
    /// [`Lifecycle::shutdown`](crate::Lifecycle::shutdown).
    /// This synchronous method must not block on network/process startup; it
    /// may schedule tracked, generation-guarded background discovery. Never
    /// spawn untracked teardown work from this method.
    fn configure(&self, _cfg: &Config) {}

    // What it shares with the other capabilities.
    /// Offer the resources this capability shares with its peers: each a
    /// [`Resource`](crate::Resource), put in `out` with [`Provided::provide`].
    /// Bundle assembly asks every loaded capability once, refuses a resource
    /// two of them offer, and hands each one's sole handle to every
    /// capability through [`Capability::bind_resources`]. Default: nothing.
    fn provide(&self, _out: &mut Provided) {}

    /// Inject typed resources collected from the complete loaded capability
    /// set. Called during bundle assembly before [`Capability::configure`].
    /// Stateless capabilities can keep the default no-op.
    fn bind_resources(&self, _resources: &CapabilityResources) {}

    // What it gives the model and the person.
    /// Guidance contributed to the agent's system prompt, one [`Instruction`]
    /// per workflow step in which the model uses this capability's tools.
    /// Only about this capability's own tools: the base instructions name none,
    /// so a capability that is off leaves nothing behind. Say a fact once; a
    /// tool description already says what its tool does. Empty when the tool
    /// descriptions suffice.
    fn instructions(&self) -> Vec<Instruction> {
        Vec::new()
    }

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

    /// Rows this capability contributes to the `/status` report, shown under
    /// one "Capabilities" section. `ctx` is a detached, out-of-turn context
    /// carrying the live model, provider, session id, and session state.
    /// Must be cheap and must not block: `/status` is answered mid-turn.
    fn status_rows(&self, _ctx: &CapabilityContext) -> Vec<StatusRow> {
        Vec::new()
    }

    // Where it acts on a run.
    /// The hook traits this capability implements ([`Hooks`]): the dispatcher
    /// asks a group it names through its trait, and leaves one it does not
    /// name at that trait's defaults. Default: none.
    fn hooks(&self) -> Hooks<'_> {
        Hooks::none()
    }
}

// A loaded capability is its trait object, `Arc<dyn Capability>`, with no
// wrapper: the trait gives its name, kind, description and tools, and
// building one cannot fail, so no failed load is modelled. A backend that
// fails after it loads (an MCP server) says so in its own status rows.

/// What [`check_tool_metadata`] and [`check_tool_display`] find wrong with a
/// tool's metadata: the first problem, by the tool's name. Its `Debug` is its
/// words, so a failed `expect` in a capability's test reads the problem.
#[derive(thiserror::Error)]
pub enum ToolMetadataError {
    #[error("tool '{name}' has an empty description")]
    EmptyDescription { name: String },
    #[error("tool '{name}' parameter '{field}' has no description")]
    UndescribedParameter { name: String, field: String },
    #[error("tool '{name}' declares no display verb")]
    NoDisplay { name: String },
    #[error("tool '{name}' has the verb '{verb}': one word in sentence case, with no `_` or `-`")]
    NotOneWord { name: String, verb: String },
    #[error("tool '{name}': {problem}")]
    Template {
        name: String,
        problem: TemplateError,
    },
    #[error("tool '{name}' shows the argument '{key}', which its schema lacks")]
    UnknownArgument { name: String, key: String },
}

impl std::fmt::Debug for ToolMetadataError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Display::fmt(self, formatter)
    }
}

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
pub fn check_tool_metadata(tools: &[Tool<CapabilityContext>]) -> Result<(), ToolMetadataError> {
    for tool in tools {
        if tool.def.description.trim().is_empty() {
            return Err(ToolMetadataError::EmptyDescription {
                name: tool.def.name.clone(),
            });
        }
        let Some(props) = tool
            .def
            .parameters
            .get("properties")
            .and_then(|parameters| parameters.as_object())
        else {
            continue;
        };
        for (field, schema) in props {
            let has_desc = schema
                .get("description")
                .and_then(|description| description.as_str())
                .is_some_and(|text| !text.trim().is_empty());
            if !has_desc {
                return Err(ToolMetadataError::UndescribedParameter {
                    name: tool.def.name.clone(),
                    field: field.clone(),
                });
            }
        }
    }
    Ok(())
}

/// Validate that every tool declares how a person sees its calls: a display
/// whose verb is one word in sentence case (`Read`, `Map`; never an id like
/// `repo_map`), and whose target reads only arguments the tool's schema has.
/// Each capability's metadata test runs it over its tools, and the `lulu`
/// binary over every tool it registers; agent assembly does not, so a tool
/// built by hand without a display still loads (its name made readable stands
/// in). Returns the first problem.
pub fn check_tool_display(tools: &[Tool<CapabilityContext>]) -> Result<(), ToolMetadataError> {
    for tool in tools {
        let name = &tool.def.name;
        let Some(display) = &tool.def.display else {
            return Err(ToolMetadataError::NoDisplay { name: name.clone() });
        };
        if !model::tool_display::is_one_word_verb(&display.verb) {
            return Err(ToolMetadataError::NotOneWord {
                name: name.clone(),
                verb: display.verb.to_string(),
            });
        }
        let properties = tool
            .def
            .parameters
            .get("properties")
            .and_then(Value::as_object);
        for key in display
            .argument_keys()
            .map_err(|problem| ToolMetadataError::Template {
                name: name.clone(),
                problem,
            })?
        {
            if !properties.is_some_and(|props| props.contains_key(key)) {
                return Err(ToolMetadataError::UnknownArgument {
                    name: name.clone(),
                    key: key.to_string(),
                });
            }
        }
    }
    Ok(())
}
