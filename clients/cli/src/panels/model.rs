//! The model page of the settings sheet (§10 `/model`, Settings › Model):
//! each provider is a group listing its models, one choose-one list across
//! them, and its sub-screens: a provider's details (`ctrl+e` on any of its
//! rows: API key, base URL, strict tool calls, the engine), the engine
//! picker under them, the sampling settings of the model in use (the
//! `Model settings` link), and what is known of its engine and limits (the
//! `Engine and limits` link, read-only).
//!
//! The providers are groups, not tabs: on the settings sheet `←` `→`
//! switch its tabs (§6.1), and a sheet has one row of them (§9.12).
//!
//! `enter` on a model makes it the one in use: it is saved and the agent is
//! swapped over, and the sheet stays open with the `●` moved. Model lists
//! are fetched live when the page opens (no cache), and again for a
//! provider whose key or base URL changed. A provider that lists no model
//! shows one `Provider` row saying why (loading, none, or its error in
//! `err`), which opens its details.

use std::sync::{Arc, Mutex, PoisonError};

use agent::config::{BackendProtocol, Config, ModelRef, ProviderName};
use agent::model::{Engine, EngineChoice};

use super::sheet::{Row, Scope, Sheet, SheetEvent, SheetOwner};
use super::PanelAction;
use crate::config_writer::ConfigWriter;
use crate::format::{Unset, FACT_SEPARATOR};

mod settings;

/// A model row's id starts with this, then the model (`openai:gpt-4o`).
const MODEL: &str = "model:";
/// The row of a provider that lists no model: this, then the provider.
const PROVIDER: &str = "provider:";
/// The link to the settings of the model in use.
const SETTINGS: &str = "settings";
/// The provider sub-screen's rows.
const API_KEY: &str = "api-key";
const BASE_URL: &str = "base-url";
const STRICT_TOOLS: &str = "strict-tools";
const ENGINE: &str = "engine";
/// An engine picker row's id starts with this, then `auto` or the engine.
const ENGINE_CHOICE: &str = "engine:";
const AUTO: &str = "auto";
/// The link to what is known of the model in use's engine and limits.
const LIMITS: &str = "limits";

#[derive(Debug)]
enum ModelListState {
    Loading,
    /// Bare model names for this provider (no `provider:` prefix).
    Loaded(Vec<String>),
    Error(String),
}

/// One provider's live model-list fetch. The fetch is aborted on drop, so
/// closing the sheet cancels requests in flight.
#[derive(Debug)]
struct ProviderEntry {
    provider: ProviderName,
    state: Arc<Mutex<ModelListState>>,
    fetch: Option<tokio::task::JoinHandle<()>>,
}

impl Drop for ProviderEntry {
    fn drop(&mut self) {
        if let Some(fetch) = self.fetch.take() {
            fetch.abort();
        }
    }
}

/// The sub-screen open over the list.
#[derive(Debug)]
enum Sub {
    /// A provider's details (`ctrl+e`).
    Provider(ProviderName, Sheet),
    /// The sampling settings of this model.
    Settings(ModelRef, Sheet),
    /// A provider's engine picker, over its details.
    Engine(ProviderName, Sheet),
    /// What is known of the model in use's engine and limits (read-only):
    /// read from config on each refresh, unless the facts were given.
    Limits(Sheet, Option<agent::model_facts::ModelFacts>),
}

#[derive(Debug)]
pub(crate) struct ModelSheet {
    providers: Vec<ProviderEntry>,
    list: Sheet,
    sub: Option<Sub>,
}

impl ModelSheet {
    pub(crate) fn new(cfg: &Config) -> Self {
        let providers = cfg
            .provider_names()
            .into_iter()
            .map(|provider| {
                let state = Arc::new(Mutex::new(ModelListState::Loading));
                let fetch = spawn_models_fetch(Arc::clone(&state), &provider, cfg);
                ProviderEntry {
                    provider,
                    state,
                    fetch,
                }
            })
            .collect();
        Self::with_providers(providers, cfg)
    }

    /// A sheet whose model lists are already in, with no fetch spawned: for
    /// tests (and the screenshot harness) that need the loaded shape without
    /// a network or a runtime. Providers absent from `models` list none.
    #[cfg(test)]
    pub(crate) fn with_loaded_models(cfg: &Config, models: &[(ProviderName, Vec<String>)]) -> Self {
        let providers = cfg
            .provider_names()
            .into_iter()
            .map(|provider| {
                let loaded = models
                    .iter()
                    .find(|(listed, _)| *listed == provider)
                    .map(|(_, ids)| ids.clone())
                    .unwrap_or_default();
                ProviderEntry {
                    provider,
                    state: Arc::new(Mutex::new(ModelListState::Loaded(loaded))),
                    fetch: None,
                }
            })
            .collect();
        Self::with_providers(providers, cfg)
    }

    /// A sheet whose model lists are still loading, with no fetch spawned:
    /// a test lands them with [`Self::arrive`].
    #[cfg(test)]
    pub(crate) fn loading(cfg: &Config) -> Self {
        let providers = cfg
            .provider_names()
            .into_iter()
            .map(|provider| ProviderEntry {
                provider,
                state: Arc::new(Mutex::new(ModelListState::Loading)),
                fetch: None,
            })
            .collect();
        Self::with_providers(providers, cfg)
    }

    /// `provider`'s list came in with `models`, as a fetch writes it: the
    /// rows are not read again here, only on the next refresh.
    #[cfg(test)]
    pub(crate) fn arrive(&self, provider: &ProviderName, models: &[&str]) {
        if let Some(entry) = self.providers.iter().find(|e| e.provider == *provider) {
            *entry.state.lock().unwrap_or_else(PoisonError::into_inner) =
                ModelListState::Loaded(models.iter().map(ToString::to_string).collect());
        }
    }

    /// `provider`'s list failed with `message`, as a fetch reports it.
    #[cfg(test)]
    pub(crate) fn fail(&mut self, provider: &ProviderName, message: &str, cfg: &Config) {
        if let Some(entry) = self.providers.iter().find(|e| e.provider == *provider) {
            *entry.state.lock().unwrap_or_else(PoisonError::into_inner) =
                ModelListState::Error(message.to_string());
        }
        self.refresh_list(cfg);
    }

    /// `provider`'s details alone (API key, base URL, strict tool calls, the
    /// engine picker under them), with no model list fetched: what the
    /// Providers tab opens from one of its rows. [`Self::details_open`] turns
    /// false when `esc` goes back out of them.
    pub(crate) fn provider_details(provider: ProviderName, cfg: &Config) -> Self {
        let mut sheet = Self::with_providers(Vec::new(), cfg);
        sheet.open_provider(provider, cfg);
        sheet
    }

    /// Whether a sub-screen (a provider's details, its engine picker, the
    /// model's settings or limits) is open over the list.
    pub(crate) fn details_open(&self) -> bool {
        self.sub.is_some()
    }

    /// Open focused on the model in use.
    fn with_providers(providers: Vec<ProviderEntry>, cfg: &Config) -> Self {
        let mut list = Sheet::new("Model", Scope::Saved, Vec::new()).editing_provider();
        list.set_empty("no providers yet: add one in the Providers tab", false);
        let mut sheet = Self {
            providers,
            list,
            sub: None,
        };
        sheet.refresh_list(cfg);
        if let Some(model) = &cfg.model {
            sheet.list.set_focus(&model_id(model));
        }
        sheet
    }

    /// Every provider's group as its fetch and `cfg` stand now.
    fn refresh_list(&mut self, cfg: &Config) {
        let mut rows = Vec::new();
        for entry in &self.providers {
            let provider = &entry.provider;
            let group = &provider_name(provider);
            let note = provider_note(provider, cfg);
            let state = entry.state.lock().unwrap_or_else(PoisonError::into_inner);
            let (words, failed) = match &*state {
                ModelListState::Loaded(models) if !models.is_empty() => {
                    for bare in models {
                        let reference = ModelRef::new(provider.clone(), bare.clone());
                        let chosen = cfg.is_active_model(&reference);
                        let mut row = Row::choice(&model_id(&reference), bare, chosen)
                            .in_group(group)
                            .detail(&note);
                        if chosen {
                            row = row.describe("in use");
                        }
                        rows.push(row);
                    }
                    // The settings are the model in use's: linked from its
                    // provider's group.
                    if let Some(model) = cfg.model.as_ref().filter(|m| m.provider == *provider) {
                        rows.push(
                            Row::link(SETTINGS, "Model settings", &model.id)
                                .in_group(group)
                                .detail(
                                    "Temperature, max tokens and the rest, for the model in use.",
                                ),
                        );
                        rows.push(
                            Row::link(LIMITS, "Engine and limits", &limits_summary(model, cfg))
                                .in_group(group)
                                .detail(
                                    "The server behind the model and its limits, each with where it came from.",
                                ),
                        );
                    }
                    continue;
                }
                ModelListState::Loaded(_) => ("no models".to_string(), false),
                ModelListState::Loading => ("loading models…".to_string(), false),
                ModelListState::Error(message) => (message.clone(), true),
            };
            let mut row = Row::link(&provider_id(provider), "Provider", &words)
                .in_group(group)
                .detail(&note);
            if failed {
                row = row.failing();
            }
            rows.push(row);
        }
        self.list.set_rows(rows);
    }

    /// The provider row `id` belongs to.
    fn provider_of(id: &str, cfg: &Config) -> Option<ProviderName> {
        if let Some(model) = id.strip_prefix(MODEL) {
            model.parse::<ModelRef>().ok().map(|model| model.provider)
        } else if let Some(name) = id.strip_prefix(PROVIDER) {
            ProviderName::new(name).ok()
        } else if id == SETTINGS {
            cfg.model.as_ref().map(|model| model.provider.clone())
        } else {
            None
        }
    }

    /// The rows the palette lists for the Model tab (§9.13): every
    /// provider's details, then the model in use's settings. Their ids
    /// name the sub-screen they sit in ([`Self::focus`] opens it). The
    /// model list itself is fetched live, so it is not among them.
    pub(crate) fn palette_rows(cfg: &Config) -> Vec<Row> {
        let mut rows = Vec::new();
        for provider in cfg.provider_names() {
            for row in provider_rows(&provider, cfg) {
                let id = format!("{}/{}", provider_id(&provider), row.id);
                rows.push(Row { id, ..row }.describe(&provider_name(&provider)));
            }
        }
        if let Some(model) = &cfg.model {
            for row in settings::rows(model, cfg) {
                let id = format!("{SETTINGS}/{}", row.id);
                rows.push(Row { id, ..row }.describe(&model.id));
            }
        }
        rows
    }

    /// Focus row `id`. A [palette row](Self::palette_rows) opens the
    /// sub-screen it sits in first; any other id is the list's.
    pub(crate) fn focus(&mut self, id: &str, cfg: &Config) {
        let settings_row = id
            .strip_prefix(SETTINGS)
            .and_then(|rest| rest.strip_prefix('/'));
        let provider_row = id
            .split_once('/')
            .filter(|(screen, _)| screen.starts_with(PROVIDER))
            .and_then(|(screen, row)| Some((Self::provider_of(screen, cfg)?, row)));
        let row = if let Some(row) = settings_row {
            self.open_settings(cfg);
            row
        } else if let Some((provider, row)) = provider_row {
            self.open_provider(provider, cfg);
            row
        } else {
            self.list.set_focus(id);
            return;
        };
        if self.sub.is_some() {
            self.sheet_mut().set_focus(row);
        }
    }

    /// Open the model in use's settings over the list.
    fn open_settings(&mut self, cfg: &Config) {
        if let Some(model) = cfg.model.clone() {
            let title = format!("{} settings", model.id);
            let sheet = Sheet::new(&title, Scope::Saved, settings::rows(&model, cfg)).going_back();
            self.sub = Some(Sub::Settings(model, sheet));
        }
    }

    /// Open `provider`'s details over the list.
    fn open_provider(&mut self, provider: ProviderName, cfg: &Config) {
        let title = format!("{} provider", provider_name(&provider));
        let sheet = Sheet::new(&title, Scope::Saved, provider_rows(&provider, cfg)).going_back();
        self.sub = Some(Sub::Provider(provider, sheet));
    }

    /// Open `provider`'s engine picker over its details.
    fn open_engine(&mut self, provider: ProviderName, cfg: &Config) {
        let title = format!("{} engine", provider_name(&provider));
        let mut sheet = Sheet::new(&title, Scope::Saved, engine_rows(&provider, cfg)).going_back();
        sheet.set_focus(&engine_choice_id(cfg.provider_engine(&provider)));
        self.sub = Some(Sub::Engine(provider, sheet));
    }

    /// Open what is known of the model in use's engine and limits.
    fn open_limits(&mut self, cfg: &Config) {
        if let Some(model) = &cfg.model {
            let facts = agent::model_facts::ModelFacts::for_model(model, cfg);
            self.sub = Some(Sub::Limits(limits_sheet(model, &facts), None));
        }
    }

    /// The sheet with `facts` open for the model in use: for the goldens,
    /// which show facts no endpoint here could report.
    #[cfg(test)]
    pub(crate) fn showing_limits(cfg: &Config, facts: &agent::model_facts::ModelFacts) -> Self {
        let mut sheet = Self::with_loaded_models(cfg, &[]);
        if let Some(model) = &cfg.model {
            sheet.sub = Some(Sub::Limits(limits_sheet(model, facts), Some(*facts)));
        }
        sheet
    }

    /// Choose `row` in `provider`'s engine picker: save it to the provider
    /// section, and an empty base URL takes the engine's usual address.
    fn save_engine(
        &mut self,
        provider: &ProviderName,
        row: &str,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> PanelAction {
        let Some(name) = row.strip_prefix(ENGINE_CHOICE) else {
            return PanelAction::None;
        };
        let engine = if name == AUTO {
            None
        } else {
            match name.parse::<Engine>() {
                Ok(engine) => Some(engine),
                Err(_) => return PanelAction::None,
            }
        };
        // Whether the base URL is empty is the merged config's answer, the
        // one the person sees: a project's base URL is not overwritten in the
        // global file behind it.
        let preset = engine
            .filter(|_| cfg.provider_base_url(provider).is_none())
            .zip(cfg.protocol_of(provider))
            .and_then(|(engine, protocol)| {
                agent::providers::engine::preset_base_url(engine, protocol)
            });
        super::apply_config_change(cfg, global_cfg, writer, |c| {
            let section = c.providers.entry(provider.clone()).or_default();
            section.engine = engine.map(EngineChoice::Named);
            if let Some(url) = preset {
                section.base_url = Some(url.to_string());
            }
        });
        self.refetch(provider, cfg);
        self.open_provider(provider.clone(), cfg);
        self.sheet_mut().set_focus(ENGINE);
        PanelAction::ReloadConfig
    }

    /// Restart one provider's model-list fetch after its details changed: a
    /// new key or base URL can change which models are listed.
    fn refetch(&mut self, provider: &ProviderName, cfg: &Config) {
        if let Some(entry) = self
            .providers
            .iter_mut()
            .find(|entry| entry.provider == *provider)
        {
            if let Some(old) = entry.fetch.take() {
                old.abort();
            }
            *entry.state.lock().unwrap_or_else(PoisonError::into_inner) = ModelListState::Loading;
            entry.fetch = spawn_models_fetch(Arc::clone(&entry.state), provider, cfg);
        }
    }

    /// Enter in a provider field: an empty key keeps the one saved (it is
    /// never cleared by accident); an empty base URL clears the override.
    fn save_provider_field(
        &mut self,
        provider: &ProviderName,
        row: &str,
        value: &str,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> PanelAction {
        let value = value.trim().to_string();
        match row {
            API_KEY if value.is_empty() => return PanelAction::None,
            API_KEY if cfg.keyring_unavailable() => {
                // Nothing is stored: a key is never written anywhere but the
                // keyring.
                return PanelAction::Message(cfg.keyring_unavailable_note(provider));
            }
            API_KEY => {
                // A provider with no protocol could not have its mark saved,
                // so its key would sit in the keyring and never be fetched.
                if let Err(error) = agent::credentials::ensure_recordable(cfg, provider) {
                    return PanelAction::Message(format!(
                        "Could not save the API key for {provider}: {error}."
                    ));
                }
                // Writing the keyring may block (a Keychain prompt, an unlock
                // dialog): this is a settings save, a place the credential
                // store allows it. The keyring first: a key is never written anywhere else, and
                // when it cannot be written nothing changes and the sheet stays
                // open with the reason.
                let key = agent::credentials::SecretString::from(value.clone());
                if let Err(error) = agent::credentials::write_provider_key(
                    writer.credentials().as_ref(),
                    provider,
                    Some(&key),
                ) {
                    if matches!(error, agent::credentials::CredentialError::Unavailable(_)) {
                        // Now known: the row says so and the next edit is refused
                        // up front.
                        Arc::make_mut(cfg).set_keyring_unavailable(true);
                        Arc::make_mut(global_cfg).set_keyring_unavailable(true);
                    }
                    return PanelAction::Message(format!(
                        "Could not save the API key for {provider}: {error}. \
                         It was not saved anywhere."
                    ));
                }
                super::apply_config_change(cfg, global_cfg, writer, |c| {
                    c.apply_key_change(
                        provider,
                        Some(agent::credentials::SecretString::from(value.clone())),
                    );
                });
            }
            BASE_URL => super::apply_config_change(cfg, global_cfg, writer, |c| {
                c.providers.entry(provider.clone()).or_default().base_url =
                    (!value.is_empty()).then(|| value.clone());
            }),
            _ => return PanelAction::None,
        }
        self.refetch(provider, cfg);
        // The running agent takes the new details at once, so a 401 clears
        // without a restart.
        PanelAction::ReloadConfig
    }

    /// Enter on `Strict tool calls`: save the other value explicitly; the
    /// agent rebuilds the provider on reload.
    fn toggle_strict_tools(
        provider: &ProviderName,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> PanelAction {
        let on = !strict_tools(provider, cfg);
        super::apply_config_change(cfg, global_cfg, writer, |c| {
            c.providers
                .entry(provider.clone())
                .or_default()
                .constrain_tools = Some(on);
        });
        PanelAction::ReloadConfig
    }
}

/// A model row's id.
fn model_id(model: &ModelRef) -> String {
    format!("{MODEL}{model}")
}

/// The id of the row a provider without models shows.
fn provider_id(provider: &ProviderName) -> String {
    format!("{PROVIDER}{provider}")
}

/// How a provider's group and screens are titled: the name the user gave it.
/// The two legacy names keep their capitalised labels until the Model tab
/// groups by configured provider.
fn provider_name(provider: &ProviderName) -> String {
    match provider.legacy_protocol() {
        Some(BackendProtocol::Anthropic) => "Anthropic".to_string(),
        Some(BackendProtocol::OpenAi) => "OpenAI".to_string(),
        None => provider.to_string(),
    }
}

/// Whether the provider speaks the `OpenAI` protocol: the one with strict tool
/// calls. A protocol is the provider's setting, never read from its name.
fn is_openai(provider: &ProviderName, cfg: &Config) -> bool {
    cfg.protocol_of(provider) == Some(BackendProtocol::OpenAi)
}

/// Whether `provider`'s tool calls are constrained to their schemas: the
/// saved choice, else the default for its endpoint.
fn strict_tools(provider: &ProviderName, cfg: &Config) -> bool {
    let custom_endpoint = cfg.provider_base_url(provider).is_some();
    cfg.constrain_tools(provider)
        .unwrap_or_else(|| agent::providers::strict_tools_default(custom_endpoint))
}

/// A provider's rows' detail line: what `ctrl+e` edits, as it stands.
pub(super) fn provider_note(provider: &ProviderName, cfg: &Config) -> String {
    let base_url = cfg
        .provider_base_url(provider)
        .unwrap_or_else(|| Unset::Default(None).render());
    let key = if cfg.api_key(provider).is_some() {
        "API key set"
    } else if cfg.keyring_unavailable() {
        "keyring unavailable"
    } else {
        "no API key"
    };
    let mut facts = vec![format!("base URL {base_url}"), key.to_string()];
    // The Anthropic protocol has no strict tool calls.
    if is_openai(provider, cfg) {
        let calls = if strict_tools(provider, cfg) {
            "strict"
        } else {
            "native"
        };
        facts.push(format!("{calls} tool calls"));
    }
    format!("Provider  {}", facts.join(FACT_SEPARATOR))
}

/// The provider sub-screen's rows. A stored key shows only that it is set,
/// never its value or length, and is typed fresh.
fn provider_rows(provider: &ProviderName, cfg: &Config) -> Vec<Row> {
    let unavailable = cfg.keyring_unavailable();
    let key = if cfg.api_key(provider).is_some() {
        Unset::Secret
    } else if unavailable {
        Unset::KeyringUnavailable
    } else {
        Unset::NotSet
    };
    let key_row = Row::value(API_KEY, "API key", None, key).secret();
    let key_row = if unavailable {
        // Without a keyring a key cannot be kept: say where one can come from.
        let row = key_row.detail(&cfg.keyring_unavailable_note(provider));
        if cfg.api_key(provider).is_some() {
            row
        } else {
            row.failing()
        }
    } else {
        key_row.detail("Typed fresh and never shown; saving it empty keeps the saved key.")
    };
    let mut rows = vec![
        key_row,
        Row::value(
            BASE_URL,
            "Base URL",
            cfg.provider_base_url(provider).as_deref(),
            Unset::Default(None),
        )
        .detail("Any server speaking this provider's protocol; empty is the provider's own."),
    ];
    if is_openai(provider, cfg) {
        rows.push(
            Row::toggle(
                STRICT_TOOLS,
                "Strict tool calls",
                strict_tools(provider, cfg),
            )
            .detail("Constrain each tool call to its schema; off sends native tool calls."),
        );
    }
    rows.push(
        Row::link(ENGINE, "Engine", &engine_words(cfg.provider_engine(provider))).detail(
            "The server behind the base URL: auto detects it from its answers; naming one skips detection.",
        ),
    );
    rows
}

/// A provider's engine as the picker names it: `auto`, or the engine.
fn engine_words(choice: EngineChoice) -> String {
    choice
        .named()
        .map_or_else(|| AUTO.to_string(), |engine| engine.label().to_string())
}

/// The picker row id of `choice`.
fn engine_choice_id(choice: EngineChoice) -> String {
    let name = choice.named().map_or(AUTO, Engine::as_str);
    format!("{ENGINE_CHOICE}{name}")
}

/// The engine picker's rows: `auto`, then every engine lulu knows, each with
/// the address it is usually on when this provider's protocol is its own.
fn engine_rows(provider: &ProviderName, cfg: &Config) -> Vec<Row> {
    let chosen = cfg.provider_engine(provider);
    let mut rows = vec![Row::choice(
        &engine_choice_id(EngineChoice::Auto),
        AUTO,
        chosen == EngineChoice::Auto,
    )
    .detail("Detect the engine from the server's own answers when the model loads.")];
    // Only the engines that serve this provider's protocol.
    let Some(protocol) = cfg.protocol_of(provider) else {
        return rows;
    };
    for engine in Engine::ALL
        .into_iter()
        .filter(|engine| agent::providers::engine::serves(*engine, protocol))
    {
        let choice = EngineChoice::Named(engine);
        let row = Row::choice(&engine_choice_id(choice), engine.label(), chosen == choice);
        let row = match agent::providers::engine::preset_base_url(engine, protocol) {
            Some(url) => row
                .aside(url)
                .detail(&format!("Skip detection; an empty base URL takes {url}.")),
            None => row.detail("Skip detection."),
        };
        rows.push(row);
    }
    rows
}

/// What is known of `model`'s engine and limits, a fact each, in the words
/// `/status` and ACP's `/settings` use.
fn limits_rows(model: &ModelRef, cfg: &Config) -> Vec<Row> {
    fact_rows(&agent::model_facts::ModelFacts::for_model(model, cfg))
}

/// The read-only sheet of `facts` about `model`.
fn limits_sheet(model: &ModelRef, facts: &agent::model_facts::ModelFacts) -> Sheet {
    let title = format!("{} engine and limits", model.id);
    Sheet::new(&title, Scope::ReadOnly, fact_rows(facts))
        .read_only()
        .going_back()
}

/// `facts`, a row each, in the shared words.
fn fact_rows(facts: &agent::model_facts::ModelFacts) -> Vec<Row> {
    agent::present::model_fact_rows(facts)
        .into_iter()
        .map(|fact| {
            Row::fact(
                &format!("{LIMITS}/{}", fact.field),
                &fact.field,
                Some(&fact.value),
            )
        })
        .collect()
}

/// The `Engine and limits` link's value: the engine and the window.
fn limits_summary(model: &ModelRef, cfg: &Config) -> String {
    agent::present::model_fact_summary(&agent::model_facts::ModelFacts::for_model(model, cfg))
}

impl SheetOwner for ModelSheet {
    fn sheet(&self) -> &Sheet {
        match &self.sub {
            Some(
                Sub::Provider(_, sheet)
                | Sub::Settings(_, sheet)
                | Sub::Engine(_, sheet)
                | Sub::Limits(sheet, _),
            ) => sheet,
            None => &self.list,
        }
    }

    fn sheet_mut(&mut self) -> &mut Sheet {
        match &mut self.sub {
            Some(
                Sub::Provider(_, sheet)
                | Sub::Settings(_, sheet)
                | Sub::Engine(_, sheet)
                | Sub::Limits(sheet, _),
            ) => sheet,
            None => &mut self.list,
        }
    }

    fn refresh(&mut self, cfg: &Config, _global_cfg: &Config) {
        self.refresh_list(cfg);
        match &mut self.sub {
            Some(Sub::Provider(provider, sheet)) => sheet.set_rows(provider_rows(provider, cfg)),
            Some(Sub::Settings(model, sheet)) => sheet.set_rows(settings::rows(model, cfg)),
            Some(Sub::Engine(provider, sheet)) => sheet.set_rows(engine_rows(provider, cfg)),
            Some(Sub::Limits(sheet, None)) => {
                if let Some(model) = &cfg.model {
                    sheet.set_rows(limits_rows(model, cfg));
                }
            }
            Some(Sub::Limits(_, Some(_))) | None => {}
        }
    }

    fn answer(
        &mut self,
        event: SheetEvent,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> PanelAction {
        let action = match (&self.sub, event) {
            (_, SheetEvent::Close) => return PanelAction::Close,
            // The engine picker sits over its provider's details.
            (Some(Sub::Engine(provider, _)), SheetEvent::Back) => {
                let provider = provider.clone();
                self.open_provider(provider, cfg);
                self.sheet_mut().set_focus(ENGINE);
                PanelAction::None
            }
            (Some(_), SheetEvent::Back) => {
                self.sub = None;
                PanelAction::None
            }
            (Some(Sub::Provider(provider, _)), SheetEvent::Open(row)) if row == ENGINE => {
                let provider = provider.clone();
                self.open_engine(provider, cfg);
                PanelAction::None
            }
            (Some(Sub::Engine(provider, _)), SheetEvent::Choose(row)) => {
                let provider = provider.clone();
                self.save_engine(&provider, &row, cfg, global_cfg, writer)
            }
            (Some(Sub::Provider(provider, _)), SheetEvent::Save { row, value }) => {
                let provider = provider.clone();
                self.save_provider_field(&provider, &row, &value, cfg, global_cfg, writer)
            }
            (Some(Sub::Provider(provider, _)), SheetEvent::Toggle(row)) if row == STRICT_TOOLS => {
                Self::toggle_strict_tools(&provider.clone(), cfg, global_cfg, writer)
            }
            (Some(Sub::Settings(model, _)), SheetEvent::Save { row, value }) => {
                settings::save(&model.clone(), &row, &value, cfg, global_cfg, writer)
            }
            (None, SheetEvent::Choose(row)) => row
                .strip_prefix(MODEL)
                .and_then(|model| model.parse::<ModelRef>().ok())
                .map_or(PanelAction::None, PanelAction::SwapModel),
            (None, SheetEvent::Details) => {
                let focused = self.list.focused().map(|row| row.id.clone());
                if let Some(provider) = focused.and_then(|id| Self::provider_of(&id, cfg)) {
                    self.open_provider(provider, cfg);
                }
                PanelAction::None
            }
            (None, SheetEvent::Open(row)) if row == SETTINGS => {
                self.open_settings(cfg);
                PanelAction::None
            }
            (None, SheetEvent::Open(row)) if row == LIMITS => {
                self.open_limits(cfg);
                PanelAction::None
            }
            (None, SheetEvent::Open(row)) => {
                if let Some(provider) = Self::provider_of(&row, cfg) {
                    self.open_provider(provider, cfg);
                }
                PanelAction::None
            }
            _ => PanelAction::None,
        };
        self.refresh(cfg, global_cfg);
        action
    }
}

/// How long the sheet waits for a provider's model list before reporting a
/// timeout. Interactive budget, deliberately short: the user is looking at
/// the row it would fill.
const MODEL_LIST_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(8);

/// Spawn the live model-list fetch for one provider, writing bare model names
/// into `state`. Returns `None` (and sets the error) when the official cloud
/// has no API key, so the fetch never starts; a custom `base_url` may be
/// keyless and is always asked.
fn spawn_models_fetch(
    state: Arc<Mutex<ModelListState>>,
    provider: &ProviderName,
    cfg: &Config,
) -> Option<tokio::task::JoinHandle<()>> {
    spawn_models_fetch_within(state, provider, cfg, MODEL_LIST_TIMEOUT)
}

/// [`spawn_models_fetch`] with an explicit deadline, so a test can exercise the
/// timeout branch without waiting the interactive budget.
fn spawn_models_fetch_within(
    state: Arc<Mutex<ModelListState>>,
    provider: &ProviderName,
    cfg: &Config,
    timeout: std::time::Duration,
) -> Option<tokio::task::JoinHandle<()>> {
    if agent::providers::resolver::api_key_missing(provider, cfg) {
        let words = if cfg.keyring_unavailable() {
            cfg.keyring_unavailable_note(provider)
        } else {
            "No API key: ctrl+e to add one.".to_string()
        };
        *state.lock().unwrap_or_else(PoisonError::into_inner) = ModelListState::Error(words);
        return None;
    }
    let cfg = cfg.clone();
    let provider = provider.clone();
    Some(tokio::spawn(async move {
        // The sheet is interactive, so it needs a deadline the transport does
        // not give it; the helper explains a timeout in terms of the endpoint.
        let next = match agent::providers::resolver::list_models(&provider, &cfg, timeout).await {
            Ok(ids) => ModelListState::Loaded(ids),
            Err(message) => ModelListState::Error(message),
        };
        if let Ok(mut guard) = state.lock() {
            *guard = next;
        }
    }))
}

#[cfg(test)]
mod tests;
