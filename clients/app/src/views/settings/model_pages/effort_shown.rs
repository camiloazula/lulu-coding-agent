//! What one frame of Settings › Effort and thinking shows: the default
//! model's provider, its thinking choices, and its effort row's control;
//! and the page drawn from them.

use agent::choices::{self, ChoiceRow, EFFORT_GROUP, THINKING_GROUP, THINKING_ID};
use agent::ProviderName;
use gpui_kit::component::select::{Select, SelectState};
use gpui_kit::{px, AnyElement, Context, Entity, IntoElement as _, Styled as _, Window};

use crate::facts::Facts;
use crate::theme::Tokens;
use crate::views::settings::kit::{self, Tone};
use crate::views::settings::SettingsSheet;

/// The Effort row's control: why it is locked, or the select of its levels.
enum EffortControl {
    Locked(&'static str),
    Select(Entity<SelectState<Vec<&'static str>>>),
}

/// What one frame of the Effort and thinking page shows.
pub(in crate::views::settings) struct EffortShown {
    /// The default model's provider: none with no default model.
    provider: Option<ProviderName>,
    thinking: Vec<ChoiceRow>,
    /// The Effort row's control, when the model has an effort row.
    effort: Option<EffortControl>,
}

impl EffortShown {
    /// What the page shows now: the Effort select made or moved to the
    /// config's level, or let go where there is none to show.
    pub(in crate::views::settings) fn of(
        settings: &mut SettingsSheet,
        window: &mut Window,
        cx: &mut Context<SettingsSheet>,
    ) -> Self {
        let config = settings.backend.saver.config();
        let facts = Facts::new(config.clone(), config.model.clone());
        let Some(provider) = config.model.as_ref().map(|model| model.provider.clone()) else {
            settings.models.effort = None;
            return Self {
                provider: None,
                thinking: Vec::new(),
                effort: None,
            };
        };
        let reasoning = choices::reasoning(
            &facts.effort_levels(),
            &facts.effort(),
            facts.effort_unavailable(),
            facts.thinking().as_deref(),
        );
        let (thinking, effort): (Vec<_>, Vec<_>) = reasoning
            .into_iter()
            .partition(|choice| choice.group == THINKING_GROUP);
        let effort = effort.first().map(|first| {
            if let Some(why) = first.locked {
                settings.models.effort = None;
                EffortControl::Locked(why)
            } else {
                let levels: Vec<&'static str> = facts.effort_levels();
                let chosen = effort
                    .iter()
                    .find(|choice| choice.chosen)
                    .map(|choice| choice.id.clone());
                EffortControl::Select(settings.effort_select(
                    &provider,
                    levels,
                    chosen.as_deref(),
                    window,
                    cx,
                ))
            }
        });
        Self {
            provider: Some(provider),
            thinking,
            effort,
        }
    }

    pub(in crate::views::settings) fn draw(
        &self,
        settings: &SettingsSheet,
        tokens: &Tokens,
        cx: &mut Context<SettingsSheet>,
    ) -> AnyElement {
        let Some(provider) = &self.provider else {
            let body = vec![kit::note(
                "effort-empty",
                agent::present::NO_MODEL_YET,
                Tone::Hint,
                tokens,
            )];
            return kit::page(
                &settings.scroll,
                "effort",
                "Effort and thinking",
                body,
                tokens,
            );
        };
        let mut rows = Vec::new();
        if let Some(first) = self.thinking.first() {
            let (control, words) = if let Some(why) = first.locked {
                (kit::locked_word(tokens), why)
            } else {
                let on = self
                    .thinking
                    .iter()
                    .any(|choice| choice.chosen && choice.thinking_state() == Some("on"));
                let provider = provider.clone();
                let switch = kit::switch(
                    "effort-thinking-switch",
                    on,
                    THINKING_GROUP,
                    tokens,
                    SettingsSheet::on_switch(cx, move |settings, on, cx| {
                        let state = if on { "on" } else { "off" };
                        settings.save_reasoning(&provider, &format!("{THINKING_ID}{state}"), cx);
                    }),
                );
                (switch, choices::THINKING_DESCRIPTION)
            };
            rows.push(kit::row(
                "effort-thinking",
                THINKING_GROUP,
                control,
                Some(words),
                tokens,
            ));
        }
        if let Some(effort) = &self.effort {
            let (control, words) = match effort {
                EffortControl::Locked(why) => (kit::locked_word(tokens), *why),
                EffortControl::Select(state) => {
                    let select = Select::new(state)
                        .id("effort-effort-select")
                        .accessibility_label(EFFORT_GROUP)
                        .placeholder(agent::present::Unset::NotSet.render())
                        .w(px(160.))
                        .into_any_element();
                    (select, choices::EFFORT_DESCRIPTION)
                }
            };
            rows.push(kit::row(
                "effort-effort",
                EFFORT_GROUP,
                control,
                Some(words),
                tokens,
            ));
        }
        let body = vec![kit::rows(rows, tokens)];
        kit::page(
            &settings.scroll,
            "effort",
            "Effort and thinking",
            body,
            tokens,
        )
    }
}
