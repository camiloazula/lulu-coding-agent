//! What a provider's form says (the design spec's §9.12, Settings ›
//! Providers): the state of each field, its words and its detail line, read
//! from the config. The rules that change the config are
//! [`crate::settings::provider_ops`]'s; this is how a form looks at the result.
//!
//! A frontend draws a form (the terminal's sheet, the app's window) from a
//! [`FormView`], the provider as the config or the draft shows it, and asks
//! the functions here for the words, so the two cannot say different things:
//! the API key field with the reasons a key is not used, the key variable, the
//! engine and the protocol pickers.

mod fields;

use capabilities_core::sanitize_text;
use std::sync::Arc;

use config::{BackendProtocol, Config, ProviderName};
use model::EngineChoice;

use crate::credentials::{KeyRefusal, SecretString};
use crate::present::text::path_text;
use crate::present::{ActionWords, Unset};
use crate::settings::config_writer::ConfigWriter;
use crate::settings::provider_ops::connection_test::{Test, TestRequest};
use crate::settings::provider_ops::{self, Created, Effect, KeyJobEnd, NameCheck, NewProvider};

pub use fields::{
    engine_field, engine_options, engine_words, key_field, protocol_detail, protocol_words,
    refused_words, variable_field, variable_key_field, EngineOption, KeyField, KeyValue,
    VariableField,
};

/// How a form reads an environment variable: the process's, or a test's own.
pub type EnvReader<'a> = &'a dyn Fn(&str) -> Option<String>;

/// The process's environment.
#[must_use]
pub fn process_env(variable: &str) -> Option<String> {
    std::env::var(variable).ok()
}

/// `auto`, the engine the form names when it is not told one.
pub const AUTO: &str = "auto";

/// The detail lines of the fields that have one fixed line.
pub const NAME_DETAIL_NEW: &str =
    "What you pick this provider by: letters, digits, spaces, `.`, `_` and `-`.";
pub const NAME_DETAIL: &str =
    "Renaming moves its key, its models, its saved effort and the model in use with it.";
pub const PROTOCOL_DETAIL: &str = "The wire protocol of the server: OpenAI's or Anthropic's.";
pub const BASE_URL_DETAIL: &str =
    "Any server speaking this provider's protocol; empty is the protocol's own.";
pub const STRICT_DETAIL: &str =
    "Constrain each tool call to its schema; off sends native tool calls.";
pub const ENGINE_DETAIL: &str =
    "The server behind the base URL: auto detects it from its answers; naming one skips detection.";
pub const TEST_DETAIL: &str =
    "Asks the server for its models with this key and address; nothing is saved.";
pub const CREATE_DETAIL: &str = "Writes the provider to config.yaml and its key to the OS keyring.";

/// The provider as a form shows it, from a draft or from the config.
#[derive(Debug, Clone)]
pub struct FormView {
    pub name: Option<String>,
    pub protocol: Option<BackendProtocol>,
    pub base_url: Option<String>,
    pub key_set: bool,
    /// The variable the key in use comes from now (an existing provider's
    /// `api_key_env`, set), and whether a key is held beside it: that one is
    /// then not the key in use.
    pub from_variable: Option<String>,
    pub key_held: bool,
    /// The `api_key_env` as the file spells it (it may be no valid name).
    pub key_env: Option<String>,
    /// A project config took the key away: its file and what it changed, as a
    /// phrase (sanitised). The key and the variable are not used here.
    pub withheld: Option<String>,
    /// The withheld provider has a key to lose: only then is the key field a
    /// warning.
    pub key_lost: bool,
    /// The keyring's key for this provider was found and not used: why.
    pub refused: Option<KeyRefusal>,
    pub strict: bool,
    pub engine: EngineChoice,
    /// Whether the provider does not exist yet.
    pub creating: bool,
}

impl FormView {
    /// The provider being created, as its draft has it so far.
    #[must_use]
    pub fn of_draft(draft: &NewProvider) -> Self {
        Self {
            name: draft.name.as_ref().map(ToString::to_string),
            protocol: Some(draft.protocol),
            base_url: draft.base_url.clone(),
            key_set: draft.key.is_some(),
            from_variable: None,
            key_held: false,
            key_env: draft.key_env.clone(),
            withheld: None,
            key_lost: false,
            refused: None,
            strict: draft
                .strict
                .unwrap_or_else(|| providers::strict_tools_default(draft.base_url.is_some())),
            engine: draft.engine,
            creating: true,
        }
    }

    /// The configured `provider` as `cfg` has it, variables read through
    /// `env`.
    #[must_use]
    pub fn of_provider(provider: &ProviderName, cfg: &Config, env: EnvReader) -> Self {
        Self {
            name: Some(provider.to_string()),
            protocol: cfg.protocol_of(provider),
            base_url: cfg.provider_base_url(provider),
            key_set: cfg.api_key(provider).is_some(),
            from_variable: cfg.key_from_variable_in(provider, env).map(str::to_string),
            key_held: cfg.held_keys.resolved_keys.contains_key(provider),
            key_env: cfg
                .providers
                .get(provider)
                .and_then(|section| section.api_key_env.clone()),
            withheld: cfg.key_withheld(provider).map(|withheld| {
                let words = format!(
                    "{} changes the {}",
                    path_text(&withheld.file),
                    crate::bundle::boot_keys::settings_words(&withheld.changed)
                );
                sanitize_text(&words).into_owned()
            }),
            key_lost: cfg.key_withheld_in_use_in(provider, env).is_some(),
            refused: cfg.held_keys.refused_keys.get(provider).copied(),
            strict: provider_ops::strict_tools(provider, cfg),
            engine: cfg.provider_engine(provider),
            creating: false,
        }
    }

    /// Whether the provider speaks the `OpenAI` protocol: the one with strict
    /// tool calls. A protocol is the provider's setting, never read from its
    /// name.
    #[must_use]
    pub fn is_openai(&self) -> bool {
        self.protocol == Some(BackendProtocol::OpenAi)
    }

    /// The value the Base URL field shows when it has none: a provider with a
    /// cloud of its own (`anthropic`, `openai`) has a default, any other must
    /// be given an address.
    #[must_use]
    pub fn base_url_unset(&self) -> Unset<'static> {
        let has_cloud = match (&self.name, self.protocol) {
            (Some(name), Some(protocol)) => {
                ProviderName::new(name)
                    .ok()
                    .and_then(|name| name.legacy_protocol())
                    == Some(protocol)
            }
            _ => false,
        };
        if has_cloud {
            Unset::Default(None)
        } else {
            Unset::NotSet
        }
    }
}

/// Which provider a form is about.
#[derive(Debug)]
pub enum FormSubject {
    /// A provider that does not exist yet: its fields are held until
    /// `Create provider`.
    New(NewProvider),
    /// A configured provider: each field is saved as it is left.
    Edit(ProviderName),
}

/// How a form ended an answer, for its owner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FormEnd {
    /// The form stays open.
    Stay,
    /// A new provider was created: the form is done.
    Created(ProviderName),
    /// The provider was deleted: the form is done.
    Deleted,
}

/// A provider's form as a model with no screen: which provider, whether its
/// key is being written, and the connection test. The fields' rules are
/// [`provider_ops`]'s; this holds the draft of a new provider and turns what
/// a person did on a field into the right operation, so the terminal's sheet
/// and the app's window call the same methods and get the same effects.
///
/// Every method that changes the config answers an [`provider_ops::Effect`]
/// (the owner runs a [`provider_ops::KeyJob`] off its loop, reloads the
/// agent, or says the words); one that only changes the draft answers
/// [`provider_ops::Effect::Nothing`]. A refusal is [`provider_ops::Effect::Say`].
#[derive(Debug)]
pub struct Form {
    pub subject: FormSubject,
    /// A key is being written to the OS keyring off the event loop: the key
    /// field says `saving…` and the form changes nothing until it answers.
    pub saving: bool,
    /// `Test connection`: the server asked for its models, and its answer.
    pub test: Test,
}

impl Form {
    /// The form of a provider that does not exist yet.
    #[must_use]
    pub fn new_provider() -> Self {
        Self {
            subject: FormSubject::New(NewProvider::default()),
            saving: false,
            test: Test::default(),
        }
    }

    /// The form of the configured provider `provider`.
    #[must_use]
    pub fn edit(provider: ProviderName) -> Self {
        Self {
            subject: FormSubject::Edit(provider),
            saving: false,
            test: Test::default(),
        }
    }

    /// The provider being edited (`None` for a new one).
    #[must_use]
    pub fn provider(&self) -> Option<&ProviderName> {
        match &self.subject {
            FormSubject::Edit(provider) => Some(provider),
            FormSubject::New(_) => None,
        }
    }

    /// The name the form goes by: the provider's, or the draft's so far.
    #[must_use]
    pub fn named(&self) -> Option<ProviderName> {
        match &self.subject {
            FormSubject::Edit(provider) => Some(provider.clone()),
            FormSubject::New(draft) => draft.name.clone(),
        }
    }

    /// The title: the provider's name, or `New provider`.
    #[must_use]
    pub fn title(&self) -> String {
        match &self.subject {
            FormSubject::New(_) => "New provider".to_string(),
            FormSubject::Edit(provider) => provider.to_string(),
        }
    }

    /// Whether the edited provider is no longer configured (deleted or renamed
    /// elsewhere): the form has nothing to show.
    #[must_use]
    pub fn gone(&self, cfg: &Config) -> bool {
        self.provider()
            .is_some_and(|provider| !cfg.providers.contains_key(provider))
    }

    /// What the form shows, variables read through `env`.
    #[must_use]
    pub fn view_in(&self, cfg: &Config, env: EnvReader) -> FormView {
        match &self.subject {
            FormSubject::New(draft) => FormView::of_draft(draft),
            FormSubject::Edit(provider) => FormView::of_provider(provider, cfg, env),
        }
    }

    /// What the form shows, variables read from the process.
    #[must_use]
    pub fn view(&self, cfg: &Config) -> FormView {
        self.view_in(cfg, &process_env)
    }

    /// The API key field, as it reads now.
    #[must_use]
    pub fn key_field(&self, cfg: &Config) -> KeyField {
        key_field(&self.view(cfg), cfg, self.saving)
    }

    /// Something the test asked about is changing: its answer no longer
    /// holds.
    pub fn forget_test(&mut self) {
        self.test.forget();
    }

    /// The key write this form started ended as `settled` says: the key field
    /// stops saying `saving…`, and a creation or deletion that went through is
    /// the outcome. A write that was another form's is none of its business.
    pub fn settle(&mut self, settled: &KeyJobEnd) -> FormEnd {
        let current = self.named();
        // A rename's last word names the provider as the form may know it by
        // either name: it follows the first as soon as the config has it.
        let mine = current.as_ref() == Some(&settled.provider)
            || (current.is_some() && current == settled.renamed_to);
        if !mine {
            return FormEnd::Stay;
        }
        if let (FormSubject::Edit(provider), Some(renamed)) =
            (&mut self.subject, &settled.renamed_to)
        {
            provider.clone_from(renamed);
        }
        if settled.step_left {
            return FormEnd::Stay;
        }
        self.saving = false;
        // The key it asked with may be another one now.
        self.test.forget();
        if settled.created {
            FormEnd::Created(settled.provider.clone())
        } else if settled.deleted {
            FormEnd::Deleted
        } else {
            FormEnd::Stay
        }
    }

    /// A protocol chosen: a new provider keeps it in its draft; an existing one
    /// saves it, and an engine that does not serve it goes back to `auto`.
    pub fn set_protocol(
        &mut self,
        protocol: BackendProtocol,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> Effect {
        self.test.forget();
        match &mut self.subject {
            FormSubject::New(draft) => {
                draft.set_protocol(protocol);
                Effect::Nothing
            }
            FormSubject::Edit(provider) => {
                let effect =
                    provider_ops::set_protocol(provider, protocol, cfg, global_cfg, writer);
                self.started(effect)
            }
        }
    }

    /// An engine chosen; one chosen with an empty base URL fills it with the
    /// engine's usual address.
    pub fn set_engine(
        &mut self,
        choice: EngineChoice,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> Effect {
        self.test.forget();
        match &mut self.subject {
            FormSubject::New(draft) => {
                draft.set_engine(choice);
                Effect::Nothing
            }
            FormSubject::Edit(provider) => {
                let effect = provider_ops::set_engine(provider, choice, cfg, global_cfg, writer);
                self.started(effect)
            }
        }
    }

    /// Strict tool calls flipped.
    pub fn toggle_strict_tools(
        &mut self,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> Effect {
        self.test.forget();
        match &mut self.subject {
            FormSubject::New(draft) => {
                draft.toggle_strict_tools();
                Effect::Nothing
            }
            FormSubject::Edit(provider) => {
                let effect = provider_ops::toggle_strict_tools(provider, cfg, global_cfg, writer);
                self.started(effect)
            }
        }
    }

    /// The Name field left with `value`.
    pub fn save_name(
        &mut self,
        value: &str,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> Effect {
        self.test.forget();
        let name = match provider_ops::check_name(value.trim(), self.provider(), cfg, global_cfg) {
            NameCheck::Free(name) => name,
            NameCheck::Same => return Effect::Nothing,
            NameCheck::Refused(words) => return Effect::Say(words),
        };
        match &mut self.subject {
            FormSubject::New(draft) => {
                draft.name = Some(name);
                Effect::Nothing
            }
            FormSubject::Edit(old) => {
                let old = old.clone();
                let effect = provider_ops::rename_provider(&old, name, cfg, global_cfg, writer);
                // A rename done at once names the form's provider anew.
                if let Effect::Renamed { to, .. } = &effect {
                    self.subject = FormSubject::Edit(to.clone());
                }
                self.started(effect)
            }
        }
    }

    /// The Base URL field left with `value` (empty clears it).
    pub fn save_base_url(
        &mut self,
        value: &str,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> Effect {
        self.test.forget();
        let value = value.trim();
        let named = self.named();
        if let Err(error) = provider_ops::check_base_url(named.as_ref(), value, cfg) {
            return Effect::Say(error.to_string());
        }
        let value = (!value.is_empty()).then(|| value.to_string());
        match &mut self.subject {
            FormSubject::New(draft) => {
                draft.base_url = value;
                Effect::Nothing
            }
            FormSubject::Edit(provider) => {
                let effect = provider_ops::set_base_url(provider, value, cfg, global_cfg, writer);
                self.started(effect)
            }
        }
    }

    /// The API key field left with `value`. An empty key keeps the saved one
    /// (never cleared by accident). A key goes to the OS keyring first, off
    /// the event loop (an [`Effect::WriteKey`]); when it cannot be written
    /// nothing changes and the effect says why.
    pub fn save_key(&mut self, value: &str, cfg: &Config, global_cfg: &Config) -> Effect {
        let value = value.trim();
        if value.is_empty() {
            return Effect::Nothing;
        }
        self.test.forget();
        if let Some(words) = provider_ops::keyring_refusal(self.named().as_ref(), cfg) {
            return Effect::Say(words);
        }
        let key = SecretString::from(value.to_string());
        match &mut self.subject {
            FormSubject::New(draft) => {
                draft.key = Some(key);
                Effect::Nothing
            }
            FormSubject::Edit(provider) => {
                let effect = provider_ops::save_key(provider, key, cfg, global_cfg);
                self.started(effect)
            }
        }
    }

    /// The API key variable field left with `value`: a valid name (or empty,
    /// to clear it). Only the name is saved, in the config file; the value is
    /// never read here.
    pub fn save_key_env(
        &mut self,
        value: &str,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> Effect {
        self.test.forget();
        let value = match provider_ops::check_key_variable(value.trim()) {
            Ok(value) => value,
            Err(error) => return Effect::Say(error.to_string()),
        };
        match &mut self.subject {
            FormSubject::New(draft) => {
                draft.key_env = value;
                Effect::Nothing
            }
            FormSubject::Edit(provider) => {
                let effect =
                    provider_ops::set_key_variable(provider, value, cfg, global_cfg, writer);
                self.started(effect)
            }
        }
    }

    /// `Create provider`: validate the draft, write the key to the keyring,
    /// then the provider's section.
    pub fn create(
        &mut self,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> (Effect, FormEnd) {
        let FormSubject::New(draft) = &self.subject else {
            return (Effect::Nothing, FormEnd::Stay);
        };
        let Created { effect, created } =
            provider_ops::create_provider(draft, cfg, global_cfg, writer);
        (
            self.started(effect),
            created.map_or(FormEnd::Stay, FormEnd::Created),
        )
    }

    /// `Delete this provider`, once asked (the question is
    /// [`provider_ops::delete_consequence`]'s).
    pub fn delete(
        &mut self,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
        words: ActionWords,
    ) -> (Effect, FormEnd) {
        let FormSubject::Edit(provider) = &self.subject else {
            return (Effect::Nothing, FormEnd::Stay);
        };
        let provider = provider.clone();
        let (effect, deleted) =
            provider_ops::delete_provider(&provider, cfg, global_cfg, writer, words);
        (
            self.started(effect),
            if deleted {
                FormEnd::Deleted
            } else {
                FormEnd::Stay
            },
        )
    }

    /// `Test connection`: start a test, unless one runs. A form that cannot say
    /// yet where to ask answers what is missing. Needs a running tokio
    /// runtime.
    pub fn run_test(&mut self, cfg: &Config) -> Effect {
        if self.test.running() {
            return Effect::Nothing;
        }
        let request = match &self.subject {
            FormSubject::New(draft) => TestRequest::for_draft(draft, cfg),
            FormSubject::Edit(provider) => TestRequest::for_provider(provider, cfg),
        };
        match request {
            Ok(request) => {
                self.test.begin(request);
                Effect::Nothing
            }
            Err(error) => Effect::Say(error.to_string()),
        }
    }

    /// A key written (or a provider with a saved key renamed, re-pointed or
    /// deleted, the same steps in the same order) is a job off the event loop:
    /// the form says `saving…` until the keyring answers.
    fn started(&mut self, effect: Effect) -> Effect {
        if matches!(effect, Effect::WriteKey(_)) {
            self.saving = true;
        }
        effect
    }
}

#[cfg(test)]
mod tests;
