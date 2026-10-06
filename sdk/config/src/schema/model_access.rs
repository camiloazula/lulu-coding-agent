use model::{BackendProtocol, ModelRef};
use secrecy::{ExposeSecret, SecretString};

use super::Config;

/// Every environment variable lulu reads a credential from. The single list
/// the shell tool scrubs from a child's environment, so a model-run `env`
/// cannot read the provider or search keys back. Extend it when a new
/// key-bearing variable is introduced.
pub const SECRET_ENV_VARS: &[&str] = &[
    "ANTHROPIC_API_KEY",
    "OPENAI_API_KEY",
    "EXA_API_KEY",
    "TAVILY_API_KEY",
];

/// The environment variable a provider's API key falls back to when the
/// config carries none.
#[must_use]
pub fn api_key_env_var(provider: BackendProtocol) -> &'static str {
    match provider {
        BackendProtocol::Anthropic => "ANTHROPIC_API_KEY",
        BackendProtocol::OpenAi => "OPENAI_API_KEY",
    }
}

/// Provider- and model-scoped config reads.
///
/// Every accessor takes a typed [`BackendProtocol`] or [`ModelRef`]. There is no
/// string-splitting seam here any more: the document already nests models under
/// their provider, so a selection is a key pair, not a name to take apart.
impl Config {
    pub fn api_key(&self, provider: BackendProtocol) -> Option<SecretString> {
        if let Some(key) = self
            .providers
            .get(&provider)
            .and_then(|config| config.api_key.clone())
            .filter(|key| !key.expose_secret().is_empty())
        {
            return Some(key);
        }
        std::env::var(api_key_env_var(provider))
            .ok()
            .filter(|key| !key.is_empty())
            .map(SecretString::from)
    }

    /// Whether the user opted into a cleartext `http` `base_url` for a host
    /// outside loopback/private networks. See
    /// [`ProviderConfig::allow_insecure_http`](super::ProviderConfig).
    #[must_use]
    pub fn allow_insecure_http(&self, provider: BackendProtocol) -> bool {
        self.providers
            .get(&provider)
            .and_then(|config| config.allow_insecure_http)
            .unwrap_or(false)
    }

    pub fn provider_base_url(&self, provider: BackendProtocol) -> Option<String> {
        self.providers
            .get(&provider)
            .and_then(|config| config.base_url.clone())
    }

    /// The provider section's `engine`: detect it (`auto`, also when unset) or
    /// the one named (`docs/design/engines.md`).
    pub fn provider_engine(&self, provider: BackendProtocol) -> model::EngineChoice {
        self.providers
            .get(&provider)
            .and_then(|config| config.engine)
            .unwrap_or_default()
    }

    pub fn constrain_tools(&self, provider: BackendProtocol) -> Option<bool> {
        self.providers
            .get(&provider)
            .and_then(|config| config.constrain_tools)
    }

    #[must_use]
    pub fn provider_extra_body(
        &self,
        provider: BackendProtocol,
    ) -> Option<serde_json::Map<String, serde_json::Value>> {
        self.providers
            .get(&provider)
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
                .entry(reference.provider)
                .or_default()
                .models
                .insert(reference.id.clone(), settings);
        }
    }
}
