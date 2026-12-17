//! What one frame of a provider's form shows: what the form says of the
//! provider it edits, and its four text boxes; and the form drawn from them.

use agent::provider_form::{
    self, engine_field, engine_options, engine_words, protocol_detail, protocol_words,
    variable_field, FormView, KeyField, VariableField, NAME_DETAIL_NEW, STRICT_DETAIL,
};
use agent::provider_ops::connection_test::{TestStanding, ASKING, TESTING};
use agent::provider_ops::delete_consequence;
use agent::{BackendProtocol, ProviderName};
use gpui_kit::component::input::InputState;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, AnyElement, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window,
};

use super::FieldMenu;
use crate::theme::{mono, space, TextRole, Tokens, Type as _};
use crate::views::settings::kit::{self, ButtonPurpose, Tone};
use crate::views::settings::{SettingsSheet, TextBox};

/// What one frame of the form of the provider chosen, or of the one being
/// created, shows.
pub(super) struct ProviderFormShown {
    /// The form is a new provider's.
    creating: bool,
    title: String,
    view: FormView,
    key: KeyField,
    variable: VariableField,
    engine_detail: String,
    engine_fails: bool,
    test: TestStanding,
    /// What deleting the provider does not undo.
    consequence: String,
    named: Option<ProviderName>,
    name_input: Entity<InputState>,
    url_input: Entity<InputState>,
    key_input: Entity<InputState>,
    env_input: Entity<InputState>,
}

impl ProviderFormShown {
    /// What the form shows now, with its boxes brought; `None` when no form
    /// is up.
    pub(super) fn of(
        settings: &mut SettingsSheet,
        cfg: &agent::Config,
        window: &mut Window,
        cx: &mut Context<SettingsSheet>,
    ) -> Option<Self> {
        let form = settings.providers.form.as_ref()?;
        let creating = form.provider().is_none();
        let title = form.title();
        let view = form.view(cfg);
        // `saving…` while this provider's key is written, by this window or a
        // closed one: the saver holds the slot until the job ends.
        let writing = form.saving || settings.backend.saver.key_busy() == form.named();
        let key = provider_form::key_field(&view, cfg, writing);
        let variable = variable_field(&view);
        let (engine_detail, engine_fails) = engine_field(&view);
        let test = form.test.standing();
        let consequence = form
            .provider()
            .map(|provider| delete_consequence(provider, cfg))
            .unwrap_or_default();
        let named = form.provider().cloned();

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
            boxes.map(|text_box| settings.field(text_box, window, cx));
        Some(Self {
            creating,
            title,
            view,
            key,
            variable,
            engine_detail,
            engine_fails,
            test,
            consequence,
            named,
            name_input,
            url_input,
            key_input,
            env_input,
        })
    }

    #[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
    pub(super) fn draw(
        &self,
        settings: &SettingsSheet,
        tokens: &Tokens,
        cx: &mut Context<SettingsSheet>,
    ) -> AnyElement {
        let creating = self.creating;
        let title = self.title.clone();
        let view = &self.view;
        let key = &self.key;
        let variable = &self.variable;
        let engine_detail = self.engine_detail.clone();
        let engine_fails = self.engine_fails;
        let test = &self.test;
        let asking = settings.providers.asking_delete;
        let details_open = settings.providers.test_details_open;
        let menu = settings.providers.menu;
        let protocol = view.protocol;
        let engine = view.engine;
        let strict = view.strict;
        let is_openai = view.is_openai();
        let consequence = self.consequence.clone();
        let named = &self.named;
        let mono = mono(cx);

        let select =
            |id: &'static str, words: String, open: FieldMenu, cx: &mut Context<SettingsSheet>| {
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

        let test_words = match test {
            TestStanding::Idle => None,
            TestStanding::Asking => Some((Tone::Hint, format!("{TESTING} {ASKING}"))),
            // A failure is a pill under the button, with its details when
            // asked; what beside the button stays the server's good news.
            TestStanding::Answered(outcome) if outcome.problem.is_some() => None,
            TestStanding::Answered(outcome) => Some((Tone::Hint, outcome.words.clone())),
        };
        let test_problem = match test {
            TestStanding::Answered(outcome) => outcome.problem.clone(),
            TestStanding::Idle | TestStanding::Asking => None,
        };
        let key_tone = if key.failing { Tone::Err } else { Tone::Hint };

        let fields = v_flex()
            .gap(px(12.))
            .child(kit::field(
                "provider-name",
                "Name",
                kit::input_box(&self.name_input, "Name", tokens),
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
                kit::input_box(&self.url_input, "Base URL", tokens),
                None,
                tokens,
            ))
            .child(kit::field(
                "provider-key",
                "API key",
                kit::secret_box(
                    &self.key_input,
                    "API key",
                    "API key",
                    settings.reach_of("p.key"),
                    tokens,
                    cx,
                ),
                Some((key.detail.clone(), key_tone)),
                tokens,
            ))
            .child(kit::field(
                "provider-env",
                "API key variable",
                kit::input_box(&self.env_input, "API key variable", tokens),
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
            .track_scroll(&settings.scroll)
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
