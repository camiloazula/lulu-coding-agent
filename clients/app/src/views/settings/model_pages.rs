//! Settings › Defaults, Effort and thinking, Permissions and Profiles
//! (`app.md` §10): what a new session starts with, saved to the config. The
//! tray's popovers choose for the session in front of you (`⌘S` there saves);
//! these choose the saved default, with the choices and the words the TUI's
//! sheets use (`agent::choices`, `agent::commands::plan`, `agent::present`).

use std::time::Duration;

use agent::choices::{self, EFFORT_GROUP, THINKING_GROUP, THINKING_ID};
use agent::config::Profile;
use agent::model_ops::{ModelList, ModelListState};
use agent::present::{saved_as_default, Frontend, Setting};
use agent::ModelRef;
use capability_permission::{Mode, PermissionConfigExt as _};
use gpui_kit::{AnyElement, Context, IntoElement as _, ParentElement as _, Styled as _, Window};

use super::kit::{self, Kind, Tone};
use super::SettingsSheet;
use crate::facts::Facts;
use crate::theme::Tokens;

/// How often the window looks at model lists still loading.
const POLL: Duration = Duration::from_millis(200);

/// What the model pages keep between draws.
#[derive(Default)]
pub(super) struct State {
    /// One live fetch per provider, for the default model's list.
    lists: Vec<ModelList>,
    /// The lists were handed in (a scripted window): no fetch replaces them.
    scripted: bool,
}

impl SettingsSheet {
    /// Defaults was opened: ask every provider for its models.
    pub(super) fn enter_defaults(&mut self, cx: &mut Context<Self>) {
        if self.models.scripted {
            return;
        }
        let config = self.backend.saver.config();
        let started = self.backend.bridge.run(async move {
            config
                .provider_names()
                .into_iter()
                .map(|provider| ModelList::start(provider, &config, Frontend::App))
                .collect::<Vec<_>>()
        });
        cx.spawn(async move |this, cx| {
            let Ok(lists) = started.await else {
                return;
            };
            let _ = this.update(cx, |settings, cx| {
                settings.models.lists = lists;
                cx.notify();
            });
            loop {
                cx.background_executor().timer(POLL).await;
                let loading = this
                    .update(cx, |settings, cx| {
                        cx.notify();
                        settings.models.lists.iter().any(|list| {
                            matches!(
                                *list
                                    .state
                                    .lock()
                                    .unwrap_or_else(std::sync::PoisonError::into_inner),
                                ModelListState::Loading
                            )
                        })
                    })
                    .unwrap_or(false);
                if !loading {
                    break;
                }
            }
        })
        .detach();
    }

    /// Show `lists` as the providers' models, for a scripted window.
    pub fn set_model_lists(&mut self, lists: Vec<ModelList>, cx: &mut Context<Self>) {
        self.models.lists = lists;
        self.models.scripted = true;
        cx.notify();
    }

    pub(super) fn save_models_field(&mut self, _field: &str, _text: &str, _cx: &mut Context<Self>) {
    }

    /// Save a change of the defaults and rebuild the agent from it.
    fn save_default(
        &mut self,
        message: String,
        change: impl Fn(&mut agent::Config) + 'static,
        cx: &mut Context<Self>,
    ) {
        if self.refuse_while_busy(cx) {
            return;
        }
        self.backend.saver.change(change);
        self.saved(Some(message), Vec::new(), cx);
    }

    pub(super) fn defaults_page(
        &mut self,
        t: &Tokens,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let config = self.backend.saver.config();
        let current = config.model.clone();
        let mut body = vec![
            kit::note(
                "defaults-note",
                "The model a new session starts with. The tray's model popover changes the model of the session in front of you.",
                Tone::Muted,
                t,
            ),
            kit::field(
                "defaults-model",
                "Model",
                kit::note(
                    "defaults-model-value",
                    current
                        .as_ref()
                        .map_or_else(|| "none yet".to_string(), |model| format!("{}:{}", model.provider, model.id)),
                    Tone::Text,
                    t,
                ),
                None,
                t,
            ),
        ];
        if self.models.lists.is_empty() && config.provider_names().is_empty() {
            body.push(kit::note(
                "defaults-empty",
                "no providers yet: add one in Providers",
                Tone::Hint,
                t,
            ));
        }
        for (at, list) in self.models.lists.iter().enumerate() {
            let provider = list.provider.clone();
            body.push(kit::heading(provider.as_str(), t).into_any_element());
            let state = list
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            match &*state {
                ModelListState::Loaded(models) if !models.is_empty() => {
                    for (n, bare) in models.iter().enumerate() {
                        let reference = ModelRef::new(provider.clone(), bare.clone());
                        let chosen = current.as_ref() == Some(&reference);
                        let model = reference.clone();
                        body.push(kit::choice(
                            ("default-model", at * 10_000 + n),
                            bare,
                            "",
                            chosen,
                            t,
                            cx.listener(move |settings, _, _, cx| {
                                let model = model.clone();
                                let said = format!("Saved as default: model {}", model.id);
                                settings.save_default(
                                    said,
                                    move |cfg| cfg.model = Some(model.clone()),
                                    cx,
                                );
                            }),
                        ));
                    }
                }
                other => {
                    let (words, tone) = match other {
                        ModelListState::Loaded(_) => ("no models".to_string(), Tone::Hint),
                        ModelListState::Loading => ("loading models…".to_string(), Tone::Hint),
                        ModelListState::Error(message) => (message.clone(), Tone::Err),
                    };
                    let target = provider.clone();
                    body.push(
                        gpui_kit::component::h_flex()
                            .gap(gpui_kit::px(10.))
                            .items_center()
                            .child(kit::note(("default-list", at), words, tone, t))
                            .child(kit::button(
                                ("default-fix", at),
                                "Fix in Providers",
                                Kind::Plain,
                                t,
                                cx.listener(move |settings, _, window, cx| {
                                    settings.go(crate::sections::Section::Providers, window, cx);
                                    settings.select_provider(target.clone(), cx);
                                }),
                            ))
                            .into_any_element(),
                    );
                }
            }
        }
        kit::page(&self.scroll, "defaults", "Defaults", body)
    }

    pub(super) fn effort_page(&mut self, t: &Tokens, cx: &mut Context<Self>) -> AnyElement {
        let config = self.backend.saver.config();
        let facts = Facts::new(config.clone(), config.model.clone());
        let mut body = vec![kit::note(
            "effort-note",
            choices::REASONING_NOTE,
            Tone::Muted,
            t,
        )];
        let Some(provider) = config.model.as_ref().map(|model| model.provider.clone()) else {
            body.push(kit::note(
                "effort-empty",
                "no model yet: choose one in Defaults",
                Tone::Hint,
                t,
            ));
            return kit::page(&self.scroll, "effort", "Effort and thinking", body);
        };
        body.push(kit::note(
            "effort-for",
            format!(
                "For {} ({}), the provider of the default model.",
                provider,
                config
                    .model
                    .as_ref()
                    .map_or_else(String::new, |model| model.id.clone())
            ),
            Tone::Hint,
            t,
        ));
        // Thinking is one switch row: on or off, `locked` where the engine
        // has no independent switch. The effort levels stay a choose-one list.
        let (thinking, effort): (Vec<_>, Vec<_>) = choices::reasoning(
            &facts.effort_levels(),
            &facts.effort(),
            facts.effort_unavailable(),
            facts.thinking().as_deref(),
        )
        .into_iter()
        .partition(|choice| choice.group == THINKING_GROUP);
        if let Some(first) = thinking.first() {
            let (control, why) = if let Some(why) = first.locked {
                (kit::locked_word(t), Some(why))
            } else {
                let on = thinking
                    .iter()
                    .any(|choice| choice.chosen && choice.thinking_state() == Some("on"));
                let provider = provider.clone();
                let switch = kit::switch(
                    "effort-thinking-switch",
                    on,
                    THINKING_GROUP,
                    t,
                    SettingsSheet::on_switch(cx, move |settings, on, cx| {
                        let state = if on { "on" } else { "off" };
                        settings.save_reasoning(&provider, &format!("{THINKING_ID}{state}"), cx);
                    }),
                );
                (switch, None)
            };
            body.push(kit::rows(
                vec![kit::row("effort-thinking", THINKING_GROUP, control, why, t)],
                t,
            ));
        }
        if !effort.is_empty() {
            body.push(kit::heading(EFFORT_GROUP, t).into_any_element());
        }
        for (at, choice) in effort.into_iter().enumerate() {
            if let Some(why) = choice.locked {
                body.push(kit::locked(("effort-row", at), &choice.label, why, t));
            } else {
                let (id, provider) = (choice.id.clone(), provider.clone());
                body.push(kit::choice(
                    ("effort-row", at),
                    &choice.label,
                    "",
                    choice.chosen,
                    t,
                    cx.listener(move |settings, _, _, cx| {
                        settings.save_reasoning(&provider, &id, cx);
                    }),
                ));
            }
        }
        kit::page(&self.scroll, "effort", "Effort and thinking", body)
    }

    /// An effort level or the thinking switch chosen as the default for
    /// `provider`.
    fn save_reasoning(&mut self, provider: &agent::ProviderName, id: &str, cx: &mut Context<Self>) {
        let provider = provider.clone();
        if let Some(state) = id.strip_prefix(THINKING_ID) {
            let (saved_for, state) = (provider.clone(), state.to_string());
            let message = agent::commands::plan::thinking_message(&state, provider.as_str());
            self.save_default(message, move |cfg| cfg.set_thinking(&saved_for, &state), cx);
        } else {
            let config = self.backend.saver.config();
            let thinking_off = config.thinking(&provider) == "off";
            let (saved_for, level) = (provider.clone(), id.to_string());
            let message =
                agent::commands::plan::effort_message(&level, provider.as_str(), thinking_off);
            self.save_default(message, move |cfg| cfg.set_effort(&saved_for, &level), cx);
        }
    }

    pub(super) fn permissions_page(&mut self, t: &Tokens, cx: &mut Context<Self>) -> AnyElement {
        let current = Facts::new(self.backend.saver.config(), None).mode();
        let mut body = vec![kit::note(
            "permissions-note",
            "What lulu asks before it changes your files or machine, or reads beyond the workspace. ⇧⇥ in the composer cycles the mode for the session in front of you.",
            Tone::Muted,
            t,
        )];
        for mode in Mode::ALL {
            body.push(kit::choice(
                ("permission", mode as usize),
                mode.as_str(),
                mode.blurb(),
                mode == current,
                t,
                cx.listener(move |settings, _, _, cx| {
                    let message = saved_as_default(Setting::Mode, mode.as_str(), None);
                    settings.save_default(
                        message,
                        move |cfg| cfg.set_permission_mode(mode.as_str()),
                        cx,
                    );
                }),
            ));
        }
        kit::page(&self.scroll, "permissions", "Permissions", body)
    }

    pub(super) fn profiles_page(&mut self, t: &Tokens, cx: &mut Context<Self>) -> AnyElement {
        let current = self.backend.saver.config().profile();
        let mut body = vec![kit::note(
            "profiles-note",
            "Which convention files lulu reads, and the skills it loads.",
            Tone::Muted,
            t,
        )];
        for profile in Profile::ALL {
            body.push(kit::choice(
                ("profile", profile as usize),
                profile.as_str(),
                &format!(
                    "{} — {}",
                    profile.description(),
                    choices::profile_reads(profile)
                ),
                profile == current,
                t,
                cx.listener(move |settings, _, _, cx| {
                    let message = agent::commands::plan::profile_message(profile);
                    settings.save_default(message, move |cfg| cfg.set_profile(profile), cx);
                }),
            ));
        }
        kit::page(&self.scroll, "profiles", "Profiles", body)
    }
}
