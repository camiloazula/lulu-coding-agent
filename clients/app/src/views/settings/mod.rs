//! The Settings sheet: fifteen sections on the left in four
//! groups and the section's content on the right, drawn inside the sheet the
//! window hosts (`views::shell`'s `sheet`), with a search field over the
//! section list (`search`). Every field saves as you leave it,
//! through the SDK's operations (`agent::provider_ops`,
//! `agent::provider_form`, `agent::capability_rows`, `agent::mcp_config`, the
//! config writer), the way the terminal UI's sheets do, with the same rules
//! and the same words. The sheet is the saved config; the tray's popovers are
//! the session's.

mod app_prefs;
mod appearance;
mod backend;
mod capabilities;
mod context;
mod fields;
pub mod index;
pub mod jobs;
mod keys;
pub mod kit;
mod mcp_servers;
mod model_pages;
mod opening;
mod picker;
pub mod plugins;
mod providers;
mod security;
mod settings_search;
pub mod skills;
#[cfg(test)]
mod tests;

use gpui_kit::component::input::{MoveDown, MoveUp};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, point, px, AnyElement, App, Context, EventEmitter, FocusHandle, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, ScrollHandle, StatefulInteractiveElement as _,
    Styled as _, TestSupportExt as _, Window,
};

use self::app_prefs::{EditorShown, LogsShown};
use self::appearance::AppearanceShown;
pub(in crate::views) use self::appearance::{put_in_force, stepped};
pub(super) use self::backend::{register, unregister};
pub use self::backend::{Hub, Integrations, SettingsBackend};
use self::capabilities::{CapabilitiesShown, WebSearchShown};
use self::context::ContextShown;
use self::fields::{Fields, TextBox};
pub use self::index::{Needs, PageRow, SettingsTarget};
use self::kit::Tone;
use self::mcp_servers::McpShown;
use self::model_pages::{DefaultsShown, EffortShown};
use self::opening::remembered;
pub use self::opening::{current, open, open_plugins, open_skills, open_with, Show};
use self::plugins::PluginsShown;
use self::providers::ProvidersShown;
use self::security::SecurityShown;
use self::skills::SkillsShown;
use super::shell::{self, Close, SECTIONS_WIDTH};
use super::{Link, SessionView};
use crate::icons::PageIcon;
use crate::nav_sections::{NavGroup, NavSection};
use crate::theme::{space, tokens, TextRole, Tokens, Type as _};

/// The Settings page, drawn inside the sheet.
pub struct SettingsSheet {
    section: NavSection,
    backend: SettingsBackend,
    fields: Fields,
    /// The search field at the head of the section list.
    search: settings_search::SettingsSearch,
    /// The page's scroll: a search moves it to bring a setting into view.
    scroll: ScrollHandle,
    /// The row a search took the sheet to, marked until something else is
    /// pressed or another section shows.
    aim: Option<kit::SearchAim>,
    /// The sheet has just been taken to a row: the next draw gives its text
    /// box the keyboard and has the page bring the row into view.
    arrival: Option<PageRow>,
    providers: providers::ProvidersPageState,
    app_prefs: app_prefs::AppPrefsPageState,
    /// The Appearance page's selects and fonts, once it has been drawn.
    appearance: appearance::AppearancePageState,
    /// The colour picker, while it is open.
    picker: Option<picker::OpenPicker>,
    models: model_pages::ModelPagesState,
    /// The Context page's report from the agent.
    context: context::ContextPageState,
    capabilities: capabilities::CapabilitiesPageState,
    mcp_servers: mcp_servers::McpPageState,
    skills: skills::SkillsPageState,
    plugins: plugins::PluginsPageState,
    /// The Security page, as last built.
    security: security::SecurityPageState,
    /// The last words the sheet said, and how.
    status: Option<(Tone, String)>,
    /// Takes the keyboard when a field is left with `esc`, so the next `esc`
    /// is the sheet's.
    focus: FocusHandle,
}

impl SettingsSheet {
    /// The sheet on `show`: the section it names, else the one last shown.
    pub fn new(
        backend: SettingsBackend,
        show: &Show,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut this = Self {
            section: remembered(cx).section,
            backend,
            fields: Fields::default(),
            search: settings_search::SettingsSearch::new(window, cx),
            scroll: ScrollHandle::new(),
            aim: None,
            arrival: None,
            providers: providers::ProvidersPageState::default(),
            app_prefs: app_prefs::AppPrefsPageState::default(),
            appearance: appearance::AppearancePageState::default(),
            picker: None,
            models: model_pages::ModelPagesState::default(),
            context: context::ContextPageState::default(),
            capabilities: capabilities::CapabilitiesPageState::default(),
            mcp_servers: mcp_servers::McpPageState::default(),
            skills: skills::SkillsPageState::default(),
            plugins: plugins::PluginsPageState::default(),
            security: security::SecurityPageState::default(),
            status: None,
            focus: cx.focus_handle(),
        };
        this.watch_keys(cx);
        this.show(show, window, cx);
        // The search field has the keyboard from the start, as Help's has: a
        // letter typed finds a setting, and `esc` is the sheet's.
        this.focus_search(window, cx);
        this
    }

    /// Show `show.section`, or the one last shown, at `show.place`.
    pub fn show(&mut self, show: &Show, window: &mut Window, cx: &mut Context<Self>) {
        let section = show.section.unwrap_or(self.section);
        self.open_section(section, window, cx);
        match &show.place {
            SettingsTarget::Top => {}
            SettingsTarget::Provider(provider) => self.select_provider(provider.clone(), cx),
            SettingsTarget::Server(id) => self.open_mcp(id.clone(), cx),
            SettingsTarget::Row(spot) => self.aim_at(spot.clone(), cx),
        }
    }

    /// Take the sheet to the row `spot` of the page on show: what the page must
    /// show to draw it is brought about (a form of the kind the row belongs to,
    /// a capability's settings), it is marked, and the next draw brings it into
    /// view and gives its text box the keyboard.
    fn aim_at(&mut self, spot: PageRow, cx: &mut Context<Self>) {
        match &spot.needs {
            Needs::Nothing | Needs::Reasoning | Needs::Model | Needs::Session => {}
            Needs::Provider { openai } => self.open_provider_of_kind(*openai, cx),
            Needs::Server(transport) => self.open_server_of_kind(*transport, cx),
            Needs::Expanded(id) => self.expand_capability(id.clone()),
        }
        self.aim = Some(kit::SearchAim::new(spot.id.clone()));
        self.arrival = Some(spot);
        cx.notify();
    }

    /// The section on show, for a test.
    #[must_use]
    pub fn section(&self) -> NavSection {
        self.section
    }

    /// Whether a search marked a row of the page: the page drew the element
    /// the search aimed at, in the last frame, for a test.
    #[must_use]
    pub fn marked(&self) -> bool {
        self.aim.as_ref().is_some_and(|aim| aim.bounds().is_some())
    }

    /// Where the page laid out the element a search aimed at, in the last
    /// frame, for a test.
    #[must_use]
    pub fn marked_bounds(&self) -> Option<gpui_kit::Bounds<gpui_kit::Pixels>> {
        self.aim.as_ref().and_then(kit::SearchAim::bounds)
    }

    /// How far the page is scrolled down (zero at its top), for a test.
    #[must_use]
    pub fn scrolled(&self) -> gpui_kit::Pixels {
        -self.scroll.offset().y
    }

    /// The last words said, for a test.
    #[must_use]
    pub fn status(&self) -> Option<&(Tone, String)> {
        self.status.as_ref()
    }

    /// Whether a key is being written, for a test.
    #[must_use]
    pub fn saving_key(&self) -> bool {
        self.backend.saver.key_busy().is_some()
    }

    fn open_section(&mut self, section: NavSection, window: &mut Window, cx: &mut Context<Self>) {
        // A field of the page being left may have the keyboard; it is not drawn
        // on the next page, and `esc` must still be the sheet's. The keyboard
        // goes to the search field, as Help's stays in its own: a section
        // chosen, by a click or by a row found, leaves letters searching.
        // A picker is for the page it was opened on, and a colour it has put in
        // force is saved as it goes; it gives the keyboard back first.
        self.close_picker(window, cx);
        self.focus_search(window, cx);
        self.aim = None;
        self.arrival = None;
        if self.section != section {
            self.status = None;
            self.scroll.set_offset(point(px(0.), px(0.)));
            // A question asked on the page being left goes with it.
            self.providers.asking_delete = false;
            self.providers.menu = None;
            self.mcp_servers.asking_delete = false;
            self.plugins.leave();
        }
        self.section = section;
        let mut now = remembered(cx);
        now.section = section;
        cx.set_global(now);
        match section {
            NavSection::Skills => self.skills.forget(),
            NavSection::Security => self.security.forget(),
            NavSection::Plugins => self.plugins_enter(cx),
            NavSection::Providers => self.enter_providers(cx),
            NavSection::Defaults => self.enter_defaults(cx),
            NavSection::Mcp => self.enter_mcp(cx),
            _ => {}
        }
        cx.notify();
    }

    /// Say something under the content.
    fn say(&mut self, tone: Tone, words: impl Into<String>, cx: &mut Context<Self>) {
        self.status = Some((tone, words.into()));
        cx.notify();
    }

    /// Refuse to start an edit while a key is being written: nothing else
    /// changes until the keyring answers.
    fn refuse_while_busy(&mut self, cx: &mut Context<Self>) -> bool {
        if self.backend.saver.key_busy().is_none() {
            return false;
        }
        self.say(
            Tone::Err,
            "Still waiting for API key save; nothing was changed.",
            cx,
        );
        true
    }

    /// A switch's handler that changes this sheet.
    pub(super) fn on_switch(
        cx: &mut Context<Self>,
        change: impl Fn(&mut Self, bool, &mut Context<Self>) + 'static,
    ) -> impl Fn(&bool, &mut Window, &mut App) + 'static {
        let this = cx.entity().downgrade();
        move |on, _, cx| {
            let on = *on;
            let _ = this.update(cx, |settings, cx| change(settings, on, cx));
        }
    }

    // -- drawing --------------------------------------------------------

    /// The left column: the search field over the section list, which gives
    /// way to the rows the search found while the field holds text.
    fn nav(&self, tokens: &Tokens, cx: &mut Context<Self>) -> AnyElement {
        let list = if self.searching() {
            self.found_list(tokens, cx)
        } else {
            self.section_list(tokens, cx)
        };
        v_flex()
            .id("settings-sections")
            .test_support()
            .w(px(SECTIONS_WIDTH))
            .flex_none()
            .h_full()
            .bg(tokens.sunk)
            .border_r_1()
            .border_color(tokens.line)
            // `↑ ↓` walk the rows found; a single-line field has no use for
            // them.
            .capture_action(cx.listener(|settings, _: &MoveUp, _, cx| {
                if settings.move_found(-1, cx) {
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|settings, _: &MoveDown, _, cx| {
                if settings.move_found(1, cx) {
                    cx.stop_propagation();
                }
            }))
            .child(shell::search_field(
                "settings-search",
                &self.search.input,
                tokens,
            ))
            .child(
                v_flex()
                    .id("settings-section-list")
                    .test_support()
                    .flex_1()
                    .min_h_0()
                    .py(px(10.))
                    .overflow_y_scroll()
                    .track_scroll(&self.search.scroll)
                    .children(list),
            )
            .into_any_element()
    }

    /// The sections in their four groups.
    fn section_list(&self, tokens: &Tokens, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let current = self.section;
        NavGroup::ALL
            .into_iter()
            .map(|group| {
                v_flex()
                    .child(
                        div()
                            .px(px(20.))
                            .pt(px(space::LARGE))
                            .pb(px(space::SMALL))
                            .slot(TextRole::Meta, tokens)
                            .strong()
                            .text_color(tokens.hint)
                            .child(group.name()),
                    )
                    .children(group.sections().map(|section| {
                        let here = section == current;
                        let paint = if here { tokens.text } else { tokens.muted };
                        h_flex()
                            .id(("settings-section", section as usize))
                            .test_support()
                            .gap(px(10.))
                            .items_center()
                            .px(px(space::LARGE + space::XS))
                            .h(px(space::row(tokens.size)))
                            .cursor_pointer()
                            .text_color(paint)
                            .border_l_2()
                            .border_color(if here { tokens.accent } else { tokens.clear() })
                            .when(here, |item| item.bg(tokens.raised))
                            .aria_label(section.name())
                            .child(PageIcon::Settings(section).painted(paint).flex_none())
                            .child(
                                div()
                                    .id(("settings-section-name", section as usize))
                                    .test_support()
                                    .min_w_0()
                                    .truncate()
                                    .child(section.name()),
                            )
                            .on_click(cx.listener(move |settings, _, window, cx| {
                                settings.open_section(section, window, cx);
                            }))
                    }))
                    .into_any_element()
            })
            .collect()
    }

    /// The words under the content: the last thing said.
    fn status_line(&self, tokens: &Tokens) -> Option<AnyElement> {
        let (tone, words) = self.status.as_ref()?;
        Some(
            div()
                .id("settings-status")
                .test_support()
                .flex_none()
                .px(px(28.))
                .py(px(8.))
                .border_t_1()
                .border_color(tokens.line)
                .slot(TextRole::Meta, tokens)
                .text_color(tone.colour(tokens))
                .child(words.clone())
                .into_any_element(),
        )
    }
}

impl Render for SettingsSheet {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = *tokens(cx);
        self.fields.begin_frame();
        // What Settings › Skills lists and the search finds, read again only
        // when it went stale or the session in front changed.
        let _ = self.skills_found(cx);
        let _ = self.plugins_found(cx);
        self.note_session(cx);
        let aim = self.aim.clone();
        // Where the element was is only what this frame says: a page that
        // does not draw it leaves it unplaced.
        if let Some(aim) = &aim {
            aim.forget();
        }
        let content = kit::aiming(aim.as_ref(), || match self.section {
            NavSection::Providers => ProvidersShown::of(self, window, cx).draw(self, &tokens, cx),
            NavSection::Defaults => {
                DefaultsShown::of(self, &tokens, window, cx).draw(self, &tokens, cx)
            }
            NavSection::Effort => EffortShown::of(self, window, cx).draw(self, &tokens, cx),
            NavSection::Context => ContextShown::of(self, window, cx).draw(self, &tokens, cx),
            NavSection::Permissions => self.permissions_page(&tokens, cx),
            NavSection::Security => SecurityShown::of(self, window, cx).draw(self, &tokens, cx),
            NavSection::Profiles => self.profiles_page(&tokens, cx),
            NavSection::Capabilities => {
                CapabilitiesShown::of(self, window, cx).draw(self, &tokens, cx)
            }
            NavSection::Skills => SkillsShown::of(self, window, cx).draw(self, &tokens, cx),
            NavSection::Plugins => PluginsShown::of(self, window, cx).draw(self, &tokens, cx),
            NavSection::Mcp => McpShown::of(self, window, cx).draw(self, &tokens, cx),
            NavSection::WebSearch => WebSearchShown::of(self, window, cx).draw(self, &tokens, cx),
            NavSection::Editor => EditorShown::of(self, window, cx).draw(self, &tokens, cx),
            NavSection::Appearance => {
                AppearanceShown::of(self, &tokens, window, cx).draw(self, &tokens, window, cx)
            }
            NavSection::Logs => LogsShown::of(self, window, cx).draw(self, &tokens, cx),
        });
        self.release_gone_fields(window, cx);
        self.arrive(window, cx);
        let nav = self.nav(&tokens, cx);
        let status = self.status_line(&tokens);
        // The sheet around it keeps the key context and the keys that close
        // it (`shell`'s `sheet`).
        h_flex()
            .id("settings")
            .test_support()
            .track_focus(&self.focus)
            .capture_any_mouse_down(cx.listener(
                |settings, event: &gpui_kit::MouseDownEvent, window, cx| {
                    settings.leave_focused(event.position, window, cx);
                },
            ))
            .size_full()
            .text_color(tokens.text)
            .slot(TextRole::Ui, &tokens)
            .child(nav)
            .child(
                v_flex()
                    .id("settings-content")
                    .test_support()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .child(div().flex_1().min_h_0().child(content))
                    .children(status),
            )
    }
}

impl EventEmitter<Close> for SettingsSheet {}

impl SettingsSheet {
    /// Something was pressed outside the fields being typed in: leave every one
    /// that holds what it did not show, so a button or a row sees the typed
    /// values (Create provider with the key just typed, Test connection, a
    /// section change). Focus does not move on a press of a plain element, so no
    /// `Blur` says it; this does. A press inside the field that has the keyboard
    /// is the caret moving, not a leaving.
    fn leave_focused(
        &mut self,
        at: gpui_kit::Point<gpui_kit::Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The row a search marked is marked until something is pressed.
        if self.aim.take().is_some() {
            cx.notify();
        }
        self.leave_dirty(Some(at), window, cx);
    }

    /// `esc`, the sheet's ladder: the search, then an open list, then an
    /// open delete question, then a field that has the keyboard (left, and
    /// saved as any leaving saves it), then the sheet. A widget with an `esc`
    /// of its own has taken it before this.
    pub(in crate::views) fn escape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.clear_search(window, cx) {
            return;
        }
        // The colour picker is drawn by the sheet, and `esc` closes it with the
        // colour it shows kept: it goes before the sheet does.
        if self.close_picker(window, cx) {
            return;
        }
        // The menu of a searchable select that is open (Model, Font): its
        // search field has the keyboard, and the key would close the sheet.
        if self.model_menu_open(window, cx) || self.font_menu_open(window, cx) {
            window.dispatch_action(Box::new(gpui_kit::base::actions::Cancel), cx);
            return;
        }
        // The Protocol and Engine lists, the Add plugin menu, an install's
        // plan and the delete questions are drawn by the sheet, with no
        // keyboard of their own: they go first.
        if self.providers.menu.take().is_some()
            || (self.section == NavSection::Plugins && self.plugins.dismiss())
        {
            cx.notify();
        } else if self.providers.asking_delete || self.mcp_servers.asking_delete {
            self.providers.asking_delete = false;
            self.mcp_servers.asking_delete = false;
            cx.notify();
        } else if self.editing(window, cx) {
            self.leave_for_close(window, cx);
            window.focus(&self.focus, cx);
            cx.notify();
        } else {
            self.close(window, cx);
        }
    }

    /// The row a search took the sheet to has been drawn: its text box takes
    /// the keyboard if the page drew it (a box made for another page is not
    /// drawn, and the keyboard stays with the search field), and once the frame
    /// has laid it out the page scrolls to bring it into view (and draws again)
    /// unless the sheet has been taken somewhere else by then.
    fn arrive(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(spot) = self.arrival.take() else {
            return;
        };
        let drawn = spot.field.filter(|key| self.fields.drawn.contains(key));
        if let Some(field) = drawn.and_then(|key| self.fields.inputs.get(&key)) {
            field.state.update(cx, |state, cx| state.focus(window, cx));
        }
        let Some(aim) = self.aim.clone() else {
            return;
        };
        let sheet = cx.entity().downgrade();
        window.on_next_frame(move |_, cx| {
            let _ = sheet.update(cx, |settings, cx| {
                // Another aim, or none, is another page's offset to keep.
                if settings.aim.as_ref().is_some_and(|now| now.same(&aim)) {
                    aim.reveal(&settings.scroll);
                    cx.notify();
                }
            });
        });
    }

    /// A field is being edited: it has the keyboard.
    #[must_use]
    pub fn editing(&self, window: &Window, cx: &App) -> bool {
        self.fields
            .inputs
            .values()
            .any(|field| gpui_kit::Focusable::focus_handle(&field.state, cx).is_focused(window))
    }

    /// Close the sheet (it tells the window, which takes it away), saving a
    /// field mid-edit first: `esc`, `⌘W`, the `×` and a press on the scrim end
    /// here.
    pub(in crate::views) fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.leave_for_close(window, cx);
        cx.emit(Close);
    }

    /// The sheet is closing or giving way to Help, with a field mid-edit: save
    /// it first, as leaving it does.
    pub(in crate::views) fn leave_for_close(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A colour the picker has put in force and not saved is saved too.
        self.close_picker(window, cx);
        self.plugins.leave();
        self.leave_dirty(None, window, cx);
    }

    fn leave_dirty(
        &mut self,
        pressed: Option<gpui_kit::Point<gpui_kit::Pixels>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut dirty: Vec<(String, String)> = Vec::new();
        let mut left_alone = false;
        for (id, field) in &self.fields.inputs {
            let text = field.state.read(cx).value().to_string();
            let focused = gpui_kit::Focusable::focus_handle(&field.state, cx).is_focused(window);
            // A secret's eye is in its box: a press on it is not a leaving.
            let inside = pressed.is_some_and(|at| {
                field.state.read(cx).input_bounds().contains(&at)
                    || field.reach.get().is_some_and(|reach| reach.contains(&at))
            });
            if text == field.shown {
                // The accent box left as it was: if `Custom` was chosen for
                // it, nothing was typed, and the select goes back.
                left_alone |= id == "a.accent" && !(focused && inside);
                continue;
            }
            if focused && inside {
                continue;
            }
            dirty.push((id.clone(), text));
        }
        if left_alone && self.appearance.custom_left_unchanged() {
            cx.notify();
        }
        dirty.sort();
        for (id, text) in dirty {
            self.leave_field(&id, text, window, cx);
        }
    }
}
