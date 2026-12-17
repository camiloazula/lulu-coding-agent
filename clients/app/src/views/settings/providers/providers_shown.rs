//! What one frame of Settings › Providers shows: the config it lists, and
//! the form of the provider chosen; and the page drawn from them.

use agent::present::{provider_summaries, ProviderKey};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window,
};

use super::form_shown::ProviderFormShown;
use crate::theme::{TextRole, Tokens, Type as _};
use crate::views::settings::kit::{self, ButtonPurpose, Tone};
use crate::views::settings::SettingsSheet;

/// What one frame of the Providers page shows.
pub(in crate::views::settings) struct ProvidersShown {
    config: agent::Config,
    /// The form of the provider chosen, when one is up.
    form: Option<ProviderFormShown>,
}

impl ProvidersShown {
    /// What the page shows now: the config, and the form with its boxes.
    pub(in crate::views::settings) fn of(
        settings: &mut SettingsSheet,
        window: &mut Window,
        cx: &mut Context<SettingsSheet>,
    ) -> Self {
        let config = settings.backend.saver.config();
        let form = ProviderFormShown::of(settings, &config, window, cx);
        Self { config, form }
    }

    pub(in crate::views::settings) fn draw(
        &self,
        settings: &SettingsSheet,
        tokens: &Tokens,
        cx: &mut Context<SettingsSheet>,
    ) -> AnyElement {
        let chosen = settings
            .providers
            .form
            .as_ref()
            .and_then(|form| form.provider().cloned());
        let home = settings.backend.home.clone();
        let items: Vec<AnyElement> = provider_summaries(&self.config)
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
        let form = if let Some(form) = &self.form {
            form.draw(settings, tokens, cx)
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
}
