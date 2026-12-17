//! What one frame of Settings › Defaults shows: the providers, the one
//! browsed and where its list of models stands, and the Provider and Model
//! selects; and the page drawn from them.

use agent::model_ops::problem_in;
use agent::present::ActionWords;
use agent::provider_ops::ProviderProblem;
use agent::ProviderName;
use gpui_kit::component::h_flex;
use gpui_kit::component::select::{Select, SelectState};
use gpui_kit::{
    div, px, AnyElement, Context, Entity, IntoElement as _, ParentElement as _, Styled as _, Window,
};

use super::{ModelListing, Models, ProviderChoices, ProviderItem, SELECT_WIDTH};
use crate::theme::{mono, Tokens};
use crate::views::settings::kit::{self, ButtonPurpose, Tone};
use crate::views::settings::SettingsSheet;

/// What one frame of the Defaults page shows.
pub(in crate::views::settings) struct DefaultsShown {
    names: Vec<ProviderName>,
    /// The provider whose models the Model select lists.
    browsing: Option<ProviderName>,
    /// What is wrong with its list, if anything.
    problem: Option<ProviderProblem>,
    /// What the Model select says while nothing is chosen in it.
    placeholder: &'static str,
    /// Its list has models.
    listed: bool,
    /// Its list failed or is empty: the page offers to fix it.
    needs_fix: bool,
    provider_state: Entity<SelectState<Vec<ProviderItem>>>,
    model_state: Entity<SelectState<Models>>,
}

impl DefaultsShown {
    /// What the page shows now: the provider browsed (kept), where its list
    /// stands, and the two selects made or moved to it.
    pub(in crate::views::settings) fn of(
        settings: &mut SettingsSheet,
        tokens: &Tokens,
        window: &mut Window,
        cx: &mut Context<SettingsSheet>,
    ) -> Self {
        let config = settings.backend.saver.config();
        let names = config.provider_names();
        let browsing = settings
            .models
            .browsing
            .clone()
            .filter(|provider| names.contains(provider))
            .or_else(|| {
                config
                    .model
                    .as_ref()
                    .map(|model| model.provider.clone())
                    .filter(|provider| names.contains(provider))
            })
            .or_else(|| names.first().cloned());
        settings.models.browsing.clone_from(&browsing);

        let (listing, problem) = settings.listing_of(browsing.as_ref(), &config);
        // The default's own id, when the provider browsed is its provider: it
        // is always an item, so the select shows it whatever the server says.
        let default_id = config
            .model
            .as_ref()
            .filter(|model| Some(&model.provider) == browsing.as_ref())
            .map(|model| model.id.clone());
        let mut ids = match &listing {
            ModelListing::Models(models) => models.clone(),
            ModelListing::Loading | ModelListing::Empty | ModelListing::Failed => Vec::new(),
        };
        if let Some(id) = &default_id {
            if !ids.contains(id) {
                ids.insert(0, id.clone());
            }
        }
        let listed = matches!(listing, ModelListing::Models(_));
        let needs_fix =
            browsing.is_some() && matches!(listing, ModelListing::Empty | ModelListing::Failed);
        let placeholder = match listing {
            ModelListing::Loading => "loading models…",
            ModelListing::Models(_) => "Choose a model",
            ModelListing::Empty | ModelListing::Failed => "no models",
        };

        let failing: Vec<bool> = names
            .iter()
            .map(|provider| {
                problem_in(&settings.models.lists, provider, &config, ActionWords::App).is_some()
            })
            .collect();
        let provider_state = settings.provider_select(
            ProviderChoices {
                names: &names,
                failing,
                wanted: browsing.as_ref(),
            },
            tokens,
            window,
            cx,
        );
        let model_state =
            settings.model_select(browsing.as_ref(), ids, default_id.as_deref(), window, cx);
        Self {
            names,
            browsing,
            problem,
            placeholder,
            listed,
            needs_fix,
            provider_state,
            model_state,
        }
    }

    pub(in crate::views::settings) fn draw(
        &self,
        settings: &SettingsSheet,
        tokens: &Tokens,
        cx: &mut Context<SettingsSheet>,
    ) -> AnyElement {
        let hint = tokens.hint;
        let provider_row = kit::row(
            "defaults-provider",
            "Provider",
            Select::new(&self.provider_state)
                .id("defaults-provider-select")
                .accessibility_label("Provider")
                .placeholder(agent::present::Unset::NotSet.render())
                .disabled(self.names.is_empty())
                .w(px(SELECT_WIDTH)),
            None,
            tokens,
        );
        let model_control = Select::new(&self.model_state)
            .id("defaults-model-select")
            .accessibility_label("Model")
            .search_placeholder("Search models")
            .placeholder(self.placeholder)
            .disabled(!self.listed)
            .empty(move |_, _| {
                div()
                    .py(px(12.))
                    .px(px(10.))
                    .text_color(hint)
                    .child("no models")
            })
            .w(px(SELECT_WIDTH));
        let model_row = kit::row("defaults-model", "Model", model_control, None, tokens);

        let mut body = vec![
            kit::note(
                "defaults-note",
                "The model a new session starts with. The tray's model popover changes the model of the session in front of you.",
                Tone::Muted,
                tokens,
            ),
            kit::rows(vec![provider_row, model_row], tokens),
        ];
        if self.names.is_empty() {
            body.push(kit::note(
                "defaults-empty",
                "no providers yet: add one in Providers",
                Tone::Hint,
                tokens,
            ));
        }
        if !self.needs_fix {
            return kit::page(&settings.scroll, "defaults", "Defaults", body, tokens);
        }
        let open = self
            .problem
            .as_ref()
            .and_then(|problem| problem.detail.as_ref())
            .map(|_| settings.models.details_open);
        let mut line = h_flex().gap(px(10.)).items_center();
        if let Some(problem) = &self.problem {
            line = line.child(kit::problem_pill(
                "defaults-problem",
                problem.summary.clone(),
                open,
                tokens.err,
                tokens,
                cx.listener(|settings, _, _, cx| {
                    settings.models.details_open = !settings.models.details_open;
                    cx.notify();
                }),
            ));
        }
        let target = self.browsing.clone();
        body.push(
            line.children(self.problem.is_some().then(|| div().flex_1()))
                .child(kit::button(
                    "default-fix",
                    "Fix in Providers",
                    ButtonPurpose::Plain,
                    tokens,
                    cx.listener(move |settings, _, window, cx| {
                        settings.open_section(
                            crate::nav_sections::NavSection::Providers,
                            window,
                            cx,
                        );
                        if let Some(target) = target.clone() {
                            settings.select_provider(target, cx);
                        }
                    }),
                ))
                .into_any_element(),
        );
        if let Some(words) = self
            .problem
            .as_ref()
            .and_then(|problem| problem.detail.as_ref())
            .filter(|_| settings.models.details_open)
        {
            body.push(kit::problem_details(
                "defaults-problem-details",
                words,
                mono(cx),
                tokens,
            ));
        }
        kit::page(&settings.scroll, "defaults", "Defaults", body, tokens)
    }
}
