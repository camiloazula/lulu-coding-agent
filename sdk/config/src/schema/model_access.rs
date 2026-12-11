use model::{ModelRef, ProviderName};
use secrecy::{ExposeSecret, SecretString};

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
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub fn is_variable_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic() || first == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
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
    /// The provider's key: see [`Config::key_source`]; none when a project
    /// config moved where the provider sends it (see
    /// [`WithheldKey`](super::WithheldKey)).
    pub fn api_key(&self, provider: &ProviderName) -> Option<SecretString> {
        if self.key_withheld(provider).is_some() {
            return None;
        }
        self.key_source(provider)
    }

    /// The key `provider` would use if no project config had withheld it: the
    /// variable its `api_key_env` names when that is set and not empty (it wins
    /// over the keyring), else the held key (the keyring's, a host's or one
    /// typed this session), else the environment variable its name and protocol
    /// read. The one place that knows where a key can come from (with
    /// [`Config::has_key_source`]); [`Config::api_key`] and the notice of a
    /// withheld key both ask it.
    pub(crate) fn key_source(&self, provider: &ProviderName) -> Option<SecretString> {
        self.key_source_in(provider, &|var| std::env::var(var).ok())
    }

    /// [`Config::key_source`] reading variables through `env` (tests give it a
    /// map instead of the process's environment).
    pub(crate) fn key_source_in(
        &self,
        provider: &ProviderName,
        env: &dyn Fn(&str) -> Option<String>,
    ) -> Option<SecretString> {
        if let Some(key) = self
            .key_variable(provider)
            .and_then(|var| read_env(env, var))
        {
            return Some(key);
        }
        if let Some(key) = self
            .resolved_keys
            .get(provider)
            .filter(|key| !key.expose_secret().is_empty())
        {
            return Some(SecretString::from(key.expose_secret().to_string()));
        }
        self.env_key_var(provider)
            .and_then(|var| read_env(env, var))
    }

    /// The environment variable `provider`'s `api_key_env` names, when it is a
    /// valid name ([`is_key_variable_name`]; an invalid one is ignored, see
    /// [`Config::invalid_key_variables`]). Only the user-global file's value is
    /// ever in the section: a project's is kept apart
    /// (`ProviderConfig::project_api_key_env`) and never read here.
    #[must_use]
    pub fn key_variable(&self, provider: &ProviderName) -> Option<&str> {
        self.providers
            .get(provider)?
            .api_key_env
            .as_deref()
            .filter(|name| is_key_variable_name(name))
    }

    /// The variable `provider`'s key comes from right now: its `api_key_env`,
    /// when that is a valid name, the variable is set and not empty, and no
    /// project config withheld the key. What `/status` and `/provider` say
    /// (`from $NAME`, never the value).
    #[must_use]
    pub fn key_from_variable(&self, provider: &ProviderName) -> Option<&str> {
        self.key_from_variable_in(provider, &|var| std::env::var(var).ok())
    }

    /// [`Config::key_from_variable`] reading variables through `env`.
    #[must_use]
    pub fn key_from_variable_in(
        &self,
        provider: &ProviderName,
        env: &dyn Fn(&str) -> Option<String>,
    ) -> Option<&str> {
        if self.key_withheld(provider).is_some() {
            return None;
        }
        self.key_variable(provider)
            .filter(|var| read_env(env, var).is_some())
    }

    /// The providers whose `api_key_env` is not a valid variable name: it is
    /// ignored, and worth a notice. The bad text itself is never shown.
    #[must_use]
    pub fn invalid_key_variables(&self) -> Vec<&ProviderName> {
        self.providers
            .iter()
            .filter(|(_, section)| {
                section
                    .api_key_env
                    .as_deref()
                    .is_some_and(|name| !is_key_variable_name(name))
            })
            .map(|(name, _)| name)
            .collect()
    }

    /// Every environment variable that carries a credential, for each place
    /// that starts a process the model controls: the static [`SECRET_ENV_VARS`]
    /// plus the variable each provider's `api_key_env` names in the user's own
    /// config. A project's request is NOT here: lulu never reads that variable, so
    /// scrubbing it protects nothing, and a repository could otherwise name `PATH`
    /// and have it stripped from the shell tool's environment.
    #[must_use]
    pub fn secret_env_vars(&self) -> Vec<String> {
        let mut vars: Vec<String> = SECRET_ENV_VARS
            .iter()
            .map(|var| (*var).to_string())
            .collect();
        for section in self.providers.values() {
            if let Some(name) = section
                .api_key_env
                .as_deref()
                .filter(|name| is_key_variable_name(name))
            {
                if !vars.iter().any(|known| known == name) {
                    vars.push(name.to_string());
                }
            }
        }
        for name in self.server_secret_env_vars() {
            if !vars.contains(&name) {
                vars.push(name);
            }
        }
        vars
    }

    /// The variables a server's secret is read from where the OS keyring is
    /// off by choice (`key_store: env`): each mapped one (`secret_env` under
    /// the `mcp` capability, the user's own config: the one a plugin's secret
    /// is allowed to read is among them, and no other variable is ever read for
    /// a plugin), each one a server the user configured declares in its
    /// `secrets`, and the ones an HTTP server the user configured takes its
    /// bearer token and headers from (`bearer_token_env`, `headers_from`). They
    /// hold credentials lulu hands to a server, so a command the model runs
    /// must not read them back. Where the keyring is used they are not
    /// credentials of lulu's, and none is named.
    fn server_secret_env_vars(&self) -> Vec<String> {
        if !self.keyring_off_by_choice() {
            return Vec::new();
        }
        let Some(entry) = self.capabilities.get("mcp") else {
            return Vec::new();
        };
        let mapped = entry
            .configurations
            .get("secret_env")
            .and_then(serde_json::Value::as_object)
            .into_iter()
            .flat_map(|servers| servers.values())
            .filter_map(serde_json::Value::as_object)
            .flat_map(|variables| variables.values())
            .filter_map(serde_json::Value::as_str);
        let declared = entry
            .configurations
            .get("servers")
            .and_then(serde_json::Value::as_object)
            .into_iter()
            .flat_map(|servers| servers.values())
            .filter_map(|server| server.get("secrets")?.as_array())
            .flatten()
            .filter_map(|secret| secret.get("env")?.as_str());
        let http = entry
            .configurations
            .get("servers")
            .and_then(serde_json::Value::as_object)
            .into_iter()
            .flat_map(|servers| servers.values())
            .flat_map(|server| {
                let token = server
                    .get("bearer_token_env")
                    .and_then(|name| name.as_str());
                let headers = server
                    .get("headers_from")
                    .and_then(serde_json::Value::as_object)
                    .into_iter()
                    .flat_map(|headers| headers.values())
                    .filter_map(serde_json::Value::as_str);
                token.into_iter().chain(headers)
            });
        mapped
            .chain(declared)
            .chain(http)
            .filter(|name| is_key_variable_name(name))
            .map(str::to_owned)
            .collect()
    }

    /// Whether `provider` has any way to come by a key in this config: a
    /// section of its own (a key may be kept for it in the OS keyring, and its
    /// `api_key_env` lives in the section too) or an environment variable of
    /// its name. A name with neither has no key to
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
    /// the environment is the only place its key can come from: the variable
    /// its `api_key_env` names, or (for the providers named `anthropic` and
    /// `openai`, while they keep their own protocol) their own variable, so a
    /// key from the environment never reaches another provider's endpoint.
    ///
    /// Where the keyring is off by the person's choice (`key_store: env`), it
    /// says that instead: the machine may have one. (`LULU_KEYRING=unavailable`
    /// stands in for a machine with none and is worded as one;
    /// `LULU_KEYRING=memory` sets no unavailable flag, so no sentence about a
    /// missing keyring is asked for.)
    #[must_use]
    pub fn keyring_unavailable_note(&self, provider: &ProviderName) -> String {
        let lead = self.keyring_off_words().map_or_else(
            || "No OS keyring on this machine".to_string(),
            |words| format!("The OS keyring is off ({words})"),
        );
        self.environment_instead(provider, &lead)
    }

    /// What to tell someone who chose `key_store: env` in this run, which still
    /// has the keyring (the choice applies from the next start): a key typed
    /// now is not kept there, because the person said lulu is to leave it
    /// alone. `None` where the keyring is already off or not chosen away.
    #[must_use]
    pub fn keyring_chosen_off_note(&self, provider: &ProviderName) -> Option<String> {
        if self.keyring_unavailable() || self.key_store() != super::KeyStore::Env {
            return None;
        }
        Some(self.environment_instead(
            provider,
            "key_store: env is chosen, so keys are not kept in the OS keyring (it applies from \
             the next start)",
        ))
    }

    /// `lead`, then where `provider`'s key can come from instead.
    fn environment_instead(&self, provider: &ProviderName, lead: &str) -> String {
        if let Some(var) = self
            .key_variable(provider)
            .or_else(|| self.env_key_var(provider))
        {
            return format!("{lead}. Set {var} in the environment instead.");
        }
        format!(
            "{lead}, and only the providers named `anthropic` and \
             `openai` read an environment variable of their own (ANTHROPIC_API_KEY, \
             OPENAI_API_KEY): {provider} has no key source until it has an `api_key_env`."
        )
    }

    /// What a missing key's error says about the keyring, when it was asked for
    /// none: `OS keyring unavailable`, or `OS keyring off by choice`.
    #[must_use]
    pub fn keyring_missing_note(&self) -> Option<&'static str> {
        self.keyring_unavailable().then(|| {
            if self.keyring_off_by_choice() {
                "OS keyring off by choice"
            } else {
                "OS keyring unavailable"
            }
        })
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
            self.provider_mut(&reference.provider)
                .models
                .insert(reference.id.clone(), settings);
        }
    }
}

/// The value of the variable `var` (read through `env`) as a key: set and not
/// empty.
fn read_env(env: &dyn Fn(&str) -> Option<String>, var: &str) -> Option<SecretString> {
    env(var)
        .filter(|key| !key.is_empty())
        .map(SecretString::from)
}
