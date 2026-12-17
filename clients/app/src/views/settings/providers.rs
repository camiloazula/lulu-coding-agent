//! Settings › Providers (`app.md` §10, `tui.md` §9.12): the providers lulu
//! talks to as a list, and the form of the one chosen. Each field saves as you
//! leave it, through `agent::provider_form::Form` and `agent::provider_ops`;
//! the key goes to the OS keyring on a thread of its own, bound to the
//! address, and never to the file; Test connection answers on its own line;
//! Delete asks, and says what it does not undo.

mod form_shown;
mod providers_shown;

use std::time::Duration;

use agent::present::ActionWords;
use agent::provider_form::{Form, FormEnd};
use agent::provider_ops::connection_test::Test;
use agent::provider_ops::{not_yours_words, Effect, KeyJobEnd};
use agent::{BackendProtocol, ProviderName};
use gpui_kit::Context;

pub(super) use self::providers_shown::ProvidersShown;
use super::kit::Tone;
use super::SettingsSheet;

/// How often the window looks at a running test for its answer.
const POLL: Duration = Duration::from_millis(150);

/// The dropdown open under a field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum FieldMenu {
    Protocol,
    Engine,
}

/// What the Providers page keeps between draws.
#[derive(Default)]
pub(super) struct ProvidersPageState {
    /// The form of the provider chosen, or of the one being created.
    pub form: Option<Form>,
    /// Delete was pressed and is waiting to be confirmed.
    pub asking_delete: bool,
    pub menu: Option<FieldMenu>,
    /// The details of a failed test are showing under its pill.
    pub test_details_open: bool,
}

impl SettingsSheet {
    /// Providers was opened: rest on a provider when none is chosen.
    pub(super) fn enter_providers(&mut self, cx: &mut Context<Self>) {
        let config = self.backend.saver.config();
        let gone = self
            .providers
            .form
            .as_ref()
            .is_some_and(|form| form.gone(&config));
        if gone {
            self.providers.form = None;
        }
        if self.providers.form.is_none() {
            if let Some(first) = config.provider_names().into_iter().next() {
                self.select_provider(first, cx);
            }
        }
    }

    /// Show `provider`'s form.
    pub(super) fn select_provider(&mut self, provider: ProviderName, cx: &mut Context<Self>) {
        self.providers.form = Some(Form::edit(provider));
        self.providers.asking_delete = false;
        self.providers.test_details_open = false;
        self.providers.menu = None;
        self.resync_fields("p.");
        cx.notify();
    }

    /// Whether a new provider's form is up with something to lose, and if so
    /// whether the protocol it has so far is `OpenAI`'s: a draft is never
    /// replaced by landing on a row.
    pub(super) fn draft_speaks_openai(&self) -> Option<bool> {
        let form = self.providers.form.as_ref()?;
        form.provider()
            .is_none()
            .then(|| form.view(&self.backend.saver.config()).is_openai())
    }

    /// Show the form of a provider that speaks the `OpenAI` protocol (any
    /// provider, for `false`): the form up if it is of that kind, else the
    /// first provider of that kind. Nothing opens when the config has none,
    /// and a new provider's draft stays whatever it is (the search lists no
    /// row the draft does not draw).
    pub(super) fn open_provider_of_kind(&mut self, openai: bool, cx: &mut Context<Self>) {
        if self.draft_speaks_openai().is_some() {
            return;
        }
        let config = self.backend.saver.config();
        let fits = self
            .providers
            .form
            .as_ref()
            .is_some_and(|form| !openai || form.view(&config).is_openai());
        if fits {
            return;
        }
        let first = config
            .provider_names()
            .into_iter()
            .find(|provider| !openai || super::index::speaks_openai(&config, provider));
        if let Some(first) = first {
            self.select_provider(first, cx);
        }
    }

    fn add_provider(&mut self, cx: &mut Context<Self>) {
        self.providers.form = Some(Form::new_provider());
        self.providers.asking_delete = false;
        self.providers.test_details_open = false;
        self.providers.menu = None;
        self.resync_fields("p.");
        cx.notify();
    }

    /// The key write this page started ended as `settled` says.
    pub(super) fn key_settled(&mut self, settled: &KeyJobEnd, cx: &mut Context<Self>) {
        let Some(form) = self.providers.form.as_mut() else {
            return;
        };
        match form.settle(settled) {
            FormEnd::Stay => {}
            FormEnd::Created(name) => self.select_provider(name, cx),
            FormEnd::Deleted => {
                self.providers.form = None;
                self.providers.asking_delete = false;
                self.enter_providers(cx);
            }
        }
        // The keyring's answer may have changed what every field shows.
        self.resync_fields("p.");
        cx.notify();
    }

    /// A text field of the form was left holding `text`.
    pub(super) fn save_provider_field(&mut self, field: &str, text: &str, cx: &mut Context<Self>) {
        let saver = self.backend.saver.clone();
        let Some(form) = self.providers.form.as_mut() else {
            return;
        };
        let effect =
            match field {
                "name" => {
                    saver.with_docs(|cfg, global, writer| form.save_name(text, cfg, global, writer))
                }
                "url" => saver
                    .with_docs(|cfg, global, writer| form.save_base_url(text, cfg, global, writer)),
                "env" => saver
                    .with_docs(|cfg, global, writer| form.save_key_env(text, cfg, global, writer)),
                "key" => form.save_key(text, &saver.config(), &saver.global()),
                _ => return,
            };
        self.effect(effect, cx);
    }

    fn choose_protocol(&mut self, protocol: BackendProtocol, cx: &mut Context<Self>) {
        self.providers.menu = None;
        if self.refuse_while_busy(cx) {
            return;
        }
        let saver = self.backend.saver.clone();
        let Some(form) = self.providers.form.as_mut() else {
            return;
        };
        let effect =
            saver.with_docs(|cfg, global, writer| form.set_protocol(protocol, cfg, global, writer));
        self.resync_fields("p.");
        self.effect(effect, cx);
    }

    fn choose_engine(&mut self, choice: agent::model::EngineChoice, cx: &mut Context<Self>) {
        self.providers.menu = None;
        if self.refuse_while_busy(cx) {
            return;
        }
        let saver = self.backend.saver.clone();
        let Some(form) = self.providers.form.as_mut() else {
            return;
        };
        let effect =
            saver.with_docs(|cfg, global, writer| form.set_engine(choice, cfg, global, writer));
        self.resync_fields("p.");
        self.effect(effect, cx);
    }

    fn flip_strict(&mut self, cx: &mut Context<Self>) {
        if self.refuse_while_busy(cx) {
            return;
        }
        let saver = self.backend.saver.clone();
        let Some(form) = self.providers.form.as_mut() else {
            return;
        };
        let effect =
            saver.with_docs(|cfg, global, writer| form.toggle_strict_tools(cfg, global, writer));
        self.effect(effect, cx);
    }

    fn create_provider(&mut self, cx: &mut Context<Self>) {
        if self.refuse_while_busy(cx) {
            return;
        }
        let saver = self.backend.saver.clone();
        let Some(form) = self.providers.form.as_mut() else {
            return;
        };
        let (effect, outcome) =
            saver.with_docs(|cfg, global, writer| form.create(cfg, global, writer));
        if let FormEnd::Created(name) = outcome {
            self.select_provider(name, cx);
        }
        self.effect(effect, cx);
    }

    /// Delete was pressed: ask, saying what the deletion does not undo; a
    /// provider only the project declares is not the user's to delete.
    fn ask_delete(&mut self, cx: &mut Context<Self>) {
        let Some(provider) = self
            .providers
            .form
            .as_ref()
            .and_then(|form| form.provider().cloned())
        else {
            return;
        };
        if !self
            .backend
            .saver
            .global()
            .providers
            .contains_key(&provider)
        {
            self.say(Tone::Err, not_yours_words(&provider), cx);
            return;
        }
        self.providers.asking_delete = true;
        cx.notify();
    }

    fn delete_provider(&mut self, cx: &mut Context<Self>) {
        self.providers.asking_delete = false;
        self.providers.test_details_open = false;
        if self.refuse_while_busy(cx) {
            return;
        }
        let saver = self.backend.saver.clone();
        let Some(form) = self.providers.form.as_mut() else {
            return;
        };
        let (effect, outcome) = saver
            .with_docs(|cfg, global, writer| form.delete(cfg, global, writer, ActionWords::App));
        if outcome == FormEnd::Deleted {
            self.providers.form = None;
            self.enter_providers(cx);
        }
        self.effect(effect, cx);
    }

    /// Ask the server for its models, with what the form has; the answer is
    /// read as it lands.
    fn test_connection(&mut self, cx: &mut Context<Self>) {
        let config = self.backend.saver.config();
        let Some(form) = self.providers.form.as_mut() else {
            return;
        };
        if form.test.running() {
            return;
        }
        self.providers.test_details_open = false;
        // The SDK's form starts the test (as a task of the runtime the guard enters).
        let effect = {
            let _runtime = self.backend.bridge.enter();
            form.run_test(&config)
        };
        if let Effect::Say(words) = effect {
            self.say(Tone::Err, words, cx);
            return;
        }
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(POLL).await;
            let running = this
                .update(cx, |settings, cx| {
                    cx.notify();
                    settings
                        .providers
                        .form
                        .as_ref()
                        .is_some_and(|form| form.test.running())
                })
                .unwrap_or(false);
            if !running {
                break;
            }
        })
        .detach();
    }
}

impl SettingsSheet {
    /// Show `test` as the form's connection test, for a scripted window (a
    /// board draws the answer without asking a server).
    pub fn set_test(&mut self, test: Test, cx: &mut Context<Self>) {
        if let Some(form) = self.providers.form.as_mut() {
            form.test = test;
        }
        cx.notify();
    }
}
