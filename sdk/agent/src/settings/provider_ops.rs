//! What a frontend does to a provider (the design spec's §9.12, Settings ›
//! Providers): create, rename, re-point and delete one, save its key, ask its
//! server for its models.
//!
//! These are the rules, with no screen in them: a form (the terminal's sheet,
//! the app's settings window) holds what the person typed and draws it, and
//! calls the functions here with the configs and the writer. Each one answers
//! with an [`Effect`], what the frontend does next: say something, have the
//! agent reload the config, or run a [`KeyJob`] (the OS keyring can wait on the
//! person, so a key is written off the event loop and the change finishes when
//! the keyring has answered).
//!
//! Two rules are kept here, once, for every frontend:
//!
//! - **A key goes to the address it was entered for.** The keyring entry says
//!   where its key may be sent ([`BoundKey`]); an edit of the address or the
//!   protocol of a provider with a saved key moves the entry first
//!   ([`repoint`]), and a key is never saved for an address the person did not
//!   see ([`save_key`]).
//! - **A key never stays behind with nothing to find it by.** A rename or a
//!   deletion takes the keyring's step first and puts it back when the file
//!   cannot be written ([`rename_provider`], [`delete_provider`]).

use std::sync::Arc;

use capabilities_core::sanitize_text;
use config::schema::ProviderConfig;
use config::{BackendProtocol, Config, ProviderName};
use model::{Engine, EngineChoice};

use crate::credentials::{bound_key, key_address, same_key_address, ExposeSecret, SecretString};
use crate::present::text::path_text;
use crate::present::ActionWords;
use crate::settings::config_writer::{apply_config_change, ConfigWriter, FlushError};

pub mod connection_test;
mod key_job;
mod problem;
mod project_scope;

pub use super::form_errors::ProviderFormError;
use key_job::{
    commit_creation, commit_deletion, commit_rename, deleted_words, failed_words, renamed_words,
    timed_out_words, RenameError,
};
pub use key_job::{ConfigEdit, Finished, KeyAnswer, KeyJob, KeyJobEnd, KeyWrite, Next};
pub use problem::ProviderProblem;

/// What the frontend does after an operation.
#[derive(Debug)]
pub enum Effect {
    /// Nothing more: the operation changed no config (it may have changed the
    /// draft the frontend holds).
    Nothing,
    /// The config was changed and saved: the agent rebuilds from it.
    Reload,
    /// [`Self::Reload`], and say the words when the agent has the new config.
    ReloadWith(String),
    /// [`Self::ReloadWith`] for a provider renamed from `from` to `to` (the
    /// config already holds it under `to`). The reload names the rename, so the
    /// agent and the frontend both move the session's effort with the name once
    /// the agent has the new config; a reload that does not happen moves
    /// neither.
    Renamed {
        from: ProviderName,
        to: ProviderName,
        message: String,
    },
    /// Write a provider's key to the OS keyring on a thread of its own (or
    /// rename or delete a provider that has one: the same steps in the same
    /// order), then finish the change on the event loop. The form that started
    /// it shows `saving…` until the answer reaches it.
    WriteKey(Box<KeyJob>),
    /// The operation did not happen, or did not finish: the reason.
    Say(String),
}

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

/// Said when a provider only this project's config declares is asked to go.
pub fn not_yours_words(provider: &ProviderName) -> String {
    format!("{provider} comes from this project's config; remove it there.")
}

/// Delete `provider`: its entry in the OS keyring first (a key the keyring
/// cannot give up keeps the provider, so no secret is left behind with
/// nothing to find it by), then its section; and the model in use goes
/// with it when it was this provider's. The last provider can go too: this
/// is the user's own action, so the write's fail-safes are told so. Whether it
/// was deleted comes with the effect.
///
/// A provider with a saved key is deleted as a key write
/// ([`KeyJob::remove`]): the keyring can wait on the person, so it runs off the
/// event loop, and the deletion has not happened when this answers (`false`
/// with an [`Effect::WriteKey`]). One without a key touches no keyring and
/// is deleted at once.
pub fn delete_provider(
    provider: &ProviderName,
    cfg: &mut Arc<Config>,
    global_cfg: &mut Arc<Config>,
    writer: &ConfigWriter,
    words: ActionWords,
) -> (Effect, bool) {
    let Some(section) = global_cfg.providers.get(provider) else {
        return (Effect::Say(not_yours_words(provider)), false);
    };
    if section.has_keyring_secret {
        return (
            Effect::WriteKey(Box::new(KeyJob::remove(provider.clone(), words))),
            false,
        );
    }
    match commit_deletion(provider, cfg, global_cfg, writer) {
        Ok(cleared_model) => (
            Effect::ReloadWith(deleted_words(provider, cleared_model, None, words)),
            true,
        ),
        // The write may still land: nothing is put back.
        Err(error @ FlushError::TimedOut { .. }) => (
            Effect::Say(format!(
                "The save of the deletion of {provider} did not finish ({error}). It may or may \
                 not have been deleted."
            )),
            false,
        ),
        Err(error) => (
            Effect::Say(format!(
                "Could not save the deletion of {provider}: {error}. It was not deleted."
            )),
            false,
        ),
    }
}

/// What deleting `provider` from the user's own config does not undo, for its
/// question: `anthropic` and `openai` still resolve with no section (their
/// cloud, no saved key: the "configured providers" rule), and a provider this
/// project's config also declares is back the next time the config is read. A
/// provider only the project declares is not asked about at all
/// ([`not_yours_words`]). Empty when nothing stays.
pub fn delete_consequence(provider: &ProviderName, cfg: &Config) -> String {
    let legacy = provider.legacy_protocol().is_some();
    let project = cfg
        .providers
        .get(provider)
        .is_some_and(|section| section.in_project_config);
    match (legacy, project) {
        (true, true) => "Still resolves: this project declares it too.",
        (true, false) => "Still resolves: cloud default, no saved key.",
        (false, true) => "Back next start: this project declares it.",
        (false, false) => "",
    }
    .to_string()
}

/// Rename `old_provider` to `new_provider`: the keyring entry moves first (copied, read back),
/// then the config (the provider, the model in use, the saved effort) is
/// written; the old keyring entry goes last. Any step that fails puts the
/// earlier ones back and says so. A provider with a saved key does it as a
/// key write, off the event loop ([`KeyJob::rename`], with the order kept);
/// one without a key touches no keyring, and is renamed at once.
pub fn rename_provider(
    old_provider: &ProviderName,
    new_provider: ProviderName,
    cfg: &mut Arc<Config>,
    global_cfg: &mut Arc<Config>,
    writer: &ConfigWriter,
) -> Effect {
    let Some(section) = global_cfg.providers.get(old_provider) else {
        return Effect::Say(format!(
            "{old_provider} comes from this project's config; rename it there."
        ));
    };
    // A project that also sets this provider (or the model on it) keeps the
    // old name there: renaming here would leave it pointing at nothing.
    if project_scope::project_sets_provider(cfg, global_cfg, old_provider) {
        return Effect::Say(format!(
            "{old_provider} is also set in this project's config: rename it there first."
        ));
    }
    if section.has_keyring_secret {
        // The session's copy of the key, as an entry bound to the address the
        // section has: what stands in for one the keyring has none of.
        let held = global_cfg
            .held_keys
            .resolved_keys
            .get(old_provider)
            .and_then(|held| {
                let held = SecretString::from(held.expose_secret().to_string());
                bound_key(global_cfg, old_provider, held)
                    .ok()
                    .and_then(|bound| bound.encode().ok())
            });
        return Effect::WriteKey(Box::new(KeyJob::rename(
            old_provider.clone(),
            new_provider,
            held,
        )));
    }
    match commit_rename(old_provider, &new_provider, cfg, global_cfg, writer) {
        Ok(()) => {}
        // The write may still land: the file may name either provider.
        Err(RenameError::Flush(error @ FlushError::TimedOut { .. })) => {
            return Effect::Say(timed_out_words(old_provider, &error));
        }
        Err(error) => return Effect::Say(failed_words(old_provider, &error)),
    }
    let message = renamed_words(old_provider, &new_provider);
    Effect::Renamed {
        from: old_provider.clone(),
        to: new_provider,
        message,
    }
}

/// Re-point `provider` (`edit` changes its address or protocol). A provider
/// with a saved key keeps it: the key's entry is rewritten for the new
/// address off the event loop, the edit is saved when that is done, and a
/// save that fails puts the old address back ([`KeyJob::repoint`]). The key
/// is only ever used where its entry says it was entered, so the order of the
/// two writes can leave a key unused but never sent to the wrong server.
///
/// With no saved key, or a keyring known to be unreachable, the edit is made
/// at once, as for any setting: an unreachable keyring leaves the entry at the
/// old address, and the next start says the key is to be entered again.
pub fn repoint(
    provider: &ProviderName,
    edit: ConfigEdit,
    cfg: &mut Arc<Config>,
    global_cfg: &mut Arc<Config>,
    writer: &ConfigWriter,
) -> Effect {
    let saved = global_cfg
        .providers
        .get(provider)
        .is_some_and(|section| section.has_keyring_secret);
    if saved && !cfg.keyring_unavailable() {
        let from = key_address(global_cfg, provider);
        let to = {
            let mut after = (**global_cfg).clone();
            edit.apply(&mut after);
            after.inherit_protocols(cfg);
            key_address(&after, provider)
        };
        if let (Some(from), Some(to)) = (from, to) {
            if !same_key_address(&from, &to) {
                return Effect::WriteKey(Box::new(KeyJob::repoint(
                    provider.clone(),
                    from,
                    to,
                    edit,
                )));
            }
        }
    }
    apply_config_change(cfg, global_cfg, writer, |config| edit.apply(config));
    if saved && cfg.keyring_unavailable() {
        let (state, back) = cfg.keyring_off_words().map_or_else(
            || ("unavailable".to_string(), "back".to_string()),
            |why| (format!("off ({why})"), "on again".to_string()),
        );
        return Effect::ReloadWith(format!(
            "The OS keyring is {state}, so the saved key of {provider} stays recorded for \
             its old address: enter it again in /provider once the keyring is {back}."
        ));
    }
    Effect::Reload
}

/// A protocol chosen for the configured `provider`. A provider that already
/// speaks it changes nothing; an engine that does not serve it goes back to
/// `auto`.
pub fn set_protocol(
    provider: &ProviderName,
    protocol: BackendProtocol,
    cfg: &mut Arc<Config>,
    global_cfg: &mut Arc<Config>,
    writer: &ConfigWriter,
) -> Effect {
    if cfg.protocol_of(provider) == Some(protocol) {
        return Effect::Nothing;
    }
    // With no base URL the provider talks to its protocol's own
    // cloud: its key must never be sent to another vendor's.
    if let Some(message) = cloud_guard(provider, protocol, cfg.provider_base_url(provider)) {
        return Effect::Say(message);
    }
    let name = provider.clone();
    repoint(
        provider,
        ConfigEdit::new(move |config| {
            // Only a real change claims the mark: confirming what is
            // there says nothing about where the key goes.
            if config.protocol_of(&name) != Some(protocol) {
                config.claim_key_mark(&name);
            }
            let section = config.provider_mut(&name);
            section.protocol = Some(protocol);
            if section
                .engine
                .and_then(EngineChoice::named)
                .is_some_and(|engine| !providers::engine::serves(engine, protocol))
            {
                section.engine = None;
            }
        }),
        cfg,
        global_cfg,
        writer,
    )
}

/// An engine chosen for the configured `provider`; one chosen with an empty
/// base URL fills it with the engine's usual address.
pub fn set_engine(
    provider: &ProviderName,
    choice: EngineChoice,
    cfg: &mut Arc<Config>,
    global_cfg: &mut Arc<Config>,
    writer: &ConfigWriter,
) -> Effect {
    // Whether the base URL is empty is the merged config's answer,
    // the one the person sees: a project's base URL is not
    // overwritten in the global file behind it.
    let preset = choice
        .named()
        .filter(|_| cfg.provider_base_url(provider).is_none())
        .zip(cfg.protocol_of(provider))
        .and_then(|(engine, protocol)| providers::engine::preset_base_url(engine, protocol));
    let name = provider.clone();
    repoint(
        provider,
        ConfigEdit::new(move |config| {
            // Claimed before the address moves, and only if it does.
            if preset.is_some_and(|url| config.provider_base_url(&name).as_deref() != Some(url)) {
                config.claim_key_mark(&name);
            }
            let section = config.provider_mut(&name);
            section.engine = choice.named().map(EngineChoice::Named);
            if let Some(url) = preset {
                section.base_url = Some(url.to_string());
            }
        }),
        cfg,
        global_cfg,
        writer,
    )
}

/// Strict tool calls flipped for the configured `provider`.
pub fn toggle_strict_tools(
    provider: &ProviderName,
    cfg: &mut Arc<Config>,
    global_cfg: &mut Arc<Config>,
    writer: &ConfigWriter,
) -> Effect {
    let on = !strict_tools(provider, cfg);
    apply_config_change(cfg, global_cfg, writer, |config| {
        config.provider_mut(provider).constrain_tools = Some(on);
    });
    Effect::Reload
}

/// Whether `provider`'s tool calls are constrained to their schemas: the
/// saved choice, else the default for its endpoint.
pub fn strict_tools(provider: &ProviderName, cfg: &Config) -> bool {
    let custom_endpoint = cfg.provider_base_url(provider).is_some();
    cfg.constrain_tools(provider)
        .unwrap_or_else(|| providers::strict_tools_default(custom_endpoint))
}

/// A base URL typed for a provider (`named_provider`; `None` for a new one not named
/// yet): refused here with the words the resolver would use at the first
/// request (a plain `http` URL outside the local network). An empty value is
/// no address and is always fine.
pub fn check_base_url(
    named_provider: Option<&ProviderName>,
    value: &str,
    cfg: &Config,
) -> Result<(), ProviderFormError> {
    if value.is_empty() {
        return Ok(());
    }
    let stand_in = ProviderName::new("new provider").ok();
    let Some(provider) = named_provider.or(stand_in.as_ref()) else {
        return Ok(());
    };
    let allow = cfg.allow_insecure_http(provider);
    providers::resolver::check_base_url_transport(provider, value, allow)
        .map_err(ProviderFormError::BaseUrl)
}

/// A base URL (`None`: cleared) saved for the configured `provider`.
pub fn set_base_url(
    provider: &ProviderName,
    value: Option<String>,
    cfg: &mut Arc<Config>,
    global_cfg: &mut Arc<Config>,
    writer: &ConfigWriter,
) -> Effect {
    // Clearing it would send the provider's key to its protocol's own
    // cloud, which a custom provider is not.
    if value.is_none() {
        if let Some(protocol) = cfg.protocol_of(provider) {
            if let Some(message) = cloud_guard(provider, protocol, None) {
                return Effect::Say(message);
            }
        }
    }
    let name = provider.clone();
    repoint(
        provider,
        ConfigEdit::new(move |config| {
            // Only a real change claims the mark: the editor opens
            // filled, so confirming it unchanged is not a re-pointing.
            if config.provider_base_url(&name) != value {
                config.claim_key_mark(&name);
            }
            config.provider_mut(&name).base_url.clone_from(&value);
        }),
        cfg,
        global_cfg,
        writer,
    )
}

/// The words of a key typed while nothing can keep it: the keyring is known to
/// be unreachable or off, or the person has chosen `key_store: env` in this run
/// (the choice applies from the next start, and until then a key must not go to
/// the keyring they said lulu is to leave alone). `named_provider` is the provider
/// (`None`: not named yet).
pub fn keyring_refusal(named_provider: Option<&ProviderName>, cfg: &Config) -> Option<String> {
    let for_note = named_provider
        .cloned()
        .or_else(|| ProviderName::new("this provider").ok());
    if cfg.keyring_unavailable() {
        return Some(for_note.map_or_else(String::new, |provider| {
            cfg.keyring_unavailable_note(&provider)
        }));
    }
    for_note.and_then(|provider| cfg.keyring_chosen_off_note(&provider))
}

/// A key typed for the configured `provider`. A key goes to the OS keyring
/// first, off the event loop (an [`Effect::WriteKey`]); when it cannot be
/// written nothing changes and the effect says why. The caller treats an empty
/// key as "keep the saved one" before it gets here.
pub fn save_key(
    provider: &ProviderName,
    key: SecretString,
    cfg: &Config,
    global_cfg: &Config,
) -> Effect {
    if let Some(words) = keyring_refusal(Some(provider), cfg) {
        return Effect::Say(words);
    }
    // A provider with no protocol could not have its mark saved, so
    // its key would sit in the keyring and never be fetched.
    if let Err(error) = crate::credentials::ensure_recordable(cfg, provider) {
        return Effect::Say(format!(
            "Could not save the API key for {provider}: {error}."
        ));
    }
    // Bound to the address the file will have for it: the global
    // document, which holds the mark. A provider only a project file
    // declares gets a section there that takes its protocol along (see
    // `apply_config_change`), without the address.
    let mut document = global_cfg.clone();
    document.provider_mut(provider);
    document.inherit_protocols(cfg);
    // The form shows the address the project gave. A key is saved for
    // the address in the user's own file, and outside this project
    // that is where it would go: when the two differ the key is not
    // stored (it would be bound to an address the person never saw).
    let own = key_address(&document, provider);
    if !own
        .zip(key_address(cfg, provider))
        .is_some_and(|(own, shown)| same_key_address(&own, &shown))
    {
        let file = cfg.key_withheld(provider).map_or_else(
            || "a project config".to_string(),
            |withheld| path_text(&withheld.file),
        );
        let words = format!(
            "Set the Base URL here first: this provider's address comes from {file}; \
             a key is saved for the address in your own config."
        );
        return Effect::Say(sanitize_text(&words).into_owned());
    }
    let bound = match bound_key(&document, provider, key) {
        Ok(bound) => bound,
        Err(error) => {
            return Effect::Say(format!(
                "Could not save the API key for {provider}: {error}."
            ));
        }
    };
    Effect::WriteKey(Box::new(KeyJob::record(provider.clone(), bound)))
}

/// Check the variable a key is read from: a valid name (`Ok(Some)`), or empty
/// to clear it (`Ok(None)`). Only the name is ever saved; the value is never
/// read here.
pub fn check_key_variable(value: &str) -> Result<Option<String>, ProviderFormError> {
    if !value.is_empty() && !config::is_key_variable_name(value) {
        return Err(ProviderFormError::KeyVariable);
    }
    Ok((!value.is_empty()).then(|| value.to_string()))
}

/// The variable the configured `provider`'s key is read from (`None`: cleared),
/// from [`check_key_variable`].
pub fn set_key_variable(
    provider: &ProviderName,
    value: Option<String>,
    cfg: &mut Arc<Config>,
    global_cfg: &mut Arc<Config>,
    writer: &ConfigWriter,
) -> Effect {
    apply_config_change(cfg, global_cfg, writer, |config| {
        config
            .providers
            .entry(provider.clone())
            .or_default()
            .api_key_env
            .clone_from(&value);
    });
    // The name is the user's, saved in their own file, for the address that
    // file gives. A provider whose address only a project file sets has none
    // there, and the next start withholds the variable like a key; no reload
    // re-reads the files before that, so the same route test decides here (not
    // whether the file has a section: any other edit gives it one), and the
    // session withholds it too.
    let withheld = Arc::make_mut(cfg).withhold_by_route(global_cfg, provider);
    match withheld
        .then(|| crate::bundle::boot_keys::withheld_key_notice_for(cfg, global_cfg, provider))
        .flatten()
    {
        Some(notice) => Effect::ReloadWith(notice),
        None => Effect::Reload,
    }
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

/// Why `provider` may not be left without a base URL on `protocol`: it has
/// no cloud of its own there (only `anthropic` and `openai` do, on their own
/// protocol), so an empty one would send its key to another vendor's server.
/// `None` when a base URL is set or the provider is that vendor's.
pub fn cloud_guard(
    provider: &ProviderName,
    protocol: BackendProtocol,
    base_url: Option<String>,
) -> Option<String> {
    if base_url.is_some() || provider.legacy_protocol() == Some(protocol) {
        return None;
    }
    let vendor = match protocol {
        BackendProtocol::OpenAi => "OpenAI",
        BackendProtocol::Anthropic => "Anthropic",
    };
    Some(format!(
        "Set a base URL first: without one, {provider} talks to {vendor}'s own cloud."
    ))
}

/// Why a named engine is not the server requests reach: with no base URL a
/// provider talks to its protocol's own cloud, which no engine but that
/// cloud's is. `None` when the engine is `auto`, a base URL is set, or the
/// engine is that cloud's.
pub fn engine_without_address(
    engine: EngineChoice,
    protocol: Option<BackendProtocol>,
    base_url: Option<&str>,
) -> Option<String> {
    let engine = engine.named()?;
    let (vendor, cloud) = match protocol? {
        BackendProtocol::OpenAi => ("OpenAI", Engine::OpenAi),
        BackendProtocol::Anthropic => ("Anthropic", Engine::Anthropic),
    };
    if base_url.is_some() || engine == cloud {
        return None;
    }
    let named = if engine == Engine::Generic {
        "a server of your own".to_string()
    } else {
        engine.label().to_string()
    };
    Some(format!(
        "No base URL, so requests go to {vendor}'s own cloud, not to {named}. Set the Base URL."
    ))
}

#[cfg(test)]
mod tests;
