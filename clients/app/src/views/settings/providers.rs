//! Settings › Providers (`app.md` §10, `tui.md` §9.12): the providers lulu
//! talks to as a list, and the form of the one chosen. Each field saves as you
//! leave it, through `agent::provider_form::Form` and `agent::provider_ops`;
//! the key goes to the OS keyring on a thread of its own, bound to the
//! address, and never to the file; Test connection answers on its own line;
//! Delete asks, and says what it does not undo.

use std::time::Duration;

use agent::present::{provider_summaries, ActionWords, ProviderKey};
use agent::provider_form::{
    self, engine_field, engine_options, engine_words, protocol_detail, protocol_words,
    variable_field, Form, FormEnd, NAME_DETAIL_NEW, STRICT_DETAIL,
};
use agent::provider_ops::connection_test::{Test, TestStanding, ASKING, TESTING};
use agent::provider_ops::{delete_consequence, not_yours_words, Effect, KeyJobEnd};
use agent::{BackendProtocol, ProviderName};
use gpui_kit::component::h_flex;
use gpui_kit::component::v_flex;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window,
};

use super::kit::{self, ButtonPurpose, Tone};
use super::{SettingsSheet, TextBox};
use crate::theme::{mono, space, TextRole, Tokens, Type as _};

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

    // -- drawing --------------------------------------------------------

    pub(super) fn providers_page(
        &mut self,
        tokens: &Tokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let config = self.backend.saver.config();
        let chosen = self
            .providers
            .form
            .as_ref()
            .and_then(|form| form.provider().cloned());
        let home = self.backend.home.clone();
        let items: Vec<AnyElement> = provider_summaries(&config)
            .into_iter()
            .enumerate()
            .map(|(at, provider)| {
                let tone = match provider.key {
                    ProviderKey::Set | ProviderKey::FromVariable => Tone::Ok,
                    ProviderKey::NotSet => Tone::Hint,
                    ProviderKey::KeyringUnavailable | ProviderKey::NotUsed(_) => Tone::Err,
                };
                let name = provider.name.clone();
                let here = chosen.as_ref() == Some(&name);
                h_flex()
                    .id(("provider", at))
                    .test_support()
                    .items_start()
                    .gap(px(10.))
                    .px(px(14.))
                    .py(px(6.))
                    .rounded(px(4.))
                    .cursor_pointer()
                    .hover(|item| item.bg(tokens.raised))
                    .when(here, |item| item.bg(tokens.raised))
                    .aria_label(provider.name.to_string())
                    .aria_value(provider.key_words())
                    .child(
                        div()
                            .w(px(12.))
                            .flex_none()
                            .text_color(tokens.accent)
                            .child(if here { "›" } else { "" }),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(div().strong().child(provider.name.to_string()))
                            .child(
                                div()
                                    .slot(TextRole::Meta, tokens)
                                    .text_color(tone.colour(tokens))
                                    .child(provider.key_words()),
                            ),
                    )
                    .on_click(cx.listener(move |settings, _, _, cx| {
                        settings.select_provider(name.clone(), cx);
                    }))
                    .into_any_element()
            })
            .collect();
        let list = v_flex()
            .id("providers-list")
            .test_support()
            .w(px(300.))
            .flex_none()
            .h_full()
            .px(px(8.))
            .py(px(10.))
            .gap(px(2.))
            .border_r_1()
            .border_color(tokens.line)
            .children(items)
            .child(div().mt(px(8.)).px(px(6.)).child(kit::button(
                "providers-add",
                "+ Add provider",
                ButtonPurpose::Plain,
                tokens,
                cx.listener(|settings, _, _, cx| settings.add_provider(cx)),
            )))
            .child(
                div()
                    .px(px(14.))
                    .pt(px(12.))
                    .slot(TextRole::Meta, tokens)
                    .text_color(tokens.hint)
                    .child(agent::present::saved_scope(&home, true)),
            );
        let form = if self.providers.form.is_some() {
            self.provider_form(&config, tokens, window, cx)
        } else {
            v_flex()
                .p(px(28.))
                .child(kit::note(
                    "providers-empty",
                    "No providers yet. Add one to get started.",
                    Tone::Muted,
                    tokens,
                ))
                .into_any_element()
        };
        h_flex()
            .id("providers")
            .test_support()
            .items_start()
            .size_full()
            .child(list)
            .child(form)
            .into_any_element()
    }

    #[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
    fn provider_form(
        &mut self,
        cfg: &agent::Config,
        tokens: &Tokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(form) = self.providers.form.as_ref() else {
            return div().into_any_element();
        };
        let creating = form.provider().is_none();
        let title = form.title();
        let view = form.view(cfg);
        // `saving…` while this provider's key is written, by this window or a
        // closed one: the saver holds the slot until the job ends.
        let writing = form.saving || self.backend.saver.key_busy() == form.named();
        let key = provider_form::key_field(&view, cfg, writing);
        let variable = variable_field(&view);
        let (engine_detail, engine_fails) = engine_field(&view);
        let test = form.test.standing();
        let asking = self.providers.asking_delete;
        let details_open = self.providers.test_details_open;
        let menu = self.providers.menu;
        let protocol = view.protocol;
        let engine = view.engine;
        let strict = view.strict;
        let is_openai = view.is_openai();
        let consequence = form
            .provider()
            .map(|provider| delete_consequence(provider, cfg))
            .unwrap_or_default();
        let named = form.provider().cloned();
        let mono = mono(cx);

        let name_value = view.name.clone().unwrap_or_default();
        let url_value = view.base_url.clone().unwrap_or_default();
        let env_value = variable.shown.clone().unwrap_or_default();
        let boxes = [
            TextBox {
                id: "p.name",
                value: &name_value,
                placeholder: "not set",
                masked: false,
            },
            TextBox {
                id: "p.url",
                value: &url_value,
                placeholder: &view.base_url_unset().render(),
                masked: false,
            },
            TextBox {
                id: "p.key",
                value: "",
                placeholder: &key.value.render(),
                masked: true,
            },
            TextBox {
                id: "p.env",
                value: &env_value,
                placeholder: "not set",
                masked: false,
            },
        ];
        let [name_input, url_input, key_input, env_input] =
            boxes.map(|text_box| self.field(text_box, window, cx));

        let select = |id: &'static str, words: String, open: FieldMenu, cx: &mut Context<Self>| {
            h_flex()
                .id(id)
                .test_support()
                .h(px(space::control(tokens.size)))
                .px(px(10.))
                .items_center()
                .justify_between()
                .rounded(px(4.))
                .border_1()
                .border_color(tokens.line)
                .bg(tokens.surface)
                .code(TextRole::Ui, tokens, mono.clone())
                .cursor_pointer()
                .aria_label(id)
                .aria_value(words.clone())
                .child(words)
                .child(div().text_color(tokens.hint).child("▾"))
                .on_click(cx.listener(move |settings, _, _, cx| {
                    settings.providers.menu = if settings.providers.menu == Some(open) {
                        None
                    } else {
                        Some(open)
                    };
                    cx.notify();
                }))
        };
        let protocol_select = v_flex()
            .child(select(
                "provider-protocol",
                protocol_words(protocol).to_string(),
                FieldMenu::Protocol,
                cx,
            ))
            .when(menu == Some(FieldMenu::Protocol), |column| {
                column.children(BackendProtocol::ALL.into_iter().map(|option| {
                    kit::choice(
                        ("protocol-choice", option as usize),
                        option.config_str(),
                        protocol_detail(option),
                        protocol == Some(option),
                        tokens,
                        cx.listener(move |settings, _, _, cx| settings.choose_protocol(option, cx)),
                    )
                }))
            });
        let engine_select = v_flex()
            .child(select(
                "provider-engine",
                engine_words(engine),
                FieldMenu::Engine,
                cx,
            ))
            .when(menu == Some(FieldMenu::Engine), |column| {
                column.children(
                    engine_options(protocol, engine)
                        .into_iter()
                        .enumerate()
                        .map(|(at, option)| {
                            let choice = option.choice;
                            let label = match option.aside {
                                Some(url) => format!("{}  ·  {url}", option.label),
                                None => option.label.clone(),
                            };
                            kit::choice(
                                ("engine-choice", at),
                                &label,
                                &option.detail,
                                option.chosen,
                                tokens,
                                cx.listener(move |settings, _, _, cx| {
                                    settings.choose_engine(choice, cx);
                                }),
                            )
                        }),
                )
            });

        let test_words = match &test {
            TestStanding::Idle => None,
            TestStanding::Asking => Some((Tone::Hint, format!("{TESTING} {ASKING}"))),
            // A failure is a pill under the button, with its details when
            // asked; what beside the button stays the server's good news.
            TestStanding::Answered(outcome) if outcome.problem.is_some() => None,
            TestStanding::Answered(outcome) => Some((Tone::Hint, outcome.words.clone())),
        };
        let test_problem = match &test {
            TestStanding::Answered(outcome) => outcome.problem.clone(),
            TestStanding::Idle | TestStanding::Asking => None,
        };
        let key_tone = if key.failing { Tone::Err } else { Tone::Hint };

        let fields = v_flex()
            .gap(px(12.))
            .child(kit::field(
                "provider-name",
                "Name",
                kit::input_box(&name_input, "Name", tokens),
                creating.then(|| (NAME_DETAIL_NEW.to_string(), Tone::Hint)),
                tokens,
            ))
            .child(kit::field(
                "provider-protocol-field",
                "Protocol",
                protocol_select,
                None,
                tokens,
            ))
            .child(kit::field(
                "provider-url",
                "Base URL",
                kit::input_box(&url_input, "Base URL", tokens),
                None,
                tokens,
            ))
            .child(kit::field(
                "provider-key",
                "API key",
                kit::secret_box(
                    &key_input,
                    "API key",
                    "API key",
                    self.reach_of("p.key"),
                    tokens,
                    cx,
                ),
                Some((key.detail, key_tone)),
                tokens,
            ))
            .child(kit::field(
                "provider-env",
                "API key variable",
                kit::input_box(&env_input, "API key variable", tokens),
                Some((
                    variable.detail.clone(),
                    if variable.failing {
                        Tone::Err
                    } else {
                        Tone::Hint
                    },
                )),
                tokens,
            ))
            .when(is_openai, |column| {
                column.child(kit::rows(
                    vec![kit::row(
                        "provider-strict",
                        "Strict tool calls",
                        kit::switch(
                            "provider-strict-switch",
                            strict,
                            "Strict tool calls",
                            tokens,
                            SettingsSheet::on_switch(cx, |settings, _, cx| {
                                settings.flip_strict(cx);
                            }),
                        ),
                        Some(STRICT_DETAIL),
                        tokens,
                    )],
                    tokens,
                ))
            })
            .child(kit::field(
                "provider-engine-field",
                "Engine",
                engine_select,
                Some((
                    engine_detail,
                    if engine_fails { Tone::Err } else { Tone::Hint },
                )),
                tokens,
            ));

        let bar = if asking {
            h_flex()
                .id("provider-delete-ask")
                .test_support()
                .gap(px(10.))
                .items_center()
                .child(div().text_color(tokens.err).child(format!(
                    "Delete {}?",
                    named.as_ref().map_or_else(String::new, ToString::to_string)
                )))
                .child(
                    div()
                        .text_color(tokens.muted)
                        .slot(TextRole::Meta, tokens)
                        .child(consequence),
                )
                .child(div().flex_1())
                .child(kit::button(
                    "provider-delete-confirm",
                    "Delete",
                    ButtonPurpose::Danger,
                    tokens,
                    cx.listener(|settings, _, _, cx| settings.delete_provider(cx)),
                ))
                .child(kit::button(
                    "provider-delete-keep",
                    "Keep",
                    ButtonPurpose::Plain,
                    tokens,
                    cx.listener(|settings, _, _, cx| {
                        settings.providers.asking_delete = false;
                        cx.notify();
                    }),
                ))
        } else {
            h_flex()
                .id("provider-actions")
                .test_support()
                .gap(px(8.))
                .items_center()
                .child(kit::button(
                    "provider-test",
                    "Test connection",
                    ButtonPurpose::Plain,
                    tokens,
                    cx.listener(|settings, _, _, cx| settings.test_connection(cx)),
                ))
                .children(test_words.map(|(tone, words)| {
                    div()
                        .id("provider-test-answer")
                        .test_support()
                        .slot(TextRole::Meta, tokens)
                        .text_color(tone.colour(tokens))
                        .child(words)
                }))
                .child(div().flex_1())
                .child(if creating {
                    kit::button(
                        "provider-create",
                        "Create provider",
                        ButtonPurpose::Primary,
                        tokens,
                        cx.listener(|settings, _, _, cx| settings.create_provider(cx)),
                    )
                } else {
                    kit::button(
                        "provider-delete",
                        "Delete provider…",
                        ButtonPurpose::Danger,
                        tokens,
                        cx.listener(|settings, _, _, cx| settings.ask_delete(cx)),
                    )
                })
        };
        v_flex()
            .id("provider-form")
            .test_support()
            .flex_1()
            .min_w_0()
            .h_full()
            .px(px(28.))
            .py(px(22.))
            .gap(px(16.))
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .child(kit::title(title, tokens))
            .child(fields)
            .child(bar)
            .children(test_problem.map(|problem| {
                let open = problem.detail.as_ref().map(|_| details_open);
                v_flex()
                    .gap(px(8.))
                    .child(
                        h_flex().child(kit::problem_pill(
                            "provider-test-problem",
                            problem.summary,
                            open,
                            tokens.err,
                            tokens,
                            cx.listener(|settings, _, _, cx| {
                                settings.providers.test_details_open =
                                    !settings.providers.test_details_open;
                                cx.notify();
                            }),
                        )),
                    )
                    .children(problem.detail.filter(|_| details_open).map(|words| {
                        kit::problem_details("provider-test-details", &words, mono.clone(), tokens)
                    }))
            }))
            .child(kit::note(
                "provider-footer",
                if creating {
                    "Nothing is saved until Create provider. A key typed here is kept in memory until then."
                } else {
                    "Each field saves when you leave it. A change to the address moves the saved key with it."
                },
                Tone::Hint,
                tokens,
            ))
            .into_any_element()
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
