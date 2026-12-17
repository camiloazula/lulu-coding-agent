use model::{BackendProtocol, ModelRef, ProviderName};
use secrecy::SecretString;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::PathBuf;

mod access;
mod agent;
mod app;
mod changed;
mod guides;
mod key_for_route;
mod key_store;
mod logger;
mod model_access;
mod model_ref_compat;
mod profile;
mod provider;
mod redacted_debug;
mod telemetry;
mod telemetry_compat;
mod ui;
mod withheld_key;

pub use access::{DEFAULT_EFFORT, DEFAULT_THINKING};
pub use agent::AgentSettings;
pub use app::{AppSettings, AppearanceSettings, ColourSettings, ThemePreset};
pub use changed::{Address, SessionChanges, Settlement};
pub use guides::{switched_off, GuideScope};
pub use key_store::{KeyStore, KeysInForce};
pub use logger::LoggerSettings;
pub use model_access::{api_key_env_var, is_key_variable_name, is_variable_name, SECRET_ENV_VARS};
pub use profile::{Profile, DEFAULT_PROFILE};
pub use provider::ProviderConfig;
pub use redacted_debug::is_secret_key;
pub use telemetry::TelemetrySettings;
pub use ui::{DiffPalette, ThemeChoice, UiSettings};
pub use withheld_key::{ProjectKeyVariable, WithheldKey};

use model_ref_compat::de_model_ref;
use telemetry_compat::de_telemetry_compat;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CapabilityEntry {
    #[serde(default = "bool_true")]
    pub enabled: bool,
    #[serde(default)]
    pub configurations: HashMap<String, serde_json::Value>,
}

fn bool_true() -> bool {
    true
}

/// A canonical tool switched on or off by its name, under `tools:`
/// (`tools: { web_search: { enabled: false } }`): off, the tool is served by
/// nobody, not even a plugin that aliases the name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolSwitch {
    #[serde(default = "bool_true")]
    pub enabled: bool,
}

impl Default for CapabilityEntry {
    fn default() -> Self {
        Self {
            enabled: true,
            configurations: HashMap::new(),
        }
    }
}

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
    /// The provider keys this process holds: hydrated from the OS keyring at
    /// boot ([`crate::credentials::hydrate_keys`]), handed over by an embedding
    /// host. NEVER serialized (`serde(skip)` is the guarantee no write path can
    /// emit a key), never printed by `Debug` (names only). Read through
    /// [`Config::api_key`]; change through [`Config::set_resolved_key`] or
    /// [`crate::credentials::set_provider_key`]. Public only because a struct
    /// with a private field cannot be built with `..Default::default()` by
    /// another crate, which every client and test does.
    #[serde(skip)]
    pub resolved_keys: BTreeMap<ProviderName, SecretString>,
    /// The providers whose saved key was found in the keyring and NOT used: it
    /// was entered for another address, or is not in the format lulu writes
    /// (see [`crate::credentials::KeyRefusal`]). Set by hydration, cleared when a
    /// key is held for the provider again. Never saved. Public for the same reason
    /// as `resolved_keys`.
    #[serde(skip)]
    pub refused_keys: BTreeMap<ProviderName, crate::credentials::KeyRefusal>,
    /// Whether the OS keyring could not be asked when keys were fetched (none
    /// on this machine, not running, locked without a prompt), as far as this
    /// process has found out; sticky across a reload. Not saved: it describes
    /// this process. Frontends say so beside a missing key. Public only because
    /// a struct with a private field cannot be built with `..Default::default()`
    /// by another crate; read it through [`Config::keyring_unavailable`].
    #[serde(skip)]
    pub keyring_unavailable: bool,
    /// The OS keyring service this process keeps provider keys in, when it
    /// uses one (`/status` shows it: every home has its own, and the
    /// entries of a deleted sandbox can be found by it). Not saved.
    #[serde(skip)]
    pub keyring_service: Option<String>,
    /// Where this process keeps provider keys, as boot stamped it: not always
    /// the saved `key_store` (`LULU_KEYRING` wins for a run, and a change of the
    /// setting applies at the next start). `None` for a config no boot has seen.
    /// Not saved; carried across a reload; read it through
    /// [`Config::keys_in_force`].
    #[serde(skip)]
    pub keys_in_force: Option<KeysInForce>,
    /// What this process changed since this document was last read from the file
    /// or saved to it, that a save must not lose to another process's write of it: see
    /// [`SessionChanges`]. Not saved.
    /// Public for the same reason as `resolved_keys`.
    #[serde(skip)]
    pub changed_this_session: SessionChanges,
    /// The names of the providers the file had when this document was last
    /// read from it or saved to it, `None` for a document that was not (built in
    /// code): the base a save merges three ways against. A provider this
    /// document holds, the file lacks now, and this process did not change was
    /// deleted by another process, and the save keeps it out
    /// ([`crate::save_config_to_path`]); one that is not here was added by this
    /// process, and stays. Not saved. Public for the same reason as
    /// `resolved_keys`.
    #[serde(skip)]
    pub providers_in_file: Option<BTreeSet<ProviderName>>,
    /// The providers the last save kept out of the file because another process
    /// had deleted them, which this document still holds (until it is reloaded):
    /// one of them that the file has again (created anew elsewhere) is the
    /// file's, whole, at the next save, never this document's old section. Not
    /// saved. Public for the same reason as `resolved_keys`.
    #[serde(skip)]
    pub providers_deleted_elsewhere: BTreeSet<ProviderName>,
    /// A PROJECT config file sets `model` (even to the user's own value again).
    /// Lets a panel see that renaming the model's provider in the user's file
    /// alone would leave the project's `model` naming one that no longer exists.
    /// Never read from or written to a file.
    #[serde(skip)]
    pub model_in_project_config: bool,
    /// The canonical tools (`web_search`) a PROJECT config file switched off,
    /// by `tools: { web_search: { enabled: false } }`: nobody serves such a tool in that
    /// project, no plugin's alias. Set only by
    /// the project merge, for the notice; never read from or written to a file.
    #[serde(skip)]
    pub project_forbidden_tools: BTreeSet<String>,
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
    /// [`Config::project_instructions`] instead).
    #[serde(default)]
    pub instructions: Option<String>,
    /// Text that REPLACES lulu's built-in one-line definition. Only the user's
    /// own config file sets it: a project's value is ignored.
    #[serde(default)]
    pub system_prompt: Option<String>,
    /// The `instructions` of the PROJECT config file, kept apart from
    /// [`Config::instructions`] because a repository is not the user: it adds to
    /// lulu's built-in text and never replaces it. `workspace-context` appends it
    /// to the system prompt framed as untrusted workspace content, like
    /// `AGENTS.md`. Never read from or written to a file (`serde(skip)`): the
    /// loader sets it from the project file. Public for the same reason as
    /// `resolved_keys`.
    #[serde(skip)]
    pub project_instructions: Option<String>,
    /// The user's projects: each a name and the folders a session may work in,
    /// the first its primary (`docs/design/projects.md`; `agent::project` reads
    /// them). The user's alone: the folders widen what the agent may write,
    /// which is a permission, and a repository's file names no permission, so
    /// the project merge drops a project file's `projects`. Omitted from the file
    /// when there are none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub projects: Vec<ProjectConfig>,
}

/// One project of [`Config::projects`]: what the user calls it and its folders,
/// absolute, the first the primary. Kept as written: `agent::project` decides
/// which entries it can use and says why it skips the others.
///
/// A missing or null `name` or `folders` reads as empty, never as an error: one
/// half-written entry must not make the whole file unreadable (the loader would
/// then run on the defaults, without the user's providers). The entry is skipped,
/// and said so, instead.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectConfig {
    #[serde(default, deserialize_with = "null_is_default")]
    pub name: String,
    #[serde(default, deserialize_with = "null_is_default")]
    pub folders: Vec<PathBuf>,
    /// Whose guide files (`AGENTS.md`, `CLAUDE.md`) the session names and
    /// requires read: the primary's alone when unset, or every folder's
    /// (`guides: all`). Read it with [`ProjectConfig::guide_scope`]. Part of
    /// the user's record like the folders: a repository's file cannot set it
    /// (the project merge drops `projects` whole), and a save keeps it.
    #[serde(
        default,
        deserialize_with = "guides::lenient_scope",
        skip_serializing_if = "Option::is_none"
    )]
    pub guides: Option<GuideScope>,
}

impl ProjectConfig {
    /// The scope of the guide files the project's sessions name and require
    /// read: [`GuideScope::Primary`] unless `guides` says otherwise.
    #[must_use]
    pub fn guide_scope(&self) -> GuideScope {
        self.guides.unwrap_or_default()
    }
}

/// A value that may be written as `null` (`folders:` with nothing after it):
/// the type's default then.
fn null_is_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Default + Deserialize<'de>,
{
    Option::<T>::deserialize(deserializer).map(Option::unwrap_or_default)
}

impl Config {
    /// Whether the canonical tool `name` (`web_search`) is switched off: by
    /// either file's `tools:`. Off, no capability serves it, whoever would.
    #[must_use]
    pub fn tool_switched_off(&self, name: &str) -> bool {
        self.project_forbidden_tools.contains(name)
            || self.tools.get(name).is_some_and(|switch| !switch.enabled)
    }

    /// Hold `key` as this provider's key for this process, or forget it with
    /// `None`. Touches no keyring and no file.
    pub fn set_resolved_key(&mut self, provider: &ProviderName, key: Option<SecretString>) {
        match key {
            Some(key) => {
                self.refused_keys.remove(provider);
                self.resolved_keys.insert(provider.clone(), key);
            }
            None => {
                self.resolved_keys.remove(provider);
            }
        }
    }

    /// Whether the OS keyring is known not to answer; `false` until a read
    /// fails, a refused write says so, or the selected model needs a key and a
    /// probe finds no keyring.
    #[must_use]
    pub fn keyring_unavailable(&self) -> bool {
        self.keyring_unavailable
    }

    /// Record the keyring probe ([`crate::credentials::hydrate_keys`] does).
    pub fn set_keyring_unavailable(&mut self, unavailable: bool) {
        self.keyring_unavailable = unavailable;
    }

    /// Keep the keys `old_cfg` holds that this config holds none for: a config just
    /// re-read from disk has fetched what the keyring gave, and must not lose a
    /// key the process already had (set this session, handed over by a host, or
    /// one the keyring cannot give right now).
    pub fn carry_keys_from(&mut self, old_cfg: &Config) {
        self.carry_keys_where(old_cfg, |_| true);
    }

    /// [`Config::carry_keys_from`] for the keys of the providers `keep` accepts.
    /// The merged config keeps only the names the NEW user-global config still
    /// has a key source for (`new_global.has_key_source`): a provider the user
    /// deleted from their own file mid-session, which a project file now defines
    /// with an address of its own, must not inherit the session's key for the
    /// old one.
    ///
    /// A key is carried only while the provider has the address it had in `old_cfg`
    /// (another process may have re-pointed it in the file): a key held for one
    /// address is not carried to another, and a provider either document does not
    /// know has no address to compare, so nothing is carried for it (a section
    /// deleted and added again, at whatever address, is not the one the key was
    /// entered for).
    pub fn carry_keys_where(&mut self, old_cfg: &Config, keep: impl Fn(&ProviderName) -> bool) {
        self.keyring_unavailable |= old_cfg.keyring_unavailable;
        // Where this process keeps keys is the boot's fact, not the file's.
        if old_cfg.keys_in_force.is_some() {
            self.keys_in_force = old_cfg.keys_in_force;
        }
        if self.keyring_service.is_none() {
            self.keyring_service.clone_from(&old_cfg.keyring_service);
        }
        for (name, key) in &old_cfg.resolved_keys {
            let same_address = matches!(
                (
                    crate::credentials::key_address(old_cfg, name),
                    crate::credentials::key_address(self, name),
                ),
                (Some(was), Some(is)) if crate::credentials::same_key_address(&was, &is)
            );
            if keep(name) && same_address && !self.resolved_keys.contains_key(name) {
                self.resolved_keys.insert(
                    name.clone(),
                    SecretString::from(secrecy::ExposeSecret::expose_secret(key).to_string()),
                );
            }
        }
    }

    /// The names of the providers this process holds a key for.
    pub fn resolved_key_names(&self) -> impl Iterator<Item = &ProviderName> {
        self.resolved_keys.keys()
    }

    /// Record a key change in this config: hold `key` (or forget it) and keep
    /// `has_keyring_secret` in step. The keyring is written by
    /// [`crate::credentials::set_provider_key`], which calls this.
    pub fn apply_key_change(&mut self, provider: &ProviderName, key: Option<SecretString>) {
        let present = key.is_some();
        self.set_resolved_key(provider, key);
        let section = self.providers.entry(provider.clone()).or_default();
        section.has_keyring_secret = present;
        self.record_claim(provider);
        self.changed_this_session.entered.insert(provider.clone());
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
        self.changed_this_session.entered.insert(provider);
    }

    /// Claim `provider`'s mark, remembering the address it has now.
    fn record_claim(&mut self, provider: &ProviderName) {
        let address = Address::of(self, provider);
        self.changed_this_session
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
        self.changed_this_session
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
        if let Some(key) = self.resolved_keys.remove(old_provider) {
            self.resolved_keys.insert(new_provider.clone(), key);
        }
        if let Some(refusal) = self.refused_keys.remove(old_provider) {
            self.refused_keys.insert(new_provider.clone(), refusal);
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
