use model::{BackendProtocol, ModelRef, ProviderName};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap};

mod agent;
mod app;
mod capability_entry;
mod changed;
mod guides;
mod held_keys;
mod key_for_route;
mod key_store;
mod key_variable;
mod logger;
mod model_ref_compat;
mod profile;
mod project_config;
mod provider;
mod redacted_debug;
mod telemetry;
mod telemetry_compat;
mod ui;
mod withheld_key;

pub use agent::AgentSettings;
pub use app::{AppSettings, AppearanceSettings, ColourSettings, ThemePreset};
pub use capability_entry::{CapabilityEntry, ToolSwitch};
pub use changed::{Address, SaveBase, SessionChanges, Settlement};
pub use guides::{switched_off, GuideScope};
pub use held_keys::HeldKeys;
pub use key_store::{KeyStore, KeysInForce};
pub use key_variable::{api_key_env_var, is_key_variable_name, is_variable_name, SECRET_ENV_VARS};
pub use logger::LoggerSettings;
pub use profile::{Profile, DEFAULT_PROFILE};
pub use project_config::ProjectConfig;
pub use provider::ProviderConfig;
pub use redacted_debug::is_secret_key;
pub use telemetry::TelemetrySettings;
pub use ui::{DiffPalette, ThemeChoice, UiSettings};
pub use withheld_key::{ProjectKeyVariable, WithheldKey};

use model_ref_compat::de_model_ref;
use telemetry_compat::de_telemetry_compat;

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Config {
    /// The selected model, as a structured `{provider, id}` pair. Never a
    /// `provider:model` string: model ids contain colons of their own, so a flat
    /// string cannot be taken apart again reliably. See [`model::ModelRef`].
    ///
    /// `skip_serializing_if` so an unset selection is OMITTED rather than
    /// written as `model: null` — a null on disk reads like a deliberate "no
    /// model" and is the shape a lost-state write would leave behind.
    #[serde(
        default,
        deserialize_with = "de_model_ref",
        skip_serializing_if = "Option::is_none"
    )]
    pub model: Option<ModelRef>,
    /// The default agent convention profile (`agents`, `claude` or `off`); read it
    /// with [`Config::profile`], which folds in [`DEFAULT_PROFILE`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    /// Where provider keys are kept: `keyring` (the default, omitted from the
    /// file) or `env`. Read it with [`Config::key_store`]. The user's own file
    /// only: a project's is dropped by the merge. It applies at the next start
    /// (see [`Config::keys_in_force`] for what this process does now).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_store: Option<String>,
    /// Configured providers — credentials/endpoint plus the models each knows
    /// (models carry their own settings). Read via the `api_key` /
    /// `provider_base_url` / `constrain_tools` / `model_settings` accessors.
    ///
    /// Keyed by the user's [`ProviderName`] (any number, over the two wire
    /// protocols), so a bad name is a load-time error naming the key; a provider
    /// whose protocol cannot be resolved is one too (see
    /// [`Config::protocol_of`]). Ordered (`BTreeMap`) so the written document has
    /// a stable key order.
    #[serde(default)]
    pub providers: BTreeMap<ProviderName, ProviderConfig>,
    /// The provider keys this process holds, the ones it refused, and the OS
    /// keyring as this process found it: never saved, never printed by
    /// `Debug` (the keys' providers only). Public only because a struct with
    /// a private field cannot be built with `..Default::default()` by another
    /// crate, which every client and test does.
    #[serde(skip)]
    pub held_keys: HeldKeys,
    /// Where this process keeps provider keys, as boot stamped it: not always
    /// the saved `key_store` (`LULU_KEYRING` wins for a run, and a change of the
    /// setting applies at the next start). `None` for a config no boot has seen.
    /// Not saved; carried across a reload; read it through
    /// [`Config::keys_in_force`].
    #[serde(skip)]
    pub keys_in_force: Option<KeysInForce>,
    /// What a save of this document merges against: what this process
    /// changed since the document was last read or saved, and the providers
    /// the file had then. Never saved. Public for the same reason as
    /// `held_keys`.
    #[serde(skip)]
    pub save_base: SaveBase,
    /// What the PROJECT config file set that the merge keeps apart from the
    /// user's own settings: never read from or written to a file. Public for
    /// the same reason as `held_keys`.
    #[serde(skip)]
    pub from_project: FromProject,
    #[serde(default)]
    pub logger: LoggerSettings,
    // `deserialize_with` handles the legacy `telemetry: <bool>` form; the
    // `default` covers the field being absent entirely.
    #[serde(default, deserialize_with = "de_telemetry_compat")]
    pub telemetry: TelemetrySettings,
    /// Terminal UI appearance: `ui.theme` and `ui.diff_palette`.
    #[serde(default)]
    pub ui: UiSettings,
    /// The desktop app's own settings: `app.editor`, `app.notifications`, `app.sound`
    /// and `app.appearance`.
    /// The user's alone; a project config's are dropped by the merge.
    #[serde(default)]
    pub app: AppSettings,
    /// How a turn is bounded: `agent.max_iterations`. The user's alone; a
    /// project config's is dropped by the merge.
    #[serde(default)]
    pub agent: AgentSettings,
    /// Master kill-switch for all capabilities. `None` = unset (defaults to
    /// active); fold the default at read time via [`Config::capabilities_active`].
    /// `Option` so the merge can tell "explicitly re-asserted" from "omitted".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capabilities_active: Option<bool>,
    #[serde(default)]
    pub capabilities: HashMap<String, CapabilityEntry>,
    /// Per-slot active picks: `{ "io": "io-local" }`. Empty/missing entries fall back to whichever
    /// capability was registered first for that slot.
    #[serde(default)]
    pub capability_slots: HashMap<String, String>,
    /// The canonical tools switched off by name (`tools: { web_search: {
    /// enabled: false } }`), whoever would serve them: a
    /// plugin that aliases the name. Either file may switch one off; a
    /// project's file never switches one back on (the merge keeps only its
    /// `enabled: false` entries for names lulu knows). Omitted when empty.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub tools: BTreeMap<String, ToolSwitch>,
    /// Text that REPLACES lulu's built-in instruction list. Only the user's own
    /// config file sets it (a project's `instructions` is
    /// [`FromProject::project_instructions`] instead).
    #[serde(default)]
    pub instructions: Option<String>,
    /// Text that REPLACES lulu's built-in one-line definition. Only the user's
    /// own config file sets it: a project's value is ignored.
    #[serde(default)]
    pub system_prompt: Option<String>,
    /// The user's projects: each a name and the folders a session may work in,
    /// the first its primary (`docs/design/projects.md`; `agent::project` reads
    /// them). The user's alone: the folders widen what the agent may write,
    /// which is a permission, and a repository's file names no permission, so
    /// the project merge drops a project file's `projects`. Omitted from the file
    /// when there are none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub projects: Vec<ProjectConfig>,
}

/// What the project config file set that the merge keeps apart from the
/// user's own settings ([`Config::from_project`]): whether it set the model,
/// the tools it switched off, and its `instructions`. Set by the loader from
/// the project file; never read from or written to a file.
#[derive(Clone, Default)]
pub struct FromProject {
    /// A PROJECT config file sets `model` (even to the user's own value again).
    /// Lets a panel see that renaming the model's provider in the user's file
    /// alone would leave the project's `model` naming one that no longer exists.
    /// Never read from or written to a file.
    pub model_in_project_config: bool,
    /// The canonical tools (`web_search`) a PROJECT config file switched off,
    /// by `tools: { web_search: { enabled: false } }`: nobody serves such a tool in that
    /// project, no plugin's alias. Set only by
    /// the project merge, for the notice; never read from or written to a file.
    pub project_forbidden_tools: BTreeSet<String>,
    /// The `instructions` of the PROJECT config file, kept apart from
    /// [`Config::instructions`] because a repository is not the user: it adds to
    /// lulu's built-in text and never replaces it. `workspace-context` appends it
    /// to the system prompt framed as untrusted workspace content, like
    /// `AGENTS.md`. Never read from or written to a file (`serde(skip)`): the
    /// loader sets it from the project file. Public for the same reason as
    /// [`Config::held_keys`].
    pub project_instructions: Option<String>,
}

/// The reasoning effort a session starts at when the config names none for
/// its provider. `low` is a level every supported provider accepts.
pub const DEFAULT_EFFORT: &str = "low";

/// Where the default effort is kept: the section the `thinking` capability
/// used before effort became an SDK setting, so existing configs keep theirs.
const EFFORT_SECTION: &str = "thinking";

/// Whether a session starts with thinking `on` or `off` when the config names
/// none for its provider.
pub const DEFAULT_THINKING: &str = "on";

/// Where the saved thinking default is kept: beside the effort, in its own
/// section, one value per provider name.
const THINKING_SECTION: &str = "thinking-switch";

impl Config {
    /// Whether the canonical tool `name` (`web_search`) is switched off: by
    /// either file's `tools:`. Off, no capability serves it, whoever would.
    #[must_use]
    pub fn tool_switched_off(&self, name: &str) -> bool {
        self.from_project.project_forbidden_tools.contains(name)
            || self.tools.get(name).is_some_and(|switch| !switch.enabled)
    }

    /// The wire protocol of a configured provider: the entry's `protocol`, else
    /// the protocol the legacy names `anthropic` / `openai` stand for, else
    /// `None`. Loading refuses a config where this is `None` for a provider that
    /// has an entry; for a name with no entry it is only the legacy answer.
    #[must_use]
    pub fn protocol_of(&self, provider: &ProviderName) -> Option<BackendProtocol> {
        self.providers
            .get(provider)
            .and_then(|config| config.protocol)
            .or_else(|| provider.legacy_protocol())
    }

    /// The first configured provider whose protocol cannot be resolved, if any.
    #[must_use]
    pub fn unresolved_protocol(&self) -> Option<&ProviderName> {
        self.providers
            .keys()
            .find(|name| self.protocol_of(name).is_none())
    }

    /// Give every provider here whose protocol cannot be resolved the one
    /// `merged_cfg` resolves for it. A panel edits a provider the merged view got
    /// from the project file by writing a section for it into the global doc;
    /// without its `protocol` that section would not load back, and every later
    /// save of the doc would be refused.
    pub fn inherit_protocols(&mut self, merged_cfg: &Config) {
        let unresolved: Vec<ProviderName> = self
            .providers
            .keys()
            .filter(|name| self.protocol_of(name).is_none())
            .cloned()
            .collect();
        for name in unresolved {
            if let (Some(protocol), Some(section)) =
                (merged_cfg.protocol_of(&name), self.providers.get_mut(&name))
            {
                section.protocol = Some(protocol);
            }
        }
    }

    /// The providers a user can pick from: every configured name, in name
    /// order. Nothing is added: a fresh config lists none (not even
    /// `anthropic` or `openai`, which the user adds like any other), and a
    /// provider the user deleted stays deleted.
    #[must_use]
    pub fn provider_names(&self) -> Vec<ProviderName> {
        self.providers.keys().cloned().collect()
    }

    /// Add (or replace) provider `provider`'s section as this process's own, and
    /// claim its mark: a save then writes this section's `has_keyring_secret`,
    /// never one another process saved for a section of the same name (whose key
    /// would go to this section's address). See [`SessionChanges`].
    pub fn add_provider(&mut self, provider: ProviderName, section: ProviderConfig) {
        self.providers.insert(provider.clone(), section);
        self.record_claim(&provider);
        self.save_base.changed_this_session.entered.insert(provider);
    }

    /// Claim `provider`'s mark, remembering the address it has now.
    fn record_claim(&mut self, provider: &ProviderName) {
        let address = Address::of(self, provider);
        self.save_base
            .changed_this_session
            .key_marks
            .entry(provider.clone())
            .or_default()
            .insert(address);
    }

    /// This process is about to choose where `provider` points (its address or
    /// protocol): call it BEFORE the change, which records the address the
    /// provider has now. Its own `has_keyring_secret` is what a save writes for
    /// it, not the file's. See [`SessionChanges`].
    pub fn claim_key_mark(&mut self, provider: &ProviderName) {
        self.record_claim(provider);
    }

    /// `provider`'s section for editing; one that is not there yet is created, and
    /// is this process's own, as [`Config::add_provider`] makes it.
    pub fn provider_mut(&mut self, provider: &ProviderName) -> &mut ProviderConfig {
        if !self.providers.contains_key(provider) {
            self.providers
                .insert(provider.clone(), ProviderConfig::default());
            self.record_claim(provider);
        }
        self.providers.entry(provider.clone()).or_default()
    }

    /// Delete provider `provider`'s section, and remember that this process did, so
    /// a save keeps it out of the file (see [`SessionChanges`]). Removes only the
    /// section: the caller drops the key, the effort and the model.
    pub fn remove_provider(&mut self, provider: &ProviderName) -> Option<ProviderConfig> {
        let section = self.providers.remove(provider)?;
        self.save_base
            .changed_this_session
            .removed_providers
            .insert(provider.clone());
        Some(section)
    }

    /// Rename provider `old_provider` to `new_provider` everywhere this config names it: its
    /// section (with its models), the model in use when it is `old_provider`'s, the
    /// saved reasoning effort and the key this process holds. The keyring entry
    /// is not touched here (see `credentials`). Nothing changes, and `false`
    /// comes back, when `old_provider` is not configured or `new_provider` is.
    pub fn rename_provider(
        &mut self,
        old_provider: &ProviderName,
        new_provider: &ProviderName,
    ) -> bool {
        if self.providers.contains_key(new_provider) {
            return false;
        }
        let Some(mut section) = self.remove_provider(old_provider) else {
            return false;
        };
        // A legacy name resolves its protocol by the name alone: under another
        // name the section has to say it.
        section.protocol = section.protocol.or_else(|| old_provider.legacy_protocol());
        // The section moves with its mark: this process's to claim, or the file's
        // mark for another section of that name would ride along to this address.
        self.add_provider(new_provider.clone(), section);
        if let Some(key) = self.held_keys.resolved_keys.remove(old_provider) {
            self.held_keys
                .resolved_keys
                .insert(new_provider.clone(), key);
        }
        if let Some(refusal) = self.held_keys.refused_keys.remove(old_provider) {
            self.held_keys
                .refused_keys
                .insert(new_provider.clone(), refusal);
        }
        if let Some(model) = self
            .model
            .as_mut()
            .filter(|model| model.provider == *old_provider)
        {
            model.provider = new_provider.clone();
        }
        self.move_effort(old_provider, new_provider);
        self.move_thinking(old_provider, new_provider);
        true
    }

    /// The configured default profile; [`DEFAULT_PROFILE`] when the config
    /// names none or one this build does not know.
    #[must_use]
    pub fn profile(&self) -> Profile {
        self.profile
            .as_deref()
            .and_then(Profile::parse)
            .unwrap_or(DEFAULT_PROFILE)
    }

    /// Make `profile` the configured default, in its canonical spelling.
    pub fn set_profile(&mut self, profile: Profile) {
        self.profile = Some(profile.as_str().to_string());
    }

    /// The configured default reasoning effort for `provider`: one of
    /// that provider's own levels, as written (the agent validates it).
    #[must_use]
    pub fn effort(&self, provider: &ProviderName) -> String {
        self.capability_config_str(EFFORT_SECTION, provider.as_str(), DEFAULT_EFFORT)
    }

    /// Make `level` the default reasoning effort for `provider`.
    pub fn set_effort(&mut self, provider: &ProviderName, level: &str) {
        self.set_capability_config_str(EFFORT_SECTION, provider.as_str(), level);
    }

    /// Move the saved default reasoning effort of `old_provider` to `new_provider`.
    pub fn move_effort(&mut self, old_provider: &ProviderName, new_provider: &ProviderName) {
        if let Some(effort) = self
            .capability_config_value(EFFORT_SECTION, old_provider.as_str())
            .cloned()
        {
            self.set_capability_config_value(EFFORT_SECTION, new_provider.as_str(), effort);
            self.clear_effort(old_provider);
        }
    }

    /// The configured default for whether `provider`'s model thinks: `on` or
    /// `off`, as written (the agent validates it). Independent of the effort,
    /// which is kept while thinking is off.
    #[must_use]
    pub fn thinking(&self, provider: &ProviderName) -> String {
        self.capability_config_str(THINKING_SECTION, provider.as_str(), DEFAULT_THINKING)
    }

    /// Make `state` (`on` or `off`) the default for whether `provider`'s
    /// model thinks.
    pub fn set_thinking(&mut self, provider: &ProviderName, state: &str) {
        self.set_capability_config_str(THINKING_SECTION, provider.as_str(), state);
    }

    /// Move the saved thinking default of `old_provider` to `new_provider`.
    pub fn move_thinking(&mut self, old_provider: &ProviderName, new_provider: &ProviderName) {
        if let Some(state) = self
            .capability_config_value(THINKING_SECTION, old_provider.as_str())
            .cloned()
        {
            self.set_capability_config_value(THINKING_SECTION, new_provider.as_str(), state);
            self.clear_thinking(old_provider);
        }
    }

    /// Forget the thinking default `provider` had (it was deleted).
    pub fn clear_thinking(&mut self, provider: &ProviderName) {
        self.remove_capability_config(THINKING_SECTION, provider.as_str());
    }

    /// Forget the default reasoning effort `provider` had (it was deleted: one
    /// added later under the same name starts fresh).
    pub fn clear_effort(&mut self, provider: &ProviderName) {
        self.remove_capability_config(EFFORT_SECTION, provider.as_str());
    }

    pub fn capability_config_str(&self, capability: &str, key: &str, fallback: &str) -> String {
        self.capabilities
            .get(capability)
            .and_then(|entry| entry.configurations.get(key))
            .and_then(|value| value.as_str())
            .unwrap_or(fallback)
            .to_string()
    }

    pub fn set_capability_config_str(&mut self, capability: &str, key: &str, value: &str) {
        self.set_capability_config_value(capability, key, Value::String(value.to_string()));
    }

    #[must_use]
    pub fn capability_config_value(&self, capability: &str, key: &str) -> Option<&Value> {
        self.capabilities
            .get(capability)
            .and_then(|entry| entry.configurations.get(key))
    }

    pub fn set_capability_config_value(&mut self, capability: &str, key: &str, value: Value) {
        self.capabilities
            .entry(capability.to_string())
            .or_default()
            .configurations
            .insert(key.to_string(), value);
    }

    pub fn remove_capability_config(&mut self, capability: &str, key: &str) {
        if let Some(entry) = self.capabilities.get_mut(capability) {
            entry.configurations.remove(key);
        }
    }

    #[must_use]
    pub fn capabilities_active(&self) -> bool {
        self.capabilities_active.unwrap_or(true)
    }

    pub fn capability_enabled(&self, name: &str) -> bool {
        self.capabilities_active()
            && self
                .capabilities
                .get(name)
                .is_none_or(|entry| entry.enabled)
    }

    pub fn capability_slots(&self) -> &HashMap<String, String> {
        &self.capability_slots
    }

    pub fn set_capability_slot(&mut self, slot: impl Into<String>, name: impl Into<String>) {
        self.capability_slots.insert(slot.into(), name.into());
    }

    // Provider- and model-scoped config reads. Every accessor takes a typed
    // `ProviderName` or `ModelRef`. There is no string-splitting seam here any
    // more: the document already nests models under their provider, so a
    // selection is a key pair, not a name to take apart.

    /// Whether the user opted into a cleartext `http` `base_url` for a host
    /// outside loopback/private networks. See
    /// [`ProviderConfig::allow_insecure_http`](super::ProviderConfig).
    #[must_use]
    pub fn allow_insecure_http(&self, provider: &ProviderName) -> bool {
        self.providers
            .get(provider)
            .and_then(|config| config.allow_insecure_http)
            .unwrap_or(false)
    }

    pub fn provider_base_url(&self, provider: &ProviderName) -> Option<String> {
        self.providers
            .get(provider)
            .and_then(|config| config.base_url.clone())
    }

    /// The provider section's `engine`: detect it (`auto`, also when unset) or
    /// the one named (`docs/design/engines.md`).
    pub fn provider_engine(&self, provider: &ProviderName) -> model::EngineChoice {
        self.providers
            .get(provider)
            .and_then(|config| config.engine)
            .unwrap_or_default()
    }

    pub fn constrain_tools(&self, provider: &ProviderName) -> Option<bool> {
        self.providers
            .get(provider)
            .and_then(|config| config.constrain_tools)
    }

    /// The effort levels the person declared for `provider` (`effort_levels`),
    /// as written: the protocol decides which of them it names
    /// (`agent::effort_levels_for`). Empty when none are declared.
    #[must_use]
    pub fn provider_effort_levels(&self, provider: &ProviderName) -> Vec<String> {
        self.providers
            .get(provider)
            .and_then(|config| config.effort_levels.clone())
            .unwrap_or_default()
    }

    /// The provider section's `stream_watchdog`: how long to wait on a silent
    /// stream, as written (`None` when the section sets none). The resolver
    /// folds it under each model's own.
    #[must_use]
    pub fn provider_stream_watchdog(
        &self,
        provider: &ProviderName,
    ) -> Option<model::StreamWatchdog> {
        self.providers
            .get(provider)
            .and_then(|config| config.stream_watchdog)
    }

    #[must_use]
    pub fn provider_extra_body(
        &self,
        provider: &ProviderName,
    ) -> Option<serde_json::Map<String, Value>> {
        self.providers
            .get(provider)
            .and_then(|config| config.extra_body.clone())
    }

    #[must_use]
    pub fn is_active_model(&self, model: &ModelRef) -> bool {
        self.model.as_ref() == Some(model)
    }

    #[must_use]
    pub fn model_settings(&self, model: &ModelRef) -> model::ModelSettings {
        self.providers
            .get(&model.provider)
            .and_then(|config| config.models.get(&model.id))
            .cloned()
            .unwrap_or_default()
    }

    pub fn set_model_settings(&mut self, model: &ModelRef, settings: model::ModelSettings) {
        if settings.is_empty() {
            if let Some(config) = self.providers.get_mut(&model.provider) {
                config.models.remove(&model.id);
            }
        } else {
            self.provider_mut(&model.provider)
                .models
                .insert(model.id.clone(), settings);
        }
    }
}

/// `Debug` for `Config` is hand-written (not derived) so provider
/// credentials are redacted. The derived impl would print the held keys
/// verbatim, and `Config` lands in `tracing` events and panic
/// messages where that would leak secrets.
impl std::fmt::Debug for Config {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        redacted_debug::fmt_config(self, formatter)
    }
}

/// lulu's default sampling temperature for its agentic coding loop, applied by
/// the resolver when a model has no per-`provider:model` `temperature` override.
/// A model's own default (~0.7–0.8, tuned for chat) is too hot for reliable
/// tool-calling on weak local models; 0.2 is near-greedy without the exact-0
/// loop cliff some quantized models hit. Every OTHER sampling field stays unset
/// (`None` = don't send) — this is the one value lulu injects.
pub const AGENT_DEFAULT_TEMPERATURE: f64 = 0.2;

#[cfg(test)]
mod key_variable_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod unsaved_tests;
