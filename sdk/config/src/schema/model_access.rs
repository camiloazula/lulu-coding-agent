use model::{ModelRef, ProviderName};

use super::Config;

/// Every fixed environment variable a credential may sit in. The single list
/// the shell tool scrubs from a child's environment, so a model-run `env`
/// cannot read the provider or search plugin keys back. Extend it when a new
/// key-bearing variable is introduced.
///
/// The variables the legacy provider names fall back to (see
/// [`api_key_env_var`]) and the variables the search plugins read their key
/// from (lulu reads none of them, but a person who exports one for a plugin
/// must not have the model read it back through `env`). The variable a provider's
/// `api_key_env` names is user data and not in this list: the shell tool
/// scrubs [`Config::secret_env_vars`], which adds those.
pub const SECRET_ENV_VARS: &[&str] = &[
    "ANTHROPIC_API_KEY",
    "OPENAI_API_KEY",
    "EXA_API_KEY",
    "TAVILY_API_KEY",
    "BRAVE_API_KEY",
];

/// Whether `name` is a plausible environment variable name: ASCII letters,
/// digits and `_`, not starting with a digit. What a name that holds a pasted
/// secret is not, so a message may echo a name that passes and must not echo
/// one that fails.
#[must_use]
pub fn is_variable_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic() || first == '_')
        && chars.all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
}

/// Whether `name` is usable as an `api_key_env`: ASCII letters, digits and `_`,
/// not starting with a digit (a name made of escape bytes must never reach a
/// terminal), and not a variable a process needs to run (`PATH`, `HOME`, `SHELL`, `USER`, `LOGNAME`, `TMPDIR`, `PWD`, `TERM`, `LANG`, `LC_*`, ...):
/// naming one would send its value (`$PATH`) as a bearer token and strip it from
/// the shell tool's environment.
#[must_use]
pub fn is_key_variable_name(name: &str) -> bool {
    is_variable_name(name) && !is_system_variable(name)
}

/// Whether `name` is a variable every process relies on, compared without
/// regard to case: `PATH`, `HOME`, `SHELL`, `USER`, `LOGNAME`, `TMPDIR`, `PWD`,
/// `OLDPWD`, `TERM`, `LANG`, `IFS`, `SSH_AUTH_SOCK`, and the `LC_*`, `LD_*` and
/// `DYLD_*` families. Never a key variable.
fn is_system_variable(name: &str) -> bool {
    const EXACT: &[&str] = &[
        "PATH",
        "HOME",
        "SHELL",
        "USER",
        "LOGNAME",
        "TMPDIR",
        "PWD",
        "OLDPWD",
        "TERM",
        "LANG",
        "IFS",
        "SSH_AUTH_SOCK",
    ];
    let upper = name.to_ascii_uppercase();
    EXACT.contains(&upper.as_str())
        || ["LC_", "LD_", "DYLD_"]
            .iter()
            .any(|prefix| upper.starts_with(prefix))
}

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
    ) -> Option<serde_json::Map<String, serde_json::Value>> {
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
