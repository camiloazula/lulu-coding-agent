//! Settings › Defaults, Effort and thinking, Permissions and Profiles
//! (`app.md` §10): what a new session starts with, saved to the config. The
//! tray's popovers choose for the session in front of you (`⌘S` there saves);
//! these choose the saved default, with the choices and the words the TUI's
//! sheets use (`agent::choices`, `agent::commands::plan`, `agent::present`).

use std::time::Duration;

use agent::capabilities_core::RecoverPoisonedLock;
use agent::choices::{self, EFFORT_GROUP, THINKING_GROUP, THINKING_ID};
use agent::config::Profile;
use agent::model_ops::{problem_in, ModelList, ModelListState};
use agent::present::{saved_as_default, ActionWords, SessionSetting};
use agent::provider_ops::ProviderProblem;
use agent::{ModelRef, ProviderName};
use capability_permission::{Mode, PermissionConfigExt as _};
use gpui_kit::component::h_flex;
use gpui_kit::component::searchable_list::{SearchableListItem, SearchableVec};
use gpui_kit::component::select::{Select, SelectEvent, SelectState};
use gpui_kit::component::IndexPath;
use gpui_kit::{
    div, px, AnyElement, App, AppContext as _, Context, Entity, FocusHandle, Focusable as _,
    IntoElement, ParentElement as _, SharedString, Styled as _, Subscription, Window,
};

use super::kit::{self, ButtonPurpose, Tone};
use super::SettingsSheet;
use crate::facts::Facts;
use crate::icons::Glyph;
use crate::theme::{mono, Colour, Tokens};

/// How often the window looks at model lists still loading.
const POLL: Duration = Duration::from_millis(200);

/// The width of the Provider and Model selects.
const SELECT_WIDTH: f32 = 320.;

/// What the model pages keep between draws.
#[derive(Default)]
pub(super) struct ModelPagesState {
    /// One live fetch per provider, for the default model's list.
    lists: Vec<ModelList>,
    /// The lists were handed in (a scripted window): no fetch replaces them.
    scripted: bool,
    /// The Effort page's select, while it shows one.
    effort: Option<EffortSelect>,
    /// The provider whose models the Defaults page lists: a filter on the
    /// Model select, which saves nothing until a model is chosen. It is the
    /// default's provider when the page is entered.
    browsing: Option<ProviderName>,
    /// The Defaults page's Provider select, while it shows one.
    provider: Option<ProviderSelect>,
    /// The Defaults page's Model select, while it shows one.
    model: Option<ModelSelect>,
    /// The details of what is wrong with the browsed provider are showing
    /// under its pill.
    details_open: bool,
}

/// The Effort page's select: the levels of one provider it was made for,
/// and what saves a level chosen in it.
pub(super) struct EffortSelect {
    provider: ProviderName,
    levels: Vec<&'static str>,
    state: Entity<SelectState<Vec<&'static str>>>,
    _changed: Subscription,
}

/// A provider in the Provider select: its name, and, when it does not work, in
/// `err` with the faulty mark after it. The tokens are the ones it was made
/// with: an item draws without the window's state.
#[derive(Clone)]
struct ProviderItem {
    name: ProviderName,
    failing: bool,
    tokens: Tokens,
}

impl ProviderItem {
    fn drawn(&self) -> gpui_kit::Div {
        let name = div().child(self.name.as_str().to_string());
        h_flex()
            .gap(px(6.))
            .items_center()
            .child(if self.failing {
                name.text_color(self.tokens.err)
            } else {
                name
            })
            .children(self.failing.then(|| Glyph::Faulty.element(&self.tokens)))
    }
}

impl SearchableListItem for ProviderItem {
    type Value = ProviderName;

    fn title(&self) -> SharedString {
        self.name.as_str().to_string().into()
    }

    fn display_title(&self) -> Option<AnyElement> {
        Some(self.drawn().into_any_element())
    }

    fn render(&self, _: &mut Window, _: &mut App) -> impl IntoElement {
        self.drawn()
    }

    fn value(&self) -> &ProviderName {
        &self.name
    }
}

/// The Provider select: made for the providers it lists, which of them fail,
/// and the `err` it draws them in.
struct ProviderSelect {
    made_for: (Vec<ProviderName>, Vec<bool>, Colour),
    state: Entity<SelectState<Vec<ProviderItem>>>,
    _changed: Subscription,
}

type Models = SearchableVec<SharedString>;

/// The Model select: the ids of one provider it was made for, and what saves
/// the one chosen in it.
struct ModelSelect {
    provider: Option<ProviderName>,
    ids: Vec<String>,
    /// The select's own focus handle while its menu is shut (the open menu's
    /// is its search field's).
    trigger: FocusHandle,
    state: Entity<SelectState<Models>>,
    _changed: Subscription,
}

/// Where the browsed provider's list stands, for the page.
enum ModelListing {
    /// Asked, not answered.
    Loading,
    /// Answered with these models.
    Models(Vec<String>),
    /// Answered with none.
    Empty,
    /// Not working: its config says so, or its server did not answer.
    Failed,
}

impl SettingsSheet {
    /// Defaults was opened: ask every provider for its models, and browse the
    /// default's provider.
    pub(super) fn enter_defaults(&mut self, cx: &mut Context<Self>) {
        let config = self.backend.saver.config();
        self.models.browsing = config
            .model
            .as_ref()
            .map(|model| model.provider.clone())
            .filter(|provider| config.provider_names().contains(provider))
            .or_else(|| config.provider_names().into_iter().next());
        self.models.details_open = false;
        if self.models.scripted {
            return;
        }
        let started = self.backend.bridge.run(async move {
            config
                .provider_names()
                .into_iter()
                .map(|provider| ModelList::start(provider, &config, ActionWords::App))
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
                                *list.state.lock().recover_poisoned(),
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
        self.models.model = None;
        cx.notify();
    }

    /// Save a change of the defaults and rebuild the agent from it, saying
    /// `message` when it is done. A choice that shows itself in the control
    /// that made it says nothing: only a failure speaks.
    pub(super) fn save_default(
        &mut self,
        message: Option<String>,
        change: impl Fn(&mut agent::Config) + 'static,
        cx: &mut Context<Self>,
    ) {
        if self.refuse_while_busy(cx) {
            return;
        }
        self.backend.saver.change(change);
        self.saved(message, Vec::new(), cx);
    }

    /// The model `id` of `provider` chosen as the default.
    fn choose_default_model(&mut self, provider: ProviderName, id: String, cx: &mut Context<Self>) {
        let model = ModelRef::new(provider, id);
        // The one already saved is not saved again: the agent is not rebuilt
        // for nothing.
        if self.backend.saver.config().model.as_ref() == Some(&model) {
            return;
        }
        self.save_default(None, move |cfg| cfg.model = Some(model.clone()), cx);
    }

    /// Where the list of `provider` stands, and what is wrong with it: its
    /// config says so, or its server did not answer.
    fn listing_of(
        &self,
        provider: Option<&ProviderName>,
        cfg: &agent::Config,
    ) -> (ModelListing, Option<ProviderProblem>) {
        let Some(provider) = provider else {
            return (ModelListing::Empty, None);
        };
        if let Some(problem) = problem_in(&self.models.lists, provider, cfg, ActionWords::App) {
            return (ModelListing::Failed, Some(problem));
        }
        let list = self
            .models
            .lists
            .iter()
            .find(|list| &list.provider == provider);
        let Some(list) = list else {
            return (ModelListing::Loading, None);
        };
        let state = list.state.lock().recover_poisoned();
        match &*state {
            ModelListState::Loading => (ModelListing::Loading, None),
            ModelListState::Loaded(models) if models.is_empty() => (ModelListing::Empty, None),
            ModelListState::Loaded(models) => (ModelListing::Models(models.clone()), None),
            // A failed list is the problem above.
            ModelListState::Error(_) => (ModelListing::Failed, None),
        }
    }

    #[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
    pub(super) fn defaults_page(
        &mut self,
        tokens: &Tokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let config = self.backend.saver.config();
        let names = config.provider_names();
        let browsing = self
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
        self.models.browsing.clone_from(&browsing);

        let (listing, problem) = self.listing_of(browsing.as_ref(), &config);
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
                problem_in(&self.models.lists, provider, &config, ActionWords::App).is_some()
            })
            .collect();
        let provider_state =
            self.provider_select(&names, failing, browsing.as_ref(), tokens, window, cx);
        let model_state =
            self.model_select(browsing.as_ref(), ids, default_id.as_deref(), window, cx);

        let hint = tokens.hint;
        let provider_row = kit::row(
            "defaults-provider",
            "Provider",
            Select::new(&provider_state)
                .id("defaults-provider-select")
                .accessibility_label("Provider")
                .placeholder(agent::present::Unset::NotSet.render())
                .disabled(names.is_empty())
                .w(px(SELECT_WIDTH)),
            None,
            tokens,
        );
        let model_control = Select::new(&model_state)
            .id("defaults-model-select")
            .accessibility_label("Model")
            .search_placeholder("Search models")
            .placeholder(placeholder)
            .disabled(!listed)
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
        if names.is_empty() {
            body.push(kit::note(
                "defaults-empty",
                "no providers yet: add one in Providers",
                Tone::Hint,
                tokens,
            ));
        }
        if !needs_fix {
            return kit::page(&self.scroll, "defaults", "Defaults", body, tokens);
        }
        let open = problem
            .as_ref()
            .and_then(|problem| problem.detail.as_ref())
            .map(|_| self.models.details_open);
        let mut line = h_flex().gap(px(10.)).items_center();
        if let Some(problem) = &problem {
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
        let target = browsing.clone();
        body.push(
            line.children(problem.is_some().then(|| div().flex_1()))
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
        if let Some(words) = problem
            .as_ref()
            .and_then(|problem| problem.detail.as_ref())
            .filter(|_| self.models.details_open)
        {
            body.push(kit::problem_details(
                "defaults-problem-details",
                words,
                mono(cx),
                tokens,
            ));
        }
        kit::page(&self.scroll, "defaults", "Defaults", body, tokens)
    }

    /// The Provider select for `names`, made the first time and kept after:
    /// its items are made again when the providers, which of them fail, or the
    /// colour they fail in changed, and it shows `wanted_provider` (the provider browsed)
    /// whatever it showed.
    #[expect(clippy::too_many_arguments, reason = "over the 6-parameter limit")]
    fn provider_select(
        &mut self,
        names: &[ProviderName],
        failing: Vec<bool>,
        wanted_provider: Option<&ProviderName>,
        tokens: &Tokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<SelectState<Vec<ProviderItem>>> {
        let items = |names: &[ProviderName], failing: &[bool]| -> Vec<ProviderItem> {
            names
                .iter()
                .zip(failing)
                .map(|(name, failing)| ProviderItem {
                    name: name.clone(),
                    failing: *failing,
                    tokens: *tokens,
                })
                .collect()
        };
        let made_for = (names.to_vec(), failing.clone(), tokens.err);
        if let Some(kept) = &mut self.models.provider {
            let state = kept.state.clone();
            // Which providers fail changes on the poll, as a slow server gives
            // up: the items are drawn again, and the menu's cursor and search
            // are left where the person has them. Only other providers move
            // the selection.
            let renamed = kept.made_for.0 != made_for.0;
            if kept.made_for != made_for {
                state.update(cx, |state, cx| {
                    state.set_items(items(names, &failing), window, cx);
                });
                kept.made_for = made_for;
            }
            // The committed provider, not the menu's cursor, which the arrows
            // move while it is open.
            if renamed || state.read(cx).selected_value() != wanted_provider {
                state.update(cx, |state, cx| match wanted_provider {
                    Some(provider) => state.set_selected_value(provider, window, cx),
                    None => state.set_selected_index(None, window, cx),
                });
            }
            return state;
        }
        let at = wanted_provider
            .and_then(|wanted_provider| names.iter().position(|name| name == wanted_provider));
        let list = items(names, &failing);
        let state = cx.new(|cx| SelectState::new(list, at.map(IndexPath::new), window, cx));
        let changed = cx.subscribe_in(
            &state,
            window,
            |settings, _, event: &SelectEvent<Vec<ProviderItem>>, _, cx| {
                let SelectEvent::Confirm(Some(provider)) = event else {
                    return;
                };
                settings.models.browsing = Some(provider.clone());
                settings.models.details_open = false;
                cx.notify();
            },
        );
        self.models.provider = Some(ProviderSelect {
            made_for,
            state: state.clone(),
            _changed: changed,
        });
        state
    }

    /// The Model select for `provider`'s `ids`, made again when either
    /// changes, showing `want` (the default's id, when the default is of this
    /// provider) whatever it showed. It searches the ids as they are typed; a
    /// choice saves the default at once.
    fn model_select(
        &mut self,
        provider: Option<&ProviderName>,
        ids: Vec<String>,
        want: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<SelectState<Models>> {
        let at = want.and_then(|want| ids.iter().position(|id| id == want));
        if let Some(kept) = &self.models.model {
            if kept.provider.as_ref() == provider && kept.ids == ids {
                let state = kept.state.clone();
                // The committed id, not the menu's cursor. Setting the value
                // clears the search, so it is set only when it differs.
                let shown = state
                    .read(cx)
                    .selected_value()
                    .map(|shown| shown.as_ref().to_string());
                if shown.as_deref() != want {
                    state.update(cx, |state, cx| {
                        state.set_selected_index(at.map(IndexPath::new), window, cx);
                    });
                }
                return state;
            }
        }
        let items: Vec<SharedString> = ids.iter().cloned().map(SharedString::from).collect();
        let state = cx.new(|cx| {
            SelectState::new(Models::new(items), at.map(IndexPath::new), window, cx)
                .searchable(true)
        });
        let saved_for = provider.cloned();
        let changed = cx.subscribe_in(
            &state,
            window,
            move |settings, _, event: &SelectEvent<Models>, _, cx| {
                let (SelectEvent::Confirm(Some(id)), Some(provider)) = (event, &saved_for) else {
                    return;
                };
                settings.choose_default_model(provider.clone(), id.to_string(), cx);
            },
        );
        let trigger = state.read(cx).focus_handle(cx);
        self.models.model = Some(ModelSelect {
            provider: provider.cloned(),
            ids,
            trigger,
            state: state.clone(),
            _changed: changed,
        });
        state
    }

    /// Whether the Model menu is open.
    pub(super) fn model_menu_open(&self, window: &Window, cx: &App) -> bool {
        self.models
            .model
            .as_ref()
            .is_some_and(|select| kit::menu_is_open(&select.state, &select.trigger, window, cx))
    }

    /// The provider the Provider select shows, for a test.
    #[must_use]
    pub fn default_provider_shown(&self, cx: &App) -> Option<String> {
        let select = self.models.provider.as_ref()?;
        let shown = select.state.read(cx).selected_value()?;
        Some(shown.as_str().to_string())
    }

    /// The model the Model select shows, for a test.
    #[must_use]
    pub fn default_model_shown(&self, cx: &App) -> Option<String> {
        let select = self.models.model.as_ref()?;
        let shown = select.state.read(cx).selected_value()?;
        Some(shown.as_ref().to_string())
    }

    /// Effort and thinking: two rows, each its name and what it does on the
    /// left and its control on the right, as a capability's row: Thinking a
    /// switch, Effort a select of the levels. Either says `locked`, with the
    /// reason as its description, where the engine or model offers none.
    pub(super) fn effort_page(
        &mut self,
        tokens: &Tokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let config = self.backend.saver.config();
        let facts = Facts::new(config.clone(), config.model.clone());
        let Some(provider) = config.model.as_ref().map(|model| model.provider.clone()) else {
            self.models.effort = None;
            let body = vec![kit::note(
                "effort-empty",
                agent::present::NO_MODEL_YET,
                Tone::Hint,
                tokens,
            )];
            return kit::page(&self.scroll, "effort", "Effort and thinking", body, tokens);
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
        let mut rows = Vec::new();
        if let Some(first) = thinking.first() {
            let (control, words) = if let Some(why) = first.locked {
                (kit::locked_word(tokens), why)
            } else {
                let on = thinking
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
        if let Some(first) = effort.first() {
            let (control, words) = if let Some(why) = first.locked {
                self.models.effort = None;
                (kit::locked_word(tokens), why)
            } else {
                let levels: Vec<&'static str> = facts.effort_levels();
                let chosen = effort
                    .iter()
                    .find(|choice| choice.chosen)
                    .map(|choice| choice.id.clone());
                let state = self.effort_select(&provider, levels, chosen.as_deref(), window, cx);
                let select = Select::new(&state)
                    .id("effort-effort-select")
                    .accessibility_label(EFFORT_GROUP)
                    .placeholder(agent::present::Unset::NotSet.render())
                    .w(px(160.))
                    .into_any_element();
                (select, choices::EFFORT_DESCRIPTION)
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
        kit::page(&self.scroll, "effort", "Effort and thinking", body, tokens)
    }

    /// The Effort select for `provider`'s `levels`, made again when either
    /// changes, showing `chosen` (the config's level) whatever it showed.
    fn effort_select(
        &mut self,
        provider: &ProviderName,
        levels: Vec<&'static str>,
        chosen: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<SelectState<Vec<&'static str>>> {
        let at = chosen.and_then(|chosen| levels.iter().position(|level| *level == chosen));
        if let Some(kept) = &self.models.effort {
            if kept.provider == *provider && kept.levels == levels {
                let state = kept.state.clone();
                // The committed level, not the menu's cursor, which the
                // arrows move while it is open.
                let shown = state.read(cx).selected_value().copied();
                if shown != at.map(|level_index| levels[level_index]) {
                    state.update(cx, |state, cx| {
                        state.set_selected_index(at.map(IndexPath::new), window, cx);
                    });
                }
                return state;
            }
        }
        let items = levels.clone();
        let state = cx.new(|cx| SelectState::new(items, at.map(IndexPath::new), window, cx));
        let saved_for = provider.clone();
        let changed = cx.subscribe_in(
            &state,
            window,
            move |settings, _, event: &SelectEvent<Vec<&'static str>>, _, cx| {
                let SelectEvent::Confirm(Some(level)) = event else {
                    return;
                };
                settings.save_reasoning(&saved_for, level, cx);
            },
        );
        self.models.effort = Some(EffortSelect {
            provider: provider.clone(),
            levels,
            state: state.clone(),
            _changed: changed,
        });
        state
    }

    /// An effort level or the thinking switch chosen as the default for
    /// `provider`.
    fn save_reasoning(&mut self, provider: &ProviderName, id: &str, cx: &mut Context<Self>) {
        let provider = provider.clone();
        if let Some(state) = id.strip_prefix(THINKING_ID) {
            let (saved_for, state) = (provider.clone(), state.to_string());
            let message = agent::commands::plan::thinking_message(&state, provider.as_str());
            self.save_default(
                Some(message),
                move |cfg| cfg.set_thinking(&saved_for, &state),
                cx,
            );
        } else {
            let config = self.backend.saver.config();
            let thinking_off = config.thinking(&provider) == "off";
            let (saved_for, level) = (provider.clone(), id.to_string());
            let message =
                agent::commands::plan::effort_message(&level, provider.as_str(), thinking_off);
            self.save_default(
                Some(message),
                move |cfg| cfg.set_effort(&saved_for, &level),
                cx,
            );
        }
    }

    pub(super) fn permissions_page(
        &mut self,
        tokens: &Tokens,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let current = Facts::new(self.backend.saver.config(), None).mode();
        let mut body = vec![kit::note(
            "permissions-note",
            "What lulu asks before it changes your files or machine, or reads beyond the workspace. ⇧⇥ in the composer cycles the mode for the session in front of you.",
            Tone::Muted,
            tokens,
        )];
        for mode in Mode::ALL {
            body.push(kit::choice(
                ("permission", mode as usize),
                mode.as_str(),
                mode.blurb(),
                mode == current,
                tokens,
                cx.listener(move |settings, _, _, cx| {
                    let message = saved_as_default(SessionSetting::Mode, mode.as_str(), None);
                    settings.save_default(
                        Some(message),
                        move |cfg| cfg.set_permission_mode(mode.as_str()),
                        cx,
                    );
                }),
            ));
        }
        kit::page(&self.scroll, "permissions", "Permissions", body, tokens)
    }

    pub(super) fn profiles_page(&mut self, tokens: &Tokens, cx: &mut Context<Self>) -> AnyElement {
        let current = self.backend.saver.config().profile();
        let mut body = vec![kit::note(
            "profiles-note",
            "Which convention files lulu reads, and the skills it loads.",
            Tone::Muted,
            tokens,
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
                tokens,
                cx.listener(move |settings, _, _, cx| {
                    let message = agent::commands::plan::profile_message(profile);
                    settings.save_default(Some(message), move |cfg| cfg.set_profile(profile), cx);
                }),
            ));
        }
        kit::page(&self.scroll, "profiles", "Profiles", body, tokens)
    }
}

#[cfg(test)]
impl SettingsSheet {
    /// The Defaults page's lists, for a test: the Provider select, its
    /// provider chosen and the names it was made for, and the Model select,
    /// its id chosen and the provider it was made for.
    pub(super) fn defaults_lists(&self, cx: &App) -> Vec<super::tests::ListShown> {
        use super::tests::ListShown;
        let mut lists = Vec::new();
        if let Some(select) = &self.models.provider {
            let selected = select
                .state
                .read(cx)
                .selected_value()
                .map(|value| format!("{value:?}"));
            let made_for = Some(format!("{:?}", select.made_for.0));
            lists.push(ListShown::new(
                "provider",
                select.state.entity_id(),
                selected,
                made_for,
            ));
        }
        if let Some(select) = &self.models.model {
            let selected = select
                .state
                .read(cx)
                .selected_value()
                .map(|value| format!("{value:?}"));
            let made_for = Some(format!("{:?}", select.provider));
            lists.push(ListShown::new(
                "model",
                select.state.entity_id(),
                selected,
                made_for,
            ));
        }
        lists
    }

    /// The Effort page's select, for a test: its level chosen and the
    /// provider it was made for.
    pub(super) fn effort_list(&self, cx: &App) -> Option<super::tests::ListShown> {
        let select = self.models.effort.as_ref()?;
        let selected = select
            .state
            .read(cx)
            .selected_value()
            .map(|value| format!("{value:?}"));
        let made_for = Some(select.provider.to_string());
        let entity = select.state.entity_id();
        Some(super::tests::ListShown::new(
            "effort", entity, selected, made_for,
        ))
    }

    /// The provider the Defaults page browses, for a test.
    pub(super) fn browsing(&self) -> Option<&ProviderName> {
        self.models.browsing.as_ref()
    }

    /// Browse `provider` on the Defaults page, as choosing it in the
    /// Provider select does, for a test.
    pub(super) fn browse(&mut self, provider: Option<ProviderName>) {
        self.models.browsing = provider;
    }
}
