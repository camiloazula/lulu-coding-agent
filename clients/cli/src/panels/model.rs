//! The model page of the settings sheet (§10 `/model`, Settings › Model):
//! each provider is a group listing its models, one choose-one list across
//! them, and two sub-screens: a provider's details (`ctrl+e` on any of its
//! rows: API key, base URL, strict tool calls) and the sampling settings of
//! the model in use (the `Model settings` link).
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

use agent::config::{Config, ModelRef, Provider};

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
    provider: Provider,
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
    Provider(Provider, Sheet),
    /// The sampling settings of this model.
    Settings(ModelRef, Sheet),
}

#[derive(Debug)]
pub(crate) struct ModelSheet {
    providers: Vec<ProviderEntry>,
    list: Sheet,
    sub: Option<Sub>,
}

impl ModelSheet {
    pub(crate) fn new(cfg: &Config) -> Self {
        let providers = Provider::ALL
            .into_iter()
            .map(|provider| {
                let state = Arc::new(Mutex::new(ModelListState::Loading));
                let fetch = spawn_models_fetch(Arc::clone(&state), provider, cfg);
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
    pub(crate) fn with_loaded_models(cfg: &Config, models: &[(Provider, Vec<String>)]) -> Self {
        let providers = Provider::ALL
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
        let providers = Provider::ALL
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
    pub(crate) fn arrive(&self, provider: Provider, models: &[&str]) {
        if let Some(entry) = self.providers.iter().find(|e| e.provider == provider) {
            *entry.state.lock().unwrap_or_else(PoisonError::into_inner) =
                ModelListState::Loaded(models.iter().map(ToString::to_string).collect());
        }
    }

    /// `provider`'s list failed with `message`, as a fetch reports it.
    #[cfg(test)]
    pub(crate) fn fail(&mut self, provider: Provider, message: &str, cfg: &Config) {
        if let Some(entry) = self.providers.iter().find(|e| e.provider == provider) {
            *entry.state.lock().unwrap_or_else(PoisonError::into_inner) =
                ModelListState::Error(message.to_string());
        }
        self.refresh_list(cfg);
    }

    /// Open focused on the model in use.
    fn with_providers(providers: Vec<ProviderEntry>, cfg: &Config) -> Self {
        let list = Sheet::new("Model", Scope::Saved, Vec::new()).editing_provider();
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
            let provider = entry.provider;
            let group = provider_name(provider);
            let note = provider_note(provider, cfg);
            let state = entry.state.lock().unwrap_or_else(PoisonError::into_inner);
            let (words, failed) = match &*state {
                ModelListState::Loaded(models) if !models.is_empty() => {
                    for bare in models {
                        let reference = ModelRef::new(provider, bare.clone());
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
                    if let Some(model) = cfg.model.as_ref().filter(|m| m.provider == provider) {
                        rows.push(
                            Row::link(SETTINGS, "Model settings", &model.id)
                                .in_group(group)
                                .detail(
                                    "Temperature, max tokens and the rest, for the model in use.",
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
    fn provider_of(id: &str, cfg: &Config) -> Option<Provider> {
        if let Some(model) = id.strip_prefix(MODEL) {
            model.parse::<ModelRef>().ok().map(|model| model.provider)
        } else if let Some(name) = id.strip_prefix(PROVIDER) {
            Provider::ALL
                .into_iter()
                .find(|provider| provider.as_str() == name)
        } else if id == SETTINGS {
            cfg.model.as_ref().map(|model| model.provider)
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
        for provider in Provider::ALL {
            for row in provider_rows(provider, cfg) {
                let id = format!("{}/{}", provider_id(provider), row.id);
                rows.push(Row { id, ..row }.describe(provider_name(provider)));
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
    fn open_provider(&mut self, provider: Provider, cfg: &Config) {
        let title = format!("{} provider", provider_name(provider));
        let sheet = Sheet::new(&title, Scope::Saved, provider_rows(provider, cfg)).going_back();
        self.sub = Some(Sub::Provider(provider, sheet));
    }

    /// Restart one provider's model-list fetch after its details changed: a
    /// new key or base URL can change which models are listed.
    fn refetch(&mut self, provider: Provider, cfg: &Config) {
        if let Some(entry) = self
            .providers
            .iter_mut()
            .find(|entry| entry.provider == provider)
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
        provider: Provider,
        row: &str,
        value: &str,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> PanelAction {
        let value = value.trim().to_string();
        match row {
            API_KEY if value.is_empty() => return PanelAction::None,
            API_KEY => super::apply_config_change(cfg, global_cfg, writer, |c| {
                c.providers.entry(provider).or_default().api_key = Some(value.clone().into());
            }),
            BASE_URL => super::apply_config_change(cfg, global_cfg, writer, |c| {
                c.providers.entry(provider).or_default().base_url =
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
        provider: Provider,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> PanelAction {
        let on = !strict_tools(provider, cfg);
        super::apply_config_change(cfg, global_cfg, writer, |c| {
            c.providers.entry(provider).or_default().constrain_tools = Some(on);
        });
        PanelAction::ReloadConfig
    }
}

/// A model row's id.
fn model_id(model: &ModelRef) -> String {
    format!("{MODEL}{model}")
}

/// The id of the row a provider without models shows.
fn provider_id(provider: Provider) -> String {
    format!("{PROVIDER}{}", provider.as_str())
}

fn provider_name(provider: Provider) -> &'static str {
    match provider {
        Provider::Anthropic => "Anthropic",
        Provider::OpenAi => "OpenAI",
    }
}

/// Whether `provider`'s tool calls are constrained to their schemas: the
/// saved choice, else the default for its endpoint.
fn strict_tools(provider: Provider, cfg: &Config) -> bool {
    let custom_endpoint = cfg.provider_base_url(provider).is_some();
    cfg.constrain_tools(provider)
        .unwrap_or_else(|| agent::providers::strict_tools_default(custom_endpoint))
}

/// A provider's rows' detail line: what `ctrl+e` edits, as it stands.
fn provider_note(provider: Provider, cfg: &Config) -> String {
    let base_url = cfg
        .provider_base_url(provider)
        .unwrap_or_else(|| Unset::Default(None).render());
    let key = if cfg.api_key(provider).is_some() {
        "API key set"
    } else {
        "no API key"
    };
    let mut facts = vec![format!("base URL {base_url}"), key.to_string()];
    // The Anthropic protocol has no strict tool calls.
    if provider == Provider::OpenAi {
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
fn provider_rows(provider: Provider, cfg: &Config) -> Vec<Row> {
    let key = if cfg.api_key(provider).is_some() {
        Unset::Secret
    } else {
        Unset::NotSet
    };
    let mut rows = vec![
        Row::value(API_KEY, "API key", None, key)
            .secret()
            .detail("Typed fresh and never shown; saving it empty keeps the saved key."),
        Row::value(
            BASE_URL,
            "Base URL",
            cfg.provider_base_url(provider).as_deref(),
            Unset::Default(None),
        )
        .detail("Any server speaking this provider's protocol; empty is the provider's own."),
    ];
    if provider == Provider::OpenAi {
        rows.push(
            Row::toggle(
                STRICT_TOOLS,
                "Strict tool calls",
                strict_tools(provider, cfg),
            )
            .detail("Constrain each tool call to its schema; off sends native tool calls."),
        );
    }
    rows
}

impl SheetOwner for ModelSheet {
    fn sheet(&self) -> &Sheet {
        match &self.sub {
            Some(Sub::Provider(_, sheet) | Sub::Settings(_, sheet)) => sheet,
            None => &self.list,
        }
    }

    fn sheet_mut(&mut self) -> &mut Sheet {
        match &mut self.sub {
            Some(Sub::Provider(_, sheet) | Sub::Settings(_, sheet)) => sheet,
            None => &mut self.list,
        }
    }

    fn refresh(&mut self, cfg: &Config, _global_cfg: &Config) {
        self.refresh_list(cfg);
        match &mut self.sub {
            Some(Sub::Provider(provider, sheet)) => sheet.set_rows(provider_rows(*provider, cfg)),
            Some(Sub::Settings(model, sheet)) => sheet.set_rows(settings::rows(model, cfg)),
            None => {}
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
            (Some(_), SheetEvent::Back) => {
                self.sub = None;
                PanelAction::None
            }
            (Some(Sub::Provider(provider, _)), SheetEvent::Save { row, value }) => {
                let provider = *provider;
                self.save_provider_field(provider, &row, &value, cfg, global_cfg, writer)
            }
            (Some(Sub::Provider(provider, _)), SheetEvent::Toggle(row)) if row == STRICT_TOOLS => {
                Self::toggle_strict_tools(*provider, cfg, global_cfg, writer)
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
/// into `state`. Returns `None` (and sets the error) when the provider has
/// no API key, so the fetch never starts.
fn spawn_models_fetch(
    state: Arc<Mutex<ModelListState>>,
    provider: Provider,
    cfg: &Config,
) -> Option<tokio::task::JoinHandle<()>> {
    spawn_models_fetch_within(state, provider, cfg, MODEL_LIST_TIMEOUT)
}

/// [`spawn_models_fetch`] with an explicit deadline, so a test can exercise the
/// timeout branch without waiting the interactive budget.
fn spawn_models_fetch_within(
    state: Arc<Mutex<ModelListState>>,
    provider: Provider,
    cfg: &Config,
    timeout: std::time::Duration,
) -> Option<tokio::task::JoinHandle<()>> {
    if cfg.api_key(provider).is_none() {
        *state.lock().unwrap_or_else(PoisonError::into_inner) =
            ModelListState::Error("No API key: ctrl+e to add one.".to_string());
        return None;
    }
    let cfg = cfg.clone();
    Some(tokio::spawn(async move {
        // The sheet is interactive, so it needs a deadline the transport does
        // not give it; the helper explains a timeout in terms of the endpoint.
        let next = match agent::providers::resolver::list_models(provider, &cfg, timeout).await {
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
