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

use super::providers::form::{self, ProviderForm};
use super::providers::Settled;
use super::sheet::{Row, Scope, Sheet, SheetEvent, SheetOwner};
use super::PanelAction;
use crate::format::{Unset, FACT_SEPARATOR};
use agent::config::{BackendProtocol, Config, ModelRef, ProviderName};
use agent::config_writer::ConfigWriter;

mod settings;

/// A model row's id starts with this, then the model (`openai:gpt-4o`).
const MODEL: &str = "model:";
/// The row of a provider that lists no model: this, then the provider.
const PROVIDER: &str = "provider:";
/// The link to the settings of the model in use.
const SETTINGS: &str = "settings";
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
    /// A provider's form (`ctrl+e`).
    Provider(Box<ProviderForm>),
    /// The sampling settings of this model.
    Settings(ModelRef, Sheet),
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

    /// [`Self::with_loaded_models`], except that a provider the sheet would not
    /// ask for its list (no key to use, on the protocol's own cloud) says why, as
    /// the real fetch writes it.
    #[cfg(test)]
    pub(crate) fn with_unasked_lists(cfg: &Config, models: &[(ProviderName, Vec<String>)]) -> Self {
        let sheet = Self::with_loaded_models(cfg, models);
        for entry in &sheet.providers {
            if agent::providers::resolver::api_key_missing(&entry.provider, cfg) {
                let none = spawn_models_fetch(Arc::clone(&entry.state), &entry.provider, cfg);
                assert!(none.is_none(), "an unasked list spawns no fetch");
            }
        }
        let mut sheet = sheet;
        sheet.refresh_list(cfg);
        sheet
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
            let group = provider.as_str();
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
        } else if id == SETTINGS || id == LIMITS {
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
            for row in form::rows_for(&provider, cfg) {
                let id = format!("{}/{}", provider_id(&provider), row.id);
                rows.push(Row { id, ..row }.describe(provider.as_str()));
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

    /// Open `provider`'s form over the list.
    fn open_provider(&mut self, provider: ProviderName, cfg: &Config) {
        // The trail names where the settings live, whichever tab it was opened from.
        let form = ProviderForm::edit(provider, cfg).under_tab(super::SettingsTab::Providers);
        self.sub = Some(Sub::Provider(Box::new(form)));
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

    /// Keep the providers listed as `cfg` has them: one deleted or renamed
    /// elsewhere goes, one the config gained starts its model-list fetch.
    fn sync_providers(&mut self, cfg: &Config) {
        let names = cfg.provider_names();
        self.providers
            .retain(|entry| names.contains(&entry.provider));
        for name in names {
            if !self.providers.iter().any(|entry| entry.provider == name) {
                let state = Arc::new(Mutex::new(ModelListState::Loading));
                let fetch = spawn_models_fetch(Arc::clone(&state), &name, cfg);
                self.providers.push(ProviderEntry {
                    provider: name,
                    state,
                    fetch,
                });
            }
        }
        self.providers.sort_by(|a, b| a.provider.cmp(&b.provider));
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
}

/// A model row's id.
fn model_id(model: &ModelRef) -> String {
    format!("{MODEL}{model}")
}

/// The id of the row a provider without models shows.
fn provider_id(provider: &ProviderName) -> String {
    format!("{PROVIDER}{provider}")
}

/// Whether the provider speaks the `OpenAI` protocol: the one with strict tool
/// calls. A protocol is the provider's setting, never read from its name.
fn is_openai(provider: &ProviderName, cfg: &Config) -> bool {
    cfg.protocol_of(provider) == Some(BackendProtocol::OpenAi)
}

/// A provider's rows' detail line: what `ctrl+e` edits, as it stands.
pub(super) fn provider_note(provider: &ProviderName, cfg: &Config) -> String {
    let base_url = cfg
        .provider_base_url(provider)
        .unwrap_or_else(|| Unset::Default(None).render());
    let key = agent::present::provider_key_words(cfg, provider);
    let mut facts = vec![format!("base URL {base_url}"), key];
    // The Anthropic protocol has no strict tool calls.
    if is_openai(provider, cfg) {
        let calls = if agent::provider_ops::strict_tools(provider, cfg) {
            "strict"
        } else {
            "native"
        };
        facts.push(format!("{calls} tool calls"));
    }
    format!("Provider  {}", facts.join(FACT_SEPARATOR))
}

/// What is known of `model`'s engine and limits, a fact each, in the words
/// `/status` and ACP's `/settings` use.
fn limits_rows(model: &ModelRef, cfg: &Config) -> Vec<Row> {
    fact_rows(&agent::model_facts::ModelFacts::for_model(model, cfg))
}

/// The read-only sheet of `facts` about `model`.
fn limits_sheet(model: &ModelRef, facts: &agent::model_facts::ModelFacts) -> Sheet {
    Sheet::new(&limits_title(model), Scope::ReadOnly, fact_rows(facts))
        .read_only()
        .going_back()
}

/// The title of `model`'s `Engine and limits` sheet.
fn limits_title(model: &ModelRef) -> String {
    format!("{} engine and limits", model.id)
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
            Some(Sub::Provider(form)) => form.sheet(),
            Some(Sub::Settings(_, sheet) | Sub::Limits(sheet, _)) => sheet,
            None => &self.list,
        }
    }

    fn sheet_mut(&mut self) -> &mut Sheet {
        match &mut self.sub {
            Some(Sub::Provider(form)) => form.sheet_mut(),
            Some(Sub::Settings(_, sheet) | Sub::Limits(sheet, _)) => sheet,
            None => &mut self.list,
        }
    }

    fn refresh(&mut self, cfg: &Config, _global_cfg: &Config) {
        self.sync_providers(cfg);
        self.refresh_list(cfg);
        if matches!(&self.sub, Some(Sub::Provider(form)) if form.gone(cfg)) {
            self.sub = None;
        }
        match &mut self.sub {
            Some(Sub::Provider(form)) => form.refresh(cfg),
            Some(Sub::Settings(model, sheet)) => sheet.set_rows(settings::rows(model, cfg)),
            // The facts are the model in use's now, so the title names it too.
            Some(Sub::Limits(sheet, None)) => {
                if let Some(model) = &cfg.model {
                    sheet.set_title(&limits_title(model));
                    sheet.set_rows(limits_rows(model, cfg));
                }
            }
            Some(Sub::Limits(_, Some(_))) | None => {}
        }
    }

    fn key_write_settled(&mut self, settled: &Settled, cfg: &Config) {
        // A provider deleted from its form leaves it, as `esc` does.
        if let Some(Sub::Provider(form)) = &mut self.sub {
            if form.settle(settled) == form::Outcome::Deleted {
                self.sub = None;
            }
        }
        // A new key can change which models are listed.
        if settled.saved {
            self.refetch(&settled.provider, cfg);
        }
        if let Some(Sub::Provider(form)) = &mut self.sub {
            form.refresh(cfg);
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
            // A provider's form answers its own events, pickers included.
            (Some(Sub::Provider(_)), event) => {
                let Some(Sub::Provider(form)) = &mut self.sub else {
                    return PanelAction::None;
                };
                let provider = form.provider().cloned();
                let answer = form.answer(event, cfg, global_cfg, writer);
                if matches!(answer.outcome, form::Outcome::Left | form::Outcome::Deleted) {
                    self.sub = None;
                }
                // A new key or base URL can change which models are listed.
                if let (Some(provider), PanelAction::ReloadConfig) = (&provider, &answer.action) {
                    self.refetch(provider, cfg);
                }
                answer.action
            }
            (Some(_), SheetEvent::Back) => {
                self.sub = None;
                PanelAction::None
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
        } else if let Some(unused) = agent::present::KeyNotUsed::of(cfg, provider) {
            unused.line().to_string()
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
