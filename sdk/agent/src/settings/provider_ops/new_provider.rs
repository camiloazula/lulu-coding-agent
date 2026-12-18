//! A provider that does not exist yet: what has been typed for it
//! ([`NewProvider`]), the check of its name, and its creation.

use std::sync::Arc;

use config::schema::ProviderConfig;
use config::{BackendProtocol, Config, ProviderName};
use model::EngineChoice;

use crate::credentials::{bound_key, ExposeSecret, SecretString};
use crate::settings::config_writer::{ConfigWriter, FlushError};

use super::{commit_creation, keyring_refusal, Effect, KeyJob, ProviderFormError};

/// The settings of a provider that does not exist yet: what has been typed so
/// far, held until it is created.
#[derive(Debug)]
pub struct NewProvider {
    pub name: Option<ProviderName>,
    pub protocol: BackendProtocol,
    pub base_url: Option<String>,
    /// Typed before the provider exists; held in memory only, zeroized on drop.
    pub key: Option<SecretString>,
    /// The `api_key_env` typed so far (a valid variable name).
    pub key_env: Option<String>,
    /// `None`: the endpoint's default.
    pub strict: Option<bool>,
    pub engine: EngineChoice,
}

impl Default for NewProvider {
    fn default() -> Self {
        Self {
            name: None,
            protocol: BackendProtocol::OpenAi,
            base_url: None,
            key: None,
            key_env: None,
            strict: None,
            engine: EngineChoice::Auto,
        }
    }
}

impl NewProvider {
    /// A protocol chosen: an engine that does not serve it goes back to
    /// `auto`.
    pub fn set_protocol(&mut self, protocol: BackendProtocol) {
        self.protocol = protocol;
        if self
            .engine
            .named()
            .is_some_and(|engine| !providers::engine::serves(engine, protocol))
        {
            self.engine = EngineChoice::Auto;
        }
    }

    /// An engine chosen; one chosen with an empty base URL fills it with the
    /// engine's usual address.
    pub fn set_engine(&mut self, choice: EngineChoice) {
        self.engine = choice;
        if self.base_url.is_none() {
            self.base_url = choice
                .named()
                .and_then(|engine| providers::engine::preset_base_url(engine, self.protocol))
                .map(str::to_string);
        }
    }

    /// Strict tool calls flipped from what they are now.
    pub fn toggle_strict_tools(&mut self) {
        let current = self
            .strict
            .unwrap_or_else(|| providers::strict_tools_default(self.base_url.is_some()));
        self.strict = Some(!current);
    }

    /// The address requests would go to: the one typed, else the engine's
    /// usual one.
    pub fn address(&self) -> Option<String> {
        self.base_url.clone().or_else(|| {
            self.engine
                .named()
                .and_then(|engine| providers::engine::preset_base_url(engine, self.protocol))
                .map(str::to_string)
        })
    }

    /// The section the provider is created with. The two names with an
    /// official cloud need no address; every other needs one.
    fn section(&self, provider: &ProviderName) -> Result<ProviderConfig, ProviderFormError> {
        let base_url = self.address();
        if base_url.is_none() && provider.legacy_protocol() != Some(self.protocol) {
            return Err(ProviderFormError::NoBaseUrl);
        }
        let strict = (self.protocol == BackendProtocol::OpenAi)
            .then_some(self.strict)
            .flatten();
        Ok(ProviderConfig {
            protocol: Some(self.protocol),
            base_url,
            api_key_env: self.key_env.clone(),
            engine: self.engine.named().map(EngineChoice::Named),
            constrain_tools: strict,
            ..Default::default()
        })
    }
}

/// How an operation that may create a provider ended.
#[derive(Debug)]
pub struct Created {
    pub effect: Effect,
    /// The provider now exists in the config.
    pub created: Option<ProviderName>,
}

/// What a name typed for a provider comes to.
#[derive(Debug, PartialEq, Eq)]
pub enum NameCheck {
    /// A valid name no provider has.
    Free(ProviderName),
    /// The provider's own name again: nothing to do.
    Same,
    /// Refused, for these words.
    Refused(String),
}

/// Check a name typed for a provider. `current_provider` is the provider being edited
/// (`None` for a new one).
pub fn check_name(
    value: &str,
    current_provider: Option<&ProviderName>,
    cfg: &Config,
    global_cfg: &Config,
) -> NameCheck {
    let name = match ProviderName::new(value) {
        Ok(name) => name,
        Err(error) => return NameCheck::Refused(format!("Provider name: {error}.")),
    };
    if cfg.providers.contains_key(&name) || global_cfg.providers.contains_key(&name) {
        if current_provider == Some(&name) {
            return NameCheck::Same;
        }
        return NameCheck::Refused(format!("A provider named {name} already exists."));
    }
    NameCheck::Free(name)
}

/// `Create provider`: validate what was typed, write the key to the keyring,
/// then the provider's section.
pub fn create_provider(
    draft: &NewProvider,
    cfg: &mut Arc<Config>,
    global_cfg: &mut Arc<Config>,
    writer: &ConfigWriter,
) -> Created {
    let refuse = |words: &str| Created {
        effect: Effect::Say(words.to_string()),
        created: None,
    };
    let Some(name) = draft.name.clone() else {
        return refuse("Name the provider first.");
    };
    if cfg.providers.contains_key(&name) || global_cfg.providers.contains_key(&name) {
        return refuse(&format!("A provider named {name} already exists."));
    }
    let section = match draft.section(&name) {
        Ok(section) => section,
        Err(error) => return refuse(&error.to_string()),
    };
    // A key typed before the provider existed goes to the keyring first,
    // off the event loop; the file follows when the keyring has taken it
    // ([`KeyJob`]). Without one the file is the only write.
    if let Some(key) = &draft.key {
        if let Some(words) = keyring_refusal(Some(&name), cfg) {
            return refuse(&words);
        }
        let key = SecretString::from(key.expose_secret().to_string());
        // Bound to the address the new section has.
        let mut document = Config::default();
        document.add_provider(name.clone(), section.clone());
        let bound = match bound_key(&document, &name, key) {
            Ok(bound) => bound,
            Err(error) => {
                return refuse(&format!("Could not save the API key for {name}: {error}."));
            }
        };
        return Created {
            effect: Effect::WriteKey(Box::new(KeyJob::create(name, section, bound))),
            created: None,
        };
    }
    match commit_creation(&name, &section, None, cfg, global_cfg, writer) {
        Ok(()) => {}
        // The write may still land: the file may name the provider.
        Err(error @ FlushError::TimedOut { .. }) => {
            return refuse(&format!(
                "The save of {name} did not finish ({error}). It may or may not have been \
                 created."
            ));
        }
        Err(error) => {
            return refuse(&format!(
                "Could not save {name}: {error}. Nothing was created."
            ));
        }
    }
    Created {
        effect: Effect::ReloadWith(format!("Created provider {name}.")),
        created: Some(name),
    }
}
