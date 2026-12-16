//! Code-first assembly: an agent described in code, with no config file and
//! no storage location unless the caller names one.
//!
//! ```no_run
//! use agent::{Agent, Capability, CapabilityContext, StorageDirs, Tool, ToolDef, ToolFault};
//! # fn io() -> std::sync::Arc<dyn Capability> { unimplemented!() }
//!
//! # fn build(storage: &std::path::Path) -> Result<(), agent::BundleBuildError> {
//! let my_tool = Tool::<CapabilityContext>::from_def(
//!     ToolDef::new("ping", "Answer pong.", serde_json::json!({"type": "object"})),
//!     |_ctx, _args| async { Ok::<_, ToolFault>("pong".to_string()) },
//! )
//! .read_only();
//! let bundle = Agent::builder()
//!     .model("openai:local-model".parse().expect("a model reference"))
//!     .capability_arc(io())
//!     .tool(my_tool)
//!     .storage(StorageDirs::at(storage))
//!     .build()?;
//! # let _ = bundle;
//! # Ok(())
//! # }
//! ```

use std::path::PathBuf;
use std::sync::Arc;

use capabilities_core::{Capability, CapabilityContext, Registry};
use config::credentials::CredentialStore;
use config::credentials::SecretString;
use config::{schema::ProviderConfig, Config, StorageDirs};
use model::{Model, ModelRef, ProviderName, Tool};

use crate::{build_bundle, AgentBundle, BundleBuildError, BundleOptions};

/// Builds an [`AgentBundle`] from code: [`crate::Agent::builder`] starts one.
///
/// Nothing is read from or written to `~/.lulu` unless the caller asks:
///
/// - the configuration is [`Config::default`] until [`Self::config`] or
///   [`Self::lulu_defaults`] gives another;
/// - there is no storage until [`Self::storage`] (or [`Self::lulu_defaults`])
///   names one, so a memory capability that follows the agent stores nothing;
/// - the capabilities are exactly those added, in the order added (that
///   order is their hook order and decides a slot's default pick).
///
/// Drive the result directly (its [`AgentBundle::runner`], as
/// `examples/http-host` does) or put it behind the op queue with
/// [`crate::Agent::new`].
#[derive(Default)]
#[must_use]
pub struct AgentBuilder {
    config: Option<Config>,
    model: Option<ModelRef>,
    model_impl: Option<Arc<dyn Model>>,
    registry: Option<Arc<Registry>>,
    capabilities: Vec<Arc<dyn Capability>>,
    tools: Vec<Tool<CapabilityContext>>,
    storage: Option<StorageDirs>,
    credentials: Option<Arc<dyn CredentialStore>>,
    secret_store: Option<Arc<dyn CredentialStore>>,
    keys: Vec<(ProviderName, SecretString)>,
}

impl AgentBuilder {
    /// An empty builder: default config, no model, no capabilities, no
    /// storage.
    pub fn new() -> Self {
        Self::default()
    }

    /// Lulu's defaults: the configuration from the Lulu home's `config.yaml`
    /// (`~/.lulu`, or the home a client chose) merged with the project's
    /// `.lulu/config.yaml`, and storage in that home.
    /// Later calls to [`Self::config`] or [`Self::storage`] replace either.
    pub fn lulu_defaults(mut self) -> Self {
        self.config = Some(config::load_config());
        self.storage = Some(StorageDirs::lulu_home());
        self
    }

    /// Use `cfg` as the whole configuration, replacing what earlier calls
    /// set (including [`Self::provider`]).
    pub fn config(mut self, cfg: Config) -> Self {
        self.config = Some(cfg);
        self
    }

    /// Set one provider's settings (endpoint, key, per-model settings) in
    /// the configuration.
    ///
    /// `provider` is the name the model is selected by (`Groq:llama`); any
    /// number of providers coexist. `settings.protocol` says which wire
    /// protocol it speaks (`openai-compatible` or `anthropic-compatible`); only
    /// the names `anthropic` and `openai` may leave it unset (they mean their
    /// namesake protocol), and [`Self::build`] refuses a provider with none.
    pub fn provider(mut self, provider: ProviderName, settings: ProviderConfig) -> Self {
        self.config
            .get_or_insert_with(Config::default)
            .providers
            .insert(provider, settings);
        self
    }

    /// Hand a provider its API key directly, without any store: a host that
    /// keeps its keys itself (a secrets manager, an environment) passes them
    /// here, and they are never written anywhere. `provider` is the name given
    /// to [`Self::provider`] (or one of the legacy names).
    ///
    /// The key goes wherever the provider's config says. A host that also
    /// loads a project's `.lulu/config.yaml` (the config loaders do) lets that
    /// file define a provider the global config lacks: a name it adds with a
    /// `base_url` of its own receives a key the host holds for that name. Only
    /// a provider the global config already has (or a legacy name) is protected
    /// from a project that moves it (its key is withheld). Hand over keys for
    /// names you configured yourself, or load no project file.
    pub fn provider_key(mut self, provider: ProviderName, key: SecretString) -> Self {
        self.keys.push((provider, key));
        self
    }

    /// Where the keys of the providers marked `has_keyring_secret` are fetched
    /// from. The default fetches none: the builder picks no location, so a
    /// client that wants the OS keyring says so (`KeyringStore`), and a host
    /// passes keys with [`Self::provider_key`].
    pub fn credentials(mut self, store: Arc<dyn CredentialStore>) -> Self {
        self.credentials = Some(store);
        self
    }

    /// Where the capabilities read the secrets they are owed: an MCP
    /// server's key (`mcp:<server>:<variable>`), read as the server spawns.
    /// The default gives them none, so every such secret is missing.
    pub fn secret_store(mut self, store: Arc<dyn CredentialStore>) -> Self {
        self.secret_store = Some(store);
        self
    }

    /// The model to run, resolved against the configured providers. Replaces
    /// a [`Self::own_model`].
    pub fn model(mut self, model: ModelRef) -> Self {
        self.model = Some(model);
        self.model_impl = None;
        self
    }

    /// Run this model as is, instead of resolving a selection: a model the
    /// caller implements. Replaces a [`Self::model`].
    pub fn own_model(mut self, model: Arc<dyn Model>) -> Self {
        self.model_impl = Some(model);
        self.model = None;
        self
    }

    /// Load `capability`, after the ones already added.
    pub fn capability(self, capability: impl Capability + 'static) -> Self {
        self.capability_arc(Arc::new(capability))
    }

    /// Load a capability the caller keeps a handle to, after the ones
    /// already added.
    pub fn capability_arc(mut self, capability: Arc<dyn Capability>) -> Self {
        self.capabilities.push(capability);
        self
    }

    /// Discover capabilities from `registry` (a client's full set, whose
    /// config toggles and slot picks apply). Capabilities added with
    /// [`Self::capability`] are registered into it after its own.
    pub fn registry(mut self, registry: Arc<Registry>) -> Self {
        self.registry = Some(registry);
        self
    }

    /// Attach one of the caller's own tools, beside the capabilities' tools.
    /// Its name must not clash with another tool's.
    pub fn tool(mut self, tool: Tool<CapabilityContext>) -> Self {
        self.tools.push(tool);
        self
    }

    /// Keep what the agent stores outside the workspace under `storage`.
    pub fn storage(mut self, storage: StorageDirs) -> Self {
        self.storage = Some(storage);
        self
    }

    /// Keep what the agent stores outside the workspace under `root`
    /// (shorthand for [`Self::storage`] with [`StorageDirs::at`]).
    pub fn storage_dir(self, root: impl Into<PathBuf>) -> Self {
        self.storage(StorageDirs::at(root))
    }

    /// Assemble the agent. Capability factories and `configure` run here, so
    /// call it off the async workers (for example in `spawn_blocking`).
    ///
    /// # Errors
    ///
    /// When two tools share a name, a tool's metadata is invalid, two
    /// capabilities contribute the same singleton resource, or a provider the
    /// configuration declares has no resolvable `protocol`.
    pub fn build(self) -> Result<AgentBundle, BundleBuildError> {
        let mut config = self.config.unwrap_or_default();
        for (provider, key) in self.keys {
            config.set_resolved_key(&provider, Some(key));
        }
        if let Some(name) = config.unresolved_protocol() {
            return Err(BundleBuildError::UnresolvedProvider {
                name: name.to_string(),
            });
        }
        let registry = self.registry.unwrap_or_default();
        for capability in self.capabilities {
            registry.register(move |_| capability.clone());
        }
        build_bundle(BundleOptions {
            model: self.model,
            model_impl: self.model_impl,
            config: Some(config),
            storage: self.storage,
            tools: self.tools,
            registry: Some(registry),
            existing_capabilities: None,
            credentials: self.credentials,
            secret_store: self.secret_store,
        })
    }
}

#[cfg(test)]
mod tests;
