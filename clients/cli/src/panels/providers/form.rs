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
use agent::model::{Engine, EngineChoice};
use agent::present::ActionWords;
use agent::provider_form::{
    self, engine_words, process_env, protocol_detail, protocol_words, EnvReader, Form, FormView,
    KeyField, KeyValue, AUTO, BASE_URL_DETAIL, CREATE_DETAIL, NAME_DETAIL, NAME_DETAIL_NEW,
    PROTOCOL_DETAIL, STRICT_DETAIL, TEST_DETAIL,
};
use agent::provider_ops::{self, Effect, KeyJobEnd};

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

impl From<provider_form::FormEnd> for Outcome {
    fn from(outcome: provider_form::FormEnd) -> Self {
        match outcome {
            provider_form::FormEnd::Stay => Self::Stay,
            provider_form::FormEnd::Created(provider) => Self::Created(provider),
            provider_form::FormEnd::Deleted => Self::Deleted,
        }
    }
}

/// A form's answer to a sheet event.
#[derive(Debug)]
pub(crate) struct FormAnswer {
    pub(crate) action: PanelAction,
    pub(crate) outcome: Outcome,
}

impl FormAnswer {
    fn stay(action: PanelAction) -> Self {
        Self {
            action,
            outcome: Outcome::Stay,
        }
    }
}

/// A picker over the form.
#[derive(Debug)]
enum FormPicker {
    Protocol(Sheet),
    Engine(Sheet),
}

#[derive(Debug)]
pub(crate) struct ProviderForm {
    /// The form without a screen: which provider, whether its key is being
    /// written, the connection test, and the rules of each field. The sheets
    /// below draw it.
    model: Form,
    form: Sheet,
    sub: Option<FormPicker>,
    /// The tab the trail names when it is not the one the form sits on.
    trail_tab: Option<SettingsTab>,
}

impl ProviderForm {
    /// The form of a provider that does not exist yet.
    pub(crate) fn new_provider(cfg: &Config) -> Self {
        let model = Form::new_provider();
        let mut form = Sheet::new(&model.title(), Scope::Saved, rows(&model, cfg)).going_back();
        form.set_focus(NAME);
        Self {
            model,
            form,
            sub: None,
            trail_tab: None,
        }
    }

    /// The form of the configured provider `provider`.
    pub(crate) fn edit(provider: ProviderName, cfg: &Config) -> Self {
        let model = Form::edit(provider);
        let form = Sheet::new(&model.title(), Scope::Saved, rows(&model, cfg)).going_back();
        Self {
            model,
            form,
            sub: None,
            trail_tab: None,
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
        self.model.provider()
    }

    /// Whether the edited provider is no longer configured (deleted or renamed
    /// elsewhere): the form has nothing to show.
    pub(crate) fn gone(&self, cfg: &Config) -> bool {
        self.model.gone(cfg)
    }

    pub(crate) fn sheet(&self) -> &Sheet {
        match &self.sub {
            Some(FormPicker::Protocol(sheet) | FormPicker::Engine(sheet)) => sheet,
            None => &self.form,
        }
    }

    pub(crate) fn sheet_mut(&mut self) -> &mut Sheet {
        match &mut self.sub {
            Some(FormPicker::Protocol(sheet) | FormPicker::Engine(sheet)) => sheet,
            None => &mut self.form,
        }
    }

    /// Read the rows again as `cfg` stands now.
    pub(crate) fn refresh(&mut self, cfg: &Config) {
        self.form.set_title(&self.model.title());
        // While a key is written the hint row offers no edit: nothing changes
        // until the keyring answers.
        self.form.set_busy(self.model.saving);
        let mut form_rows = rows(&self.model, cfg);
        connection_test::show_test(self.model.test.standing(), &mut form_rows);
        self.form.set_rows(form_rows);
        match &mut self.sub {
            Some(FormPicker::Protocol(sheet)) => {
                let chosen = self.model.view(cfg).protocol;
                sheet.set_rows(protocol_rows(chosen));
            }
            Some(FormPicker::Engine(sheet)) => {
                let view = self.model.view(cfg);
                sheet.set_rows(engine_rows(view.protocol, view.engine));
            }
            None => {}
        }
    }

    /// The key write this form started ended as `settled` says: the key row
    /// stops saying `saving…`, and a creation that went through is the form's
    /// outcome. A write that was another form's (this one was left, and
    /// another opened) is none of its business.
    pub(crate) fn settle(&mut self, settled: &KeyJobEnd) -> Outcome {
        self.model.settle(settled).into()
    }

    fn open_protocol(&mut self, cfg: &Config) {
        let chosen = self.model.view(cfg).protocol;
        let mut sheet = Sheet::new("Protocol", Scope::Saved, protocol_rows(chosen))
            .going_back()
            .beneath(&[&self.model.title()]);
        if let Some(tab) = self.trail_tab {
            sheet = sheet.under_tab(tab);
        }
        if let Some(protocol) = chosen {
            sheet.set_focus(&protocol_choice_id(protocol));
        }
        self.sub = Some(FormPicker::Protocol(sheet));
    }

    fn open_engine(&mut self, cfg: &Config) {
        let view = self.model.view(cfg);
        let mut sheet = Sheet::new(
            "Engine",
            Scope::Saved,
            engine_rows(view.protocol, view.engine),
        )
        .going_back()
        .beneath(&[&self.model.title()]);
        if let Some(tab) = self.trail_tab {
            sheet = sheet.under_tab(tab);
        }
        sheet.set_focus(&engine_choice_id(view.engine));
        self.sub = Some(FormPicker::Engine(sheet));
    }

    /// Answer `event`. The form's own state and the config move as the event
    /// says; the rows are read again after.
    pub(crate) fn answer(
        &mut self,
        event: SheetEvent,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> FormAnswer {
        // What the test asked about is changing: its answer no longer holds.
        if matches!(
            &event,
            SheetEvent::Save { .. } | SheetEvent::Choose(_) | SheetEvent::Toggle(_)
        ) {
            self.model.forget_test();
        }
        let answer = match (&self.sub, event) {
            (_, SheetEvent::Close) => FormAnswer::stay(PanelAction::Close),
            (Some(_), SheetEvent::Back) => {
                self.sub = None;
                FormAnswer::stay(PanelAction::None)
            }
            (None, SheetEvent::Back) => FormAnswer {
                action: PanelAction::None,
                outcome: Outcome::Left,
            },
            // A key is being written: nothing else changes until the keyring
            // answers (the run loop refuses these keys before they get here).
            _ if self.model.saving => FormAnswer::stay(PanelAction::None),
            (Some(FormPicker::Protocol(_)), SheetEvent::Choose(row)) => {
                let action = row
                    .strip_prefix(PROTOCOL_CHOICE)
                    .and_then(|name| name.parse::<BackendProtocol>().ok())
                    .map_or(PanelAction::None, |protocol| {
                        self.sub = None;
                        self.model
                            .set_protocol(protocol, cfg, global_cfg, writer)
                            .into()
                    });
                FormAnswer::stay(action)
            }
            (Some(FormPicker::Engine(_)), SheetEvent::Choose(row)) => {
                let action = parse_engine_choice(&row).map_or(PanelAction::None, |engine| {
                    self.sub = None;
                    self.model
                        .set_engine(engine, cfg, global_cfg, writer)
                        .into()
                });
                FormAnswer::stay(action)
            }
            (None, SheetEvent::Open(row)) if row == PROTOCOL => {
                self.open_protocol(cfg);
                FormAnswer::stay(PanelAction::None)
            }
            (None, SheetEvent::Open(row)) if row == ENGINE => {
                self.open_engine(cfg);
                FormAnswer::stay(PanelAction::None)
            }
            (None, SheetEvent::Toggle(row)) if row == STRICT_TOOLS => FormAnswer::stay(
                self.model
                    .toggle_strict_tools(cfg, global_cfg, writer)
                    .into(),
            ),
            (None, SheetEvent::Save { row, value }) => {
                FormAnswer::stay(self.save_field(&row, &value, cfg, global_cfg, writer))
            }
            // `enter` on `Test connection`: start a test, unless one runs. A
            // form that cannot say yet where to ask says what is missing.
            (None, SheetEvent::Run(row)) if row == TEST_CONNECTION => {
                FormAnswer::stay(self.model.run_test(cfg).into())
            }
            (None, SheetEvent::Run(row)) if row == CREATE => {
                let (effect, outcome) = self.model.create(cfg, global_cfg, writer);
                FormAnswer {
                    action: effect.into(),
                    outcome: outcome.into(),
                }
            }
            (None, SheetEvent::Run(row)) if row == DELETE => {
                let (effect, outcome) =
                    self.model.delete(cfg, global_cfg, writer, ActionWords::Tui);
                FormAnswer {
                    action: effect.into(),
                    outcome: outcome.into(),
                }
            }
            _ => FormAnswer::stay(PanelAction::None),
        };
        self.refresh(cfg);
        answer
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
        let effect = match row {
            NAME => self.model.save_name(value, cfg, global_cfg, writer),
            BASE_URL => self.model.save_base_url(value, cfg, global_cfg, writer),
            API_KEY => self.model.save_key(value, cfg, global_cfg),
            API_KEY_ENV => self.model.save_key_env(value, cfg, global_cfg, writer),
            _ => Effect::Nothing,
        };
        effect.into()
    }
}

/// The words of a key field's value as the sheet's `Unset` has them.
fn key_row(field: &KeyField) -> Row {
    let row = match &field.value {
        KeyValue::Words(words) => Row::value(API_KEY, "API key", Some(words), Unset::NotSet),
        KeyValue::Saving => Row::value(API_KEY, "API key", None, Unset::Saving),
        KeyValue::Secret => Row::value(API_KEY, "API key", None, Unset::Secret),
        KeyValue::KeyringUnavailable => {
            Row::value(API_KEY, "API key", None, Unset::KeyringUnavailable)
        }
        KeyValue::NotSet => Row::value(API_KEY, "API key", None, Unset::NotSet),
    }
    .secret()
    .detail(&field.detail);
    if field.failing {
        row.failing()
    } else {
        row
    }
}

/// The form's rows. The key row shows the key being written when the form is
/// saving it.
fn rows(form: &Form, cfg: &Config) -> Vec<Row> {
    rows_in(form, cfg, &process_env)
}

/// [`rows`] reading variables through `env`.
fn rows_in(form: &Form, cfg: &Config, env: EnvReader) -> Vec<Row> {
    let view = form.view_in(cfg, env);
    let creating = view.creating;
    let mut rows = vec![
        Row::value(NAME, "Name", view.name.as_deref(), Unset::NotSet).detail(if creating {
            NAME_DETAIL_NEW
        } else {
            NAME_DETAIL
        }),
        Row::link(PROTOCOL, "Protocol", protocol_words(view.protocol)).detail(PROTOCOL_DETAIL),
        Row::value(
            BASE_URL,
            "Base URL",
            view.base_url.as_deref(),
            view.base_url_unset(),
        )
        .detail(BASE_URL_DETAIL),
        key_row(&provider_form::key_field(&view, cfg, form.saving)),
        key_env_row(&view),
    ];
    if view.is_openai() {
        rows.push(
            Row::toggle(STRICT_TOOLS, "Strict tool calls", view.strict).detail(STRICT_DETAIL),
        );
    }
    let engine_row = Row::link(ENGINE, "Engine", &engine_words(view.engine));
    let (engine_detail, engine_failing) = provider_form::engine_field(&view);
    let engine_row = engine_row.detail(&engine_detail);
    rows.push(if engine_failing {
        engine_row.failing()
    } else {
        engine_row
    });
    rows.push(Row::action(TEST_CONNECTION, "Test connection", false).detail(TEST_DETAIL));
    match form.provider() {
        None => rows.push(
            Row::action(CREATE, "Create provider", false)
                .detail(CREATE_DETAIL)
                .set_apart(),
        ),
        Some(provider) => rows.push(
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
#[cfg(test)]
pub(crate) fn variable_key_row(variable: &str, held: bool) -> Row {
    key_row(&provider_form::variable_key_field(variable, held))
}

/// The `API key variable` row: the NAME of the variable the key is read from
/// (plain text, not secret: only the name is ever saved).
fn key_env_row(view: &FormView) -> Row {
    let field = provider_form::variable_field(view);
    let row = Row::value(
        API_KEY_ENV,
        "API key variable",
        field.shown.as_deref(),
        Unset::NotSet,
    )
    .detail(&field.detail);
    if field.failing {
        row.failing()
    } else {
        row
    }
}

/// The rows of `provider`'s form, for the palette.
pub(crate) fn rows_for(provider: &ProviderName, cfg: &Config) -> Vec<Row> {
    rows(&Form::edit(provider.clone()), cfg)
}

/// [`rows_for`] reading variables through `env`, so a test can set one without
/// touching the process's environment.
#[cfg(test)]
pub(crate) fn rows_for_in(provider: &ProviderName, cfg: &Config, env: EnvReader) -> Vec<Row> {
    rows_in(&Form::edit(provider.clone()), cfg, env)
}

fn protocol_choice_id(protocol: BackendProtocol) -> String {
    format!("{PROTOCOL_CHOICE}{}", protocol.config_str())
}

/// The protocol picker: every protocol, each with what speaks it.
fn protocol_rows(chosen_protocol: Option<BackendProtocol>) -> Vec<Row> {
    BackendProtocol::ALL
        .into_iter()
        .map(|protocol| {
            Row::choice(
                &protocol_choice_id(protocol),
                protocol.config_str(),
                chosen_protocol == Some(protocol),
            )
            .detail(protocol_detail(protocol))
        })
        .collect()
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
    provider_form::engine_options(protocol, chosen)
        .into_iter()
        .map(|option| {
            let row = Row::choice(
                &engine_choice_id(option.choice),
                &option.label,
                option.chosen,
            );
            let row = match option.aside {
                Some(url) => row.aside(url),
                None => row,
            };
            row.detail(&option.detail)
        })
        .collect()
}
