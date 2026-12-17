//! The Settings sheet's search (`app.md` §10): a field at the head of the
//! section list that matches every row the pages draw (`super::index`) with
//! the palette's rules (`crate::palette_entries::find_settings`). With text in it the
//! section list gives way to the rows found, grouped by section; `↑ ↓` move
//! over them, scrolling the list to the marked one, and `enter` or a click
//! takes the sheet to the row (the section, the provider or server, the row
//! brought into view and its text box given the keyboard) and the field
//! clears.
//!
//! The field is not one of the page's (`SettingsSheet::fields`): it saves
//! nothing, and is never "being edited" in the sheet's `esc` ladder's sense.

use std::cell::Cell;

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::v_flex;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, point, px, AnyElement, App, AppContext as _, Context, Entity, InteractiveElement as _,
    IntoElement, ParentElement as _, ScrollHandle, StatefulInteractiveElement as _, Styled as _,
    Subscription, TestSupportExt as _, Window,
};

use super::{index, SettingsSheet};
use crate::palette_entries::{find_settings, SettingHit};
use crate::theme::{TextRole, Tokens, Type as _};
use crate::views::palette::marked;

/// The search field and what it holds.
pub(super) struct SettingsSearch {
    pub(super) input: Entity<InputState>,
    query: String,
    /// The row of the list found that `enter` opens.
    at: usize,
    /// The list's scroll.
    pub(super) scroll: ScrollHandle,
    /// The marked row moved by this much (`-1`: up, or a new search): the
    /// next draw scrolls the list to it, once, so a wheel scroll stays where
    /// it was put.
    follow: Cell<Option<isize>>,
    _typing: Subscription,
    _entering: Subscription,
}

impl SettingsSearch {
    pub(super) fn new(window: &mut Window, cx: &mut Context<SettingsSheet>) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Search"));
        let typing = cx.observe(&input, |settings, input, cx| {
            let query = input.read(cx).value().to_string();
            if settings.search.query != query {
                settings.search.query = query;
                settings.search.restart();
            }
            cx.notify();
        });
        let entering = cx.subscribe_in(
            &input,
            window,
            |settings, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    let at = settings.search.at;
                    settings.open_found(at, window, cx);
                }
            },
        );
        Self {
            input,
            query: String::new(),
            at: 0,
            scroll: ScrollHandle::new(),
            follow: Cell::new(None),
            _typing: typing,
            _entering: entering,
        }
    }
}

impl SettingsSearch {
    /// A new query: the first row is marked and the list starts at its top.
    fn restart(&mut self) {
        self.at = 0;
        self.scroll.set_offset(point(px(0.), px(0.)));
        self.follow.set(Some(-1));
    }
}

impl SettingsSheet {
    /// The search field's text, for a test.
    #[must_use]
    pub fn query(&self) -> &str {
        &self.search.query
    }

    /// Whether the search field has the keyboard, for a test.
    #[must_use]
    pub fn search_focused(&self, window: &Window, cx: &App) -> bool {
        gpui_kit::Focusable::focus_handle(&self.search.input, cx).is_focused(window)
    }

    /// The row of the list found that `enter` opens, for a test.
    #[must_use]
    pub fn found_at(&self) -> usize {
        self.search.at
    }

    /// The search field takes the keyboard.
    pub(super) fn focus_search(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.search
            .input
            .update(cx, |input, cx| input.focus(window, cx));
    }

    /// Search for `query`, as typing in the field does.
    pub fn set_search(&mut self, query: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.search.query = query.to_string();
        self.search.restart();
        self.search
            .input
            .update(cx, |input, cx| input.set_value(query, window, cx));
        cx.notify();
    }

    /// `esc` on the field: clear it. Whether there was anything to clear.
    pub(super) fn clear_search(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.search.query.is_empty() {
            return false;
        }
        self.set_search("", window, cx);
        true
    }

    /// The rows the field finds now: every row of the pages, and the config's
    /// providers, servers, capabilities and Web search members.
    pub fn found(&self) -> Vec<SettingHit> {
        let registry = self
            .backend
            .integrations
            .as_ref()
            .map(|integrations| integrations.registry.clone());
        let mut settings = index::settings(
            index::IndexSources {
                cfg: &self.session_config(),
                global_cfg: &self.backend.saver.global(),
                registry: registry.as_deref(),
                skills: self.skills.found(),
                plugins: self.plugins.found(),
                home: &self.backend.home,
            },
            self.context.front,
        );
        if let Some(openai) = self.draft_speaks_openai() {
            index::over_draft(&mut settings, openai);
        }
        find_settings(&settings, &self.search.query)
    }

    /// Whether the field holds a search: the section list gives way to its
    /// rows.
    pub(super) fn searching(&self) -> bool {
        !self.search.query.trim().is_empty()
    }

    /// `↑ ↓` over the rows found. Whether there were rows to move over.
    pub(super) fn move_found(&mut self, by: isize, cx: &mut Context<Self>) -> bool {
        let count = self.found().len();
        if count == 0 {
            return false;
        }
        self.search.at = self.search.at.saturating_add_signed(by).min(count - 1);
        self.search.follow.set(Some(by));
        cx.notify();
        true
    }

    /// Take the sheet to row `at` of the list found and clear the field, which
    /// keeps the keyboard unless the row has a text box of its own: the
    /// section, the provider or server it names, or the row itself brought
    /// into view.
    pub fn open_found(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(hit) = self.found().into_iter().nth(at) else {
            return;
        };
        self.set_search("", window, cx);
        self.show(&hit.show, window, cx);
    }

    /// The rows found, grouped by section, in the place of the section list:
    /// the row `enter` opens is marked, and a line says when nothing matches.
    pub(super) fn found_list(&self, tokens: &Tokens, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let found = self.found();
        if found.is_empty() {
            return vec![div()
                .id("settings-nothing")
                .test_support()
                .px(px(20.))
                .py(px(12.))
                .text_color(tokens.hint)
                .child("No setting matches")
                .into_any_element()];
        }
        let at = self.search.at.min(found.len() - 1);
        let follow = self.search.follow.take();
        let mut list = Vec::with_capacity(found.len() * 2);
        let mut section = None;
        for (index, hit) in found.iter().enumerate() {
            let starts = section != Some(hit.section);
            if starts {
                section = Some(hit.section);
                list.push(
                    div()
                        .px(px(20.))
                        .pt(px(12.))
                        .pb(px(4.))
                        .slot(TextRole::Meta, tokens)
                        .strong()
                        .text_color(tokens.hint)
                        .child(marked(hit.section.name(), &hit.section_hits, tokens))
                        .into_any_element(),
                );
            }
            let here = index == at;
            if let Some(by) = follow.filter(|_| here) {
                // The row, and its section's heading too when it starts the
                // section and the way is up.
                let child = if starts && by <= 0 {
                    list.len() - 1
                } else {
                    list.len()
                };
                self.search.scroll.scroll_to_item(child);
            }
            list.push(
                v_flex()
                    .id(("settings-found", index))
                    .test_support()
                    .gap(px(2.))
                    .px(px(20.))
                    .py(px(6.))
                    .cursor_pointer()
                    .border_l_2()
                    .border_color(if here { tokens.accent } else { tokens.clear() })
                    .when(here, |row| row.bg(tokens.raised))
                    .child(div().text_color(tokens.text).child(marked(
                        &hit.row,
                        &hit.row_hits,
                        tokens,
                    )))
                    .child(
                        div()
                            .slot(TextRole::Meta, tokens)
                            .text_color(tokens.muted)
                            .child(hit.description.clone()),
                    )
                    .on_click(cx.listener(move |settings, _, window, cx| {
                        settings.open_found(index, window, cx);
                    }))
                    .into_any_element(),
            );
        }
        list
    }
}
