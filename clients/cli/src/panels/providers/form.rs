//! The provider form (§9.12, Settings › Providers): one provider's fields,
//! for a new provider (held until `Create provider`) or an existing one (each
//! field saved on `enter`), with the protocol and engine pickers under it.
//!
//! The Providers tab opens it from a row and from `Add provider`; the Model
//! tab's `ctrl+e` opens it too. It saves through `apply_config_change` and the
//! OS keyring: a key is written to the keyring first and recorded in the file
//! only as a mark, so a keyring that refuses leaves everything as it was.

use std::sync::Arc;

use agent::config::{BackendProtocol, Config, ProviderName};
use agent::config_writer::ConfigWriter;
use agent::credentials::{provider_account, SecretString};
use agent::model::{Engine, EngineChoice};
use agent::provider_ops::connection_test::Test;
use agent::provider_ops::{self, Created, Effect, NameCheck, NewProvider, Settled};

use crate::format::Unset;
use crate::panels::sheet::{Row, Scope, Sheet, SheetEvent};
use crate::panels::{PanelAction, SettingsTab};

mod connection_test;

/// The form's row ids.
pub(crate) const NAME: &str = "name";
pub(crate) const PROTOCOL: &str = "protocol";
pub(crate) const BASE_URL: &str = "base-url";
pub(crate) const API_KEY: &str = "api-key";
pub(crate) const API_KEY_ENV: &str = "api-key-env";
pub(crate) const STRICT_TOOLS: &str = "strict-tools";
pub(crate) const ENGINE: &str = "engine";
pub(crate) const TEST_CONNECTION: &str = "test-connection";
const CREATE: &str = "create";
pub(crate) const DELETE: &str = "delete";
/// A protocol picker row's id starts with this, then the protocol.
const PROTOCOL_CHOICE: &str = "protocol:";
/// An engine picker row's id starts with this, then `auto` or the engine.
const ENGINE_CHOICE: &str = "engine:";
const AUTO: &str = "auto";

/// What the owner of the form does after an answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Outcome {
    /// The form stays open.
    Stay,
    /// `esc` left it.
    Left,
    /// A new provider was created: the form is done and the list focuses it.
    Created(ProviderName),
    /// The provider was deleted: the form is done.
    Deleted,
}

/// A form's answer to a sheet event.
#[derive(Debug)]
pub(crate) struct Answer {
    pub(crate) action: PanelAction,
    pub(crate) outcome: Outcome,
}

impl Answer {
    fn stay(action: PanelAction) -> Self {
        Self {
            action,
            outcome: Outcome::Stay,
        }
    }
}

#[derive(Debug)]
enum Mode {
    New(NewProvider),
    Edit(ProviderName),
}

/// A picker over the form.
#[derive(Debug)]
enum Sub {
    Protocol(Sheet),
    Engine(Sheet),
}

#[derive(Debug)]
pub(crate) struct ProviderForm {
    mode: Mode,
    form: Sheet,
    sub: Option<Sub>,
    /// The tab the trail names when it is not the one the form sits on.
    trail_tab: Option<SettingsTab>,
    /// A key is being written to the OS keyring off the event loop: the key
    /// row says so and the form changes nothing until it answers.
    saving: bool,
    /// `Test connection`: the server asked for its models, and its answer.
    test: Test,
}

/// What the form shows, from a draft or from the config.
struct View {
    name: Option<String>,
    protocol: Option<BackendProtocol>,
    base_url: Option<String>,
    key_set: bool,
    /// The variable the key in use comes from now (an existing provider's
    /// `api_key_env`, set), and whether a key is held beside it: that one is
    /// then not the key in use.
    from_variable: Option<String>,
    key_held: bool,
    /// The `api_key_env` as the file spells it (it may be no valid name).
    key_env: Option<String>,
    /// A project config took the key away: its file and what it changed, as a
    /// phrase (sanitised). The key and the variable are not used here.
    withheld: Option<String>,
    /// The withheld provider has a key to lose: only then is the key row a
    /// warning.
    key_lost: bool,
    /// The keyring's key for this provider was found and not used: why.
    refused: Option<agent::credentials::KeyRefusal>,
    strict: bool,
    engine: EngineChoice,
}

impl ProviderForm {
    /// The form of a provider that does not exist yet.
    pub(crate) fn new_provider(cfg: &Config) -> Self {
        let mode = Mode::New(NewProvider::default());
        let mut form =
            Sheet::new("New provider", Scope::Saved, rows(&mode, cfg, false)).going_back();
        form.set_focus(NAME);
        Self {
            mode,
            form,
            sub: None,
            trail_tab: None,
            saving: false,
            test: Test::default(),
        }
    }

    /// The form of the configured provider `provider`.
    pub(crate) fn edit(provider: ProviderName, cfg: &Config) -> Self {
        let mode = Mode::Edit(provider);
        let form = Sheet::new(&title(&mode), Scope::Saved, rows(&mode, cfg, false)).going_back();
        Self {
            mode,
            form,
            sub: None,
            trail_tab: None,
            saving: false,
            test: Test::default(),
        }
    }

    /// Name `tab` in the trail of the form and its pickers: opened from the
    /// Model tab it still reads `Settings › Providers › Groq`.
    pub(crate) fn under_tab(mut self, tab: SettingsTab) -> Self {
        self.form = self.form.under_tab(tab);
        self.trail_tab = Some(tab);
        self
    }

    /// The provider being edited (`None` for a new one).
    pub(crate) fn provider(&self) -> Option<&ProviderName> {
        match &self.mode {
            Mode::Edit(provider) => Some(provider),
            Mode::New(_) => None,
        }
    }

    /// Whether the edited provider is no longer configured (deleted or renamed
    /// elsewhere): the form has nothing to show.
    pub(crate) fn gone(&self, cfg: &Config) -> bool {
        self.provider()
            .is_some_and(|provider| !cfg.providers.contains_key(provider))
    }

    pub(crate) fn sheet(&self) -> &Sheet {
        match &self.sub {
            Some(Sub::Protocol(sheet) | Sub::Engine(sheet)) => sheet,
            None => &self.form,
        }
    }

    pub(crate) fn sheet_mut(&mut self) -> &mut Sheet {
        match &mut self.sub {
            Some(Sub::Protocol(sheet) | Sub::Engine(sheet)) => sheet,
            None => &mut self.form,
        }
    }

    /// Read the rows again as `cfg` stands now.
    pub(crate) fn refresh(&mut self, cfg: &Config) {
        self.form.set_title(&title(&self.mode));
        // While a key is written the hint row offers no edit: nothing changes
        // until the keyring answers.
        self.form.set_busy(self.saving);
        let mut form_rows = rows(&self.mode, cfg, self.saving);
        self.show_test(&mut form_rows);
        self.form.set_rows(form_rows);
        match (&mut self.sub, &self.mode) {
            (Some(Sub::Protocol(sheet)), mode) => {
                let chosen = view(mode, cfg).protocol;
                sheet.set_rows(protocol_rows(chosen));
            }
            (Some(Sub::Engine(sheet)), mode) => {
                let view = view(mode, cfg);
                sheet.set_rows(engine_rows(view.protocol, view.engine));
            }
            (None, _) => {}
        }
    }

    /// The key write this form started ended as `settled` says: the key row
    /// stops saying `saving…`, and a creation that went through is the form's
    /// outcome. A write that was another form's (this one was left, and
    /// another opened) is none of its business.
    pub(crate) fn settle(&mut self, settled: &Settled) -> Outcome {
        let current = match &self.mode {
            Mode::Edit(provider) => Some(provider),
            Mode::New(draft) => draft.name.as_ref(),
        };
        // A rename's last word names the provider as the form may know it by
        // either name: it follows the first as soon as the config has it.
        let mine = current == Some(&settled.provider)
            || (current.is_some() && current == settled.renamed_to.as_ref());
        if !mine {
            return Outcome::Stay;
        }
        if let (Mode::Edit(provider), Some(renamed)) = (&mut self.mode, &settled.renamed_to) {
            provider.clone_from(renamed);
        }
        if settled.step_left {
            return Outcome::Stay;
        }
        self.saving = false;
        // The key it asked with may be another one now.
        self.test.forget();
        if settled.created {
            Outcome::Created(settled.provider.clone())
        } else if settled.deleted {
            Outcome::Deleted
        } else {
            Outcome::Stay
        }
    }

    fn open_protocol(&mut self, cfg: &Config) {
        let chosen = view(&self.mode, cfg).protocol;
        let mut sheet = Sheet::new("Protocol", Scope::Saved, protocol_rows(chosen))
            .going_back()
            .beneath(&[&title(&self.mode)]);
        if let Some(tab) = self.trail_tab {
            sheet = sheet.under_tab(tab);
        }
        if let Some(protocol) = chosen {
            sheet.set_focus(&protocol_choice_id(protocol));
        }
        self.sub = Some(Sub::Protocol(sheet));
    }

    fn open_engine(&mut self, cfg: &Config) {
        let view = view(&self.mode, cfg);
        let mut sheet = Sheet::new(
            "Engine",
            Scope::Saved,
            engine_rows(view.protocol, view.engine),
        )
        .going_back()
        .beneath(&[&title(&self.mode)]);
        if let Some(tab) = self.trail_tab {
            sheet = sheet.under_tab(tab);
        }
        sheet.set_focus(&engine_choice_id(view.engine));
        self.sub = Some(Sub::Engine(sheet));
    }

    /// Answer `event`. The form's own state and the config move as the event
    /// says; the rows are read again after.
    pub(crate) fn answer(
        &mut self,
        event: SheetEvent,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> Answer {
        // What the test asked about is changing: its answer no longer holds.
        if matches!(
            &event,
            SheetEvent::Save { .. } | SheetEvent::Choose(_) | SheetEvent::Toggle(_)
        ) {
            self.test.forget();
        }
        let answer = match (&self.sub, event) {
            (_, SheetEvent::Close) => Answer::stay(PanelAction::Close),
            (Some(_), SheetEvent::Back) => {
                self.sub = None;
                Answer::stay(PanelAction::None)
            }
            (None, SheetEvent::Back) => Answer {
                action: PanelAction::None,
                outcome: Outcome::Left,
            },
            // A key is being written: nothing else changes until the keyring
            // answers (the run loop refuses these keys before they get here).
            _ if self.saving => Answer::stay(PanelAction::None),
            (Some(Sub::Protocol(_)), SheetEvent::Choose(row)) => {
                let action = row
                    .strip_prefix(PROTOCOL_CHOICE)
                    .and_then(|name| name.parse::<BackendProtocol>().ok())
                    .map_or(PanelAction::None, |protocol| {
                        self.sub = None;
                        self.set_protocol(protocol, cfg, global_cfg, writer)
                    });
                Answer::stay(action)
            }
            (Some(Sub::Engine(_)), SheetEvent::Choose(row)) => {
                let action = parse_engine_choice(&row).map_or(PanelAction::None, |engine| {
                    self.sub = None;
                    self.set_engine(engine, cfg, global_cfg, writer)
                });
                Answer::stay(action)
            }
            (None, SheetEvent::Open(row)) if row == PROTOCOL => {
                self.open_protocol(cfg);
                Answer::stay(PanelAction::None)
            }
            (None, SheetEvent::Open(row)) if row == ENGINE => {
                self.open_engine(cfg);
                Answer::stay(PanelAction::None)
            }
            (None, SheetEvent::Toggle(row)) if row == STRICT_TOOLS => {
                Answer::stay(self.toggle_strict_tools(cfg, global_cfg, writer))
            }
            (None, SheetEvent::Save { row, value }) => {
                Answer::stay(self.save_field(&row, &value, cfg, global_cfg, writer))
            }
            (None, SheetEvent::Run(row)) if row == TEST_CONNECTION => {
                Answer::stay(self.run_test(cfg))
            }
            (None, SheetEvent::Run(row)) if row == CREATE => self.create(cfg, global_cfg, writer),
            (None, SheetEvent::Run(row)) if row == DELETE => self.delete(cfg, global_cfg, writer),
            _ => Answer::stay(PanelAction::None),
        };
        self.refresh(cfg);
        answer
    }

    /// A protocol chosen: a new provider keeps it in its draft; an existing one
    /// saves it, and an engine that does not serve it goes back to `auto`.
    fn set_protocol(
        &mut self,
        protocol: BackendProtocol,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> PanelAction {
        match &mut self.mode {
            Mode::New(draft) => {
                draft.set_protocol(protocol);
                PanelAction::None
            }
            Mode::Edit(provider) => {
                let provider = provider.clone();
                let effect =
                    provider_ops::set_protocol(&provider, protocol, cfg, global_cfg, writer);
                self.started(effect)
            }
        }
    }

    /// An engine chosen; one chosen with an empty base URL fills it with the
    /// engine's usual address.
    fn set_engine(
        &mut self,
        choice: EngineChoice,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> PanelAction {
        match &mut self.mode {
            Mode::New(draft) => {
                draft.set_engine(choice);
                PanelAction::None
            }
            Mode::Edit(provider) => {
                let provider = provider.clone();
                let effect = provider_ops::set_engine(&provider, choice, cfg, global_cfg, writer);
                self.started(effect)
            }
        }
    }

    fn toggle_strict_tools(
        &mut self,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> PanelAction {
        match &mut self.mode {
            Mode::New(draft) => {
                draft.toggle_strict_tools();
                PanelAction::None
            }
            Mode::Edit(provider) => {
                let provider = provider.clone();
                let effect = provider_ops::toggle_strict_tools(&provider, cfg, global_cfg, writer);
                self.started(effect)
            }
        }
    }

    /// `enter` in the field editor: the field's new text.
    fn save_field(
        &mut self,
        row: &str,
        value: &str,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> PanelAction {
        let value = value.trim();
        match row {
            NAME => self.save_name(value, cfg, global_cfg, writer),
            BASE_URL => self.save_base_url(value, cfg, global_cfg, writer),
            API_KEY => self.save_key(value, cfg, global_cfg),
            API_KEY_ENV => self.save_key_env(value, cfg, global_cfg, writer),
            _ => PanelAction::None,
        }
    }

    fn save_name(
        &mut self,
        value: &str,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> PanelAction {
        let name = match provider_ops::check_name(value, self.provider(), cfg, global_cfg) {
            NameCheck::Free(name) => name,
            NameCheck::Same => return PanelAction::None,
            NameCheck::Refused(words) => return PanelAction::Message(words),
        };
        match &mut self.mode {
            Mode::New(draft) => {
                draft.name = Some(name);
                PanelAction::None
            }
            Mode::Edit(old) => {
                let old = old.clone();
                let effect = provider_ops::rename_provider(&old, name, cfg, global_cfg, writer);
                // A rename done at once names the form's provider anew.
                if let Effect::Renamed { to, .. } = &effect {
                    self.mode = Mode::Edit(to.clone());
                }
                self.started(effect)
            }
        }
    }

    fn save_base_url(
        &mut self,
        value: &str,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> PanelAction {
        let named = match &self.mode {
            Mode::New(draft) => draft.name.clone(),
            Mode::Edit(provider) => Some(provider.clone()),
        };
        if let Err(message) = provider_ops::check_base_url(named.as_ref(), value, cfg) {
            return PanelAction::Message(message);
        }
        let value = (!value.is_empty()).then(|| value.to_string());
        match &mut self.mode {
            Mode::New(draft) => {
                draft.base_url = value;
                PanelAction::None
            }
            Mode::Edit(provider) => {
                let provider = provider.clone();
                let effect = provider_ops::set_base_url(&provider, value, cfg, global_cfg, writer);
                self.started(effect)
            }
        }
    }

    /// An empty key keeps the saved one (never cleared by accident). A key goes
    /// to the OS keyring first, off the event loop (a `KeyJob`); when it
    /// cannot be written nothing changes and the sheet stays open with the
    /// reason.
    fn save_key(&mut self, value: &str, cfg: &Config, global_cfg: &Config) -> PanelAction {
        if value.is_empty() {
            return PanelAction::None;
        }
        let named = match &self.mode {
            Mode::New(draft) => draft.name.clone(),
            Mode::Edit(provider) => Some(provider.clone()),
        };
        if let Some(words) = provider_ops::keyring_refusal(named.as_ref(), cfg) {
            return PanelAction::Message(words);
        }
        let key = SecretString::from(value.to_string());
        match &mut self.mode {
            Mode::New(draft) => {
                draft.key = Some(key);
                PanelAction::None
            }
            Mode::Edit(provider) => {
                let effect = provider_ops::save_key(provider, key, cfg, global_cfg);
                self.started(effect)
            }
        }
    }

    /// The variable the key is read from: a valid name (or empty, to clear it).
    /// Only the name is saved, in the config file; the value is never read here.
    fn save_key_env(
        &mut self,
        value: &str,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> PanelAction {
        let value = match provider_ops::check_key_variable(value) {
            Ok(value) => value,
            Err(words) => return PanelAction::Message(words),
        };
        match &mut self.mode {
            Mode::New(draft) => {
                draft.key_env = value;
                PanelAction::None
            }
            Mode::Edit(provider) => {
                let provider = provider.clone();
                let effect =
                    provider_ops::set_key_variable(&provider, value, cfg, global_cfg, writer);
                self.started(effect)
            }
        }
    }

    /// `Create provider`: validate the draft, write the key to the keyring,
    /// then the provider's section.
    fn create(
        &mut self,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> Answer {
        let Mode::New(draft) = &self.mode else {
            return Answer::stay(PanelAction::None);
        };
        let Created { effect, created } =
            provider_ops::create_provider(draft, cfg, global_cfg, writer);
        Answer {
            action: self.started(effect),
            outcome: created.map_or(Outcome::Stay, Outcome::Created),
        }
    }

    fn delete(
        &mut self,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> Answer {
        let Mode::Edit(provider) = &self.mode else {
            return Answer::stay(PanelAction::None);
        };
        let provider = provider.clone();
        let (effect, deleted) = provider_ops::delete_provider(&provider, cfg, global_cfg, writer);
        Answer {
            action: self.started(effect),
            outcome: if deleted {
                Outcome::Deleted
            } else {
                Outcome::Stay
            },
        }
    }

    /// The panel action of `effect`. A key written (or a provider with a saved
    /// key renamed, re-pointed or deleted, the same steps in the same order)
    /// is a job off the event loop: the form says `saving…` until the keyring
    /// answers.
    fn started(&mut self, effect: Effect) -> PanelAction {
        if matches!(effect, Effect::WriteKey(_)) {
            self.saving = true;
        }
        PanelAction::from(effect)
    }
}

/// The form's title: the provider's name, or `New provider`.
fn title(mode: &Mode) -> String {
    match mode {
        Mode::New(_) => "New provider".to_string(),
        Mode::Edit(provider) => provider.to_string(),
    }
}

/// Whether the provider speaks the `OpenAI` protocol: the one with strict tool
/// calls. A protocol is the provider's setting, never read from its name.
fn is_openai(protocol: Option<BackendProtocol>) -> bool {
    protocol == Some(BackendProtocol::OpenAi)
}

/// How the form reads an environment variable: the process's, or a test's own.
pub(crate) type EnvReader<'a> = &'a dyn Fn(&str) -> Option<String>;

/// The process's environment.
fn process_env(var: &str) -> Option<String> {
    std::env::var(var).ok()
}

fn view(mode: &Mode, cfg: &Config) -> View {
    view_in(mode, cfg, &process_env)
}

/// [`view`] reading variables through `env`.
fn view_in(mode: &Mode, cfg: &Config, env: EnvReader) -> View {
    match mode {
        Mode::New(draft) => View {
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
            strict: draft.strict.unwrap_or_else(|| {
                agent::providers::strict_tools_default(draft.base_url.is_some())
            }),
            engine: draft.engine,
        },
        Mode::Edit(provider) => View {
            name: Some(provider.to_string()),
            protocol: cfg.protocol_of(provider),
            base_url: cfg.provider_base_url(provider),
            key_set: cfg.api_key(provider).is_some(),
            from_variable: cfg.key_from_variable_in(provider, env).map(str::to_string),
            key_held: cfg.resolved_keys.contains_key(provider),
            key_env: cfg
                .providers
                .get(provider)
                .and_then(|section| section.api_key_env.clone()),
            withheld: cfg.key_withheld(provider).map(|withheld| {
                let words = format!(
                    "{} changes the {}",
                    crate::sanitize::path_text(&withheld.file),
                    agent::boot_keys::settings_words(&withheld.changed)
                );
                crate::sanitize::sanitize_text(&words).into_owned()
            }),
            key_lost: cfg.key_withheld_in_use_in(provider, env).is_some(),
            refused: cfg.refused_keys.get(provider).copied(),
            strict: provider_ops::strict_tools(provider, cfg),
            engine: cfg.provider_engine(provider),
        },
    }
}

/// The form's rows. The provider is `provider` for the notes about its key;
/// `saving` says its key is being written, which the key row shows.
fn rows(mode: &Mode, cfg: &Config, saving: bool) -> Vec<Row> {
    rows_in(mode, cfg, saving, &process_env)
}

/// [`rows`] reading variables through `env`.
fn rows_in(mode: &Mode, cfg: &Config, saving: bool, env: EnvReader) -> Vec<Row> {
    let view = view_in(mode, cfg, env);
    let creating = matches!(mode, Mode::New(_));
    let provider_for_notes = match mode {
        Mode::Edit(provider) => ProviderName::new(provider.as_str()).ok(),
        Mode::New(draft) => draft
            .name
            .clone()
            .or_else(|| ProviderName::new("this provider").ok()),
    };
    let unavailable = cfg.keyring_unavailable();
    let key = if saving {
        Unset::Saving
    } else if view.key_set {
        Unset::Secret
    } else if unavailable {
        Unset::KeyringUnavailable
    } else {
        Unset::NotSet
    };
    let key_row = Row::value(API_KEY, "API key", None, key).secret();
    let key_row = if unavailable {
        // Without a keyring a key cannot be kept: say where one can come from.
        let note = provider_for_notes
            .as_ref()
            .map(|provider| cfg.keyring_unavailable_note(provider))
            .unwrap_or_default();
        let row = key_row.detail(&note);
        if view.key_set {
            row
        } else {
            row.failing()
        }
    } else if creating {
        let account = view
            .name
            .as_deref()
            .map_or_else(|| "provider:<name>".to_string(), provider_account);
        key_row.detail(&format!(
            "Typed fresh; a saved key is never shown. Saved to the OS keyring as {account}, never to config.yaml."
        ))
    } else {
        key_row
            .detail("Typed fresh; a saved key is never shown. Saving it empty keeps the saved key.")
    };
    // A key a project config took away is not used here, though one is saved:
    // the row would otherwise say only `not set`.
    let key_row = match (&view.withheld, view.key_lost) {
        (Some(words), true) => key_row
            .detail(&format!(
                "Not used in this project: {words}. A key is used only with the address your \
                 own config gives; set the address here, or give this project a provider of \
                 its own."
            ))
            .failing(),
        _ => key_row,
    };
    // A saved key the keyring's entry says is for another address (or that cannot
    // be read) is not used either: say why, where the person is looking.
    let key_row = match view.refused {
        Some(refusal) if !view.key_set => key_row
            .detail(match refusal {
                agent::credentials::KeyRefusal::OtherAddress => {
                    "The saved key was entered for another address, so it is not used; enter \
                     it again."
                }
                agent::credentials::KeyRefusal::Unreadable => {
                    "The saved key could not be read, so it is not used; enter it again."
                }
                agent::credentials::KeyRefusal::NewerLulu => {
                    "The saved key was written by a newer lulu, so it is not used; update \
                     lulu, or enter it again."
                }
            })
            .failing(),
        _ => key_row,
    };
    // A set variable is the key in use, whatever else is saved: say so, never the
    // value.
    let key_row = match (&view.from_variable, saving) {
        (Some(variable), false) => variable_key_row(variable, view.key_held),
        _ => key_row,
    };
    // A provider with no cloud of its own has no default address: it needs one.
    let has_cloud = match (&view.name, view.protocol) {
        (Some(name), Some(protocol)) => {
            ProviderName::new(name)
                .ok()
                .and_then(|name| name.legacy_protocol())
                == Some(protocol)
        }
        _ => false,
    };
    let base_url_unset = if has_cloud {
        Unset::Default(None)
    } else {
        Unset::NotSet
    };
    let mut rows = vec![
        Row::value(NAME, "Name", view.name.as_deref(), Unset::NotSet).detail(if creating {
            "What you pick this provider by: letters, digits, spaces, `.`, `_` and `-`."
        } else {
            "Renaming moves its key, its models, its saved effort and the model in use with it."
        }),
        Row::link(PROTOCOL, "Protocol", protocol_words(view.protocol))
            .detail("The wire protocol of the server: OpenAI's or Anthropic's."),
        Row::value(
            BASE_URL,
            "Base URL",
            view.base_url.as_deref(),
            base_url_unset,
        )
        .detail("Any server speaking this provider's protocol; empty is the protocol's own."),
        key_row,
        key_env_row(&view),
    ];
    if is_openai(view.protocol) {
        rows.push(
            Row::toggle(STRICT_TOOLS, "Strict tool calls", view.strict)
                .detail("Constrain each tool call to its schema; off sends native tool calls."),
        );
    }
    let engine_row = Row::link(ENGINE, "Engine", &engine_words(view.engine)).detail(
        "The server behind the base URL: auto detects it from its answers; naming one skips detection.",
    );
    rows.push(
        match provider_ops::engine_without_address(
            view.engine,
            view.protocol,
            view.base_url.as_deref(),
        ) {
            Some(words) => engine_row.detail(&words).failing(),
            None => engine_row,
        },
    );
    rows.push(
        Row::action(TEST_CONNECTION, "Test connection", false)
            .detail("Asks the server for its models with this key and address; nothing is saved."),
    );
    match mode {
        Mode::New(_) => rows.push(
            Row::action(CREATE, "Create provider", false)
                .detail("Writes the provider to config.yaml and its key to the OS keyring.")
                .set_apart(),
        ),
        Mode::Edit(provider) => rows.push(
            Row::action(DELETE, "Delete this provider", true)
                .asking(&format!("Delete provider {provider}"))
                .noting(&provider_ops::delete_consequence(provider, cfg)),
        ),
    }
    rows
}

/// The API key row while the set variable `variable` is the key in use: it says
/// so (`from $NAME`, or `overridden by $NAME` when a key is saved beside it), never
/// the value.
pub(crate) fn variable_key_row(variable: &str, held: bool) -> Row {
    let (words, detail) = if held {
        (
            format!("overridden by ${variable}"),
            format!(
                "A key saved here is kept, but the set variable ${variable} is the key in use \
                 while it is set."
            ),
        )
    } else {
        (
            format!("from ${variable}"),
            format!(
                "The key is the value of ${variable} (never shown). A key saved here is kept \
                 and used when the variable is not set."
            ),
        )
    };
    Row::value(API_KEY, "API key", Some(&words), Unset::NotSet)
        .secret()
        .detail(&detail)
}

/// The `API key variable` row: the NAME of the variable the key is read from
/// (plain text, not secret: only the name is ever saved).
fn key_env_row(view: &View) -> Row {
    let shown = view
        .key_env
        .as_deref()
        .map(|name| crate::sanitize::sanitize_text(name).into_owned());
    let valid = view
        .key_env
        .as_deref()
        .is_none_or(agent::config::is_key_variable_name);
    let withheld = view.withheld.as_ref().map(|words| {
        format!(
            "Not used in this project: {words}, so the variable is not read here until your own \
             config gives the address. Only the name is saved, in your own config file."
        )
    });
    let detail = if let (true, Some(words)) = (valid, withheld.as_deref()) {
        words
    } else if valid {
        "Read the key from this environment variable when it is set; it wins over the keyring. \
         Only the name is saved."
    } else {
        "Not a usable variable name (letters, digits and `_`, not starting with a digit, not a \
         system variable such as PATH or HOME): it is ignored."
    };
    let row = Row::value(
        API_KEY_ENV,
        "API key variable",
        shown.as_deref(),
        Unset::NotSet,
    )
    .detail(detail);
    if valid {
        row
    } else {
        row.failing()
    }
}

/// The rows of `provider`'s form, for the palette.
pub(crate) fn rows_for(provider: &ProviderName, cfg: &Config) -> Vec<Row> {
    rows(&Mode::Edit(provider.clone()), cfg, false)
}

/// [`rows_for`] reading variables through `env`, so a test can set one without
/// touching the process's environment.
#[cfg(test)]
pub(crate) fn rows_for_in(provider: &ProviderName, cfg: &Config, env: EnvReader) -> Vec<Row> {
    rows_in(&Mode::Edit(provider.clone()), cfg, false, env)
}

fn protocol_words(protocol: Option<BackendProtocol>) -> &'static str {
    protocol.map_or("none", BackendProtocol::config_str)
}

fn protocol_choice_id(protocol: BackendProtocol) -> String {
    format!("{PROTOCOL_CHOICE}{}", protocol.config_str())
}

/// The protocol picker: every protocol, each with what speaks it.
fn protocol_rows(chosen: Option<BackendProtocol>) -> Vec<Row> {
    BackendProtocol::ALL
        .into_iter()
        .map(|protocol| {
            let detail = match protocol {
                BackendProtocol::OpenAi => {
                    "OpenAI, and the servers that copy its API: Ollama, llama.cpp, vLLM, LM Studio, OpenRouter, Groq."
                }
                BackendProtocol::Anthropic => "Anthropic, and the servers that copy its API.",
            };
            Row::choice(
                &protocol_choice_id(protocol),
                protocol.config_str(),
                chosen == Some(protocol),
            )
            .detail(detail)
        })
        .collect()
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

fn parse_engine_choice(row: &str) -> Option<EngineChoice> {
    let name = row.strip_prefix(ENGINE_CHOICE)?;
    if name == AUTO {
        return Some(EngineChoice::Auto);
    }
    name.parse::<Engine>().ok().map(EngineChoice::Named)
}

/// The engine picker's rows: `auto`, then every engine that serves the
/// provider's protocol, each with the address it is usually on.
pub(crate) fn engine_rows(protocol: Option<BackendProtocol>, chosen: EngineChoice) -> Vec<Row> {
    let mut rows = vec![Row::choice(
        &engine_choice_id(EngineChoice::Auto),
        AUTO,
        chosen == EngineChoice::Auto,
    )
    .detail("Detect the engine from the server's own answers when the model loads.")];
    let Some(protocol) = protocol else {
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
