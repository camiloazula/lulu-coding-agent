use model::{ModelRef, ProviderName};
use secrecy::{ExposeSecret, SecretString};

use super::Config;

/// Every environment variable lulu reads a credential from. The single list
/// the shell tool scrubs from a child's environment, so a model-run `env`
/// cannot read the provider or search keys back. Extend it when a new
/// key-bearing variable is introduced.
///
/// Static on purpose: a provider with any other name reads no environment
/// variable (see [`api_key_env_var`]), so a custom provider adds nothing here.
pub const SECRET_ENV_VARS: &[&str] = &[
    "ANTHROPIC_API_KEY",
    "OPENAI_API_KEY",
    "EXA_API_KEY",
    "TAVILY_API_KEY",
];

/// The environment variable a provider's API key falls back to when the config
/// carries none: `ANTHROPIC_API_KEY` for the provider named `anthropic`,
/// `OPENAI_API_KEY` for the one named `openai`, and none for every other name.
/// A key from the environment must never reach another provider's endpoint
/// (an `OpenAI` key sent to a `Groq` base URL), so the fallback is by NAME, not
/// by protocol.
#[must_use]
pub fn api_key_env_var(provider: &ProviderName) -> Option<&'static str> {
    match provider.legacy_protocol() {
        Some(model::BackendProtocol::Anthropic) => Some("ANTHROPIC_API_KEY"),
        Some(model::BackendProtocol::OpenAi) => Some("OPENAI_API_KEY"),
        None => None,
    }
}

/// Provider- and model-scoped config reads.
///
/// Every accessor takes a typed [`ProviderName`] or [`ModelRef`]. There is no
/// string-splitting seam here any more: the document already nests models under
/// their provider, so a selection is a key pair, not a name to take apart.
impl Config {
    /// The provider's key: the one this process holds (hydrated from the OS
    /// keyring, or handed over by a host), else the environment variable for
    /// the two legacy names; none when a project config moved where the
    /// provider sends it (see [`WithheldKey`](super::WithheldKey)).
    pub fn api_key(&self, provider: &ProviderName) -> Option<SecretString> {
        if self.key_withheld(provider).is_some() {
            return None;
        }
        self.key_source(provider)
    }

    /// The key `provider` would use if no project config had withheld it: held,
    /// else the environment variable its name and protocol read. The one place
    /// that knows where a key can come from (with [`Config::has_key_source`]);
    /// [`Config::api_key`] and the notice of a withheld key both ask it.
    pub(crate) fn key_source(&self, provider: &ProviderName) -> Option<SecretString> {
        if let Some(key) = self
            .resolved_keys
            .get(provider)
            .filter(|key| !key.expose_secret().is_empty())
        {
            return Some(SecretString::from(key.expose_secret().to_string()));
        }
        self.env_key_var(provider)
            .and_then(|var| std::env::var(var).ok())
            .filter(|key| !key.is_empty())
            .map(SecretString::from)
    }

    /// Whether `provider` has any way to come by a key in this config: a
    /// section of its own (a key may be kept for it in the OS keyring) or an
    /// environment variable of its name. A name with neither has no key to
    /// leak, whatever a project file does to it.
    #[must_use]
    pub fn has_key_source(&self, provider: &ProviderName) -> bool {
        self.providers.contains_key(provider) || api_key_env_var(provider).is_some()
    }

    /// The environment variable `provider`'s key falls back to: the legacy
    /// name's variable AND only while the provider still speaks that name's
    /// protocol. A provider named `openai` that was pointed at an
    /// Anthropic-compatible endpoint must not send `OPENAI_API_KEY` there.
    #[must_use]
    pub fn env_key_var(&self, provider: &ProviderName) -> Option<&'static str> {
        api_key_env_var(provider)
            .filter(|_| self.protocol_of(provider) == provider.legacy_protocol())
    }

    /// What to tell someone whose OS keyring is unavailable, for `provider`:
    /// the environment is the only place its key can come from, and only the
    /// providers named `anthropic` and `openai` (while they keep their own
    /// protocol) read a variable, so a key from the environment never reaches
    /// another provider's endpoint.
    #[must_use]
    pub fn keyring_unavailable_note(&self, provider: &ProviderName) -> String {
        match self.env_key_var(provider) {
            Some(var) => {
                format!("No OS keyring on this machine. Set {var} in the environment instead.")
            }
            None => format!(
                "No OS keyring on this machine, and only the providers named `anthropic` and \
                 `openai` read an environment variable (ANTHROPIC_API_KEY, OPENAI_API_KEY): \
                 {provider} has no key source."
            ),
        }
    }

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

    #[must_use]
    pub fn provider_extra_body(
        &self,
        provider: &ProviderName,
    ) -> Option<serde_json::Map<String, serde_json::Value>> {
        self.providers
            .get(provider)
            .and_then(|config| config.extra_body.clone())
    }

    #[must_use]
    pub fn is_active_model(&self, reference: &ModelRef) -> bool {
        self.model.as_ref() == Some(reference)
    }

    #[must_use]
    pub fn model_settings(&self, reference: &ModelRef) -> model::ModelSettings {
        self.providers
            .get(&reference.provider)
            .and_then(|config| config.models.get(&reference.id))
            .cloned()
            .unwrap_or_default()
    }

    pub fn set_model_settings(&mut self, reference: &ModelRef, settings: model::ModelSettings) {
        if settings.is_empty() {
            if let Some(config) = self.providers.get_mut(&reference.provider) {
                config.models.remove(&reference.id);
            }
        } else {
            self.providers
                .entry(reference.provider.clone())
                .or_default()
                .models
                .insert(reference.id.clone(), settings);
        }
    }
}
