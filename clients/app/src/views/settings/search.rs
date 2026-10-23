//! The Settings sheet's search (`app.md` §10): a field at the head of the
//! section list that matches the palette's `Section › Row` index with the
//! palette's rules (`crate::palette::find_settings`). With text in it the
//! section list gives way to the rows found, grouped by section; `↑ ↓` move
//! over them, `enter` or a click opens the row's section and the field
//! clears.
//!
//! The field is not one of the page's (`SettingsSheet::fields`): it saves
//! nothing, and is never "being edited" in the sheet's `esc` ladder's sense.

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::v_flex;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, AnyElement, App, AppContext as _, Context, Entity, FontWeight,
    InteractiveElement as _, IntoElement, ParentElement as _, StatefulInteractiveElement as _,
    Styled as _, Subscription, TestSupportExt as _, Window,
};

use super::SettingsSheet;
use crate::palette::{find_settings, SettingHit};
use crate::theme::Tokens;
use crate::views::palette::marked;

/// The search field and what it holds.
pub(super) struct State {
    pub(super) input: Entity<InputState>,
    query: String,
    /// The row of the list found that `enter` opens.
    at: usize,
    _typing: Subscription,
    _entering: Subscription,
}

impl State {
    pub(super) fn new(window: &mut Window, cx: &mut Context<SettingsSheet>) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Search"));
        let typing = cx.observe(&input, |settings, input, cx| {
            let query = input.read(cx).value().to_string();
            if settings.search.query != query {
                settings.search.query = query;
                settings.search.at = 0;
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
            _typing: typing,
            _entering: entering,
        }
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
        self.search.at = 0;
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

    /// The rows the field finds now.
    fn found(&self) -> Vec<SettingHit> {
        find_settings(&self.search.query)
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
        cx.notify();
        true
    }

    /// Open the section of row `at` of the list found and clear the field,
    /// which keeps the keyboard if it had it. The pages expose no anchor per
    /// row (the palette's index is one row for each section), so the section
    /// opens at its top.
    pub fn open_found(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(hit) = self.found().into_iter().nth(at) else {
            return;
        };
        self.set_search("", window, cx);
        self.go(hit.section, window, cx);
    }

    /// The rows found, grouped by section, in the place of the section list:
    /// the row `enter` opens is marked, and a line says when nothing matches.
    pub(super) fn found_list(&self, t: &Tokens, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let found = self.found();
        if found.is_empty() {
            return vec![div()
                .id("settings-nothing")
                .test_support()
                .px(px(20.))
                .py(px(12.))
                .text_color(t.hint)
                .child("No setting matches")
                .into_any_element()];
        }
        let at = self.search.at.min(found.len() - 1);
        let mut list = Vec::with_capacity(found.len() * 2);
        let mut section = None;
        for (index, hit) in found.iter().enumerate() {
            if section != Some(hit.section) {
                section = Some(hit.section);
                list.push(
                    div()
                        .px(px(20.))
                        .pt(px(12.))
                        .pb(px(4.))
                        .text_size(px(11.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(t.hint)
                        .child(marked(
                            &hit.section.name().to_uppercase(),
                            &hit.section_hits,
                            t,
                        ))
                        .into_any_element(),
                );
            }
            let here = index == at;
            list.push(
                v_flex()
                    .id(("settings-found", index))
                    .test_support()
                    .gap(px(2.))
                    .px(px(20.))
                    .py(px(6.))
                    .cursor_pointer()
                    .border_l_2()
                    .border_color(if here { t.accent } else { t.clear() })
                    .when(here, |row| row.bg(t.raised))
                    .child(
                        div()
                            .text_color(t.text)
                            .child(marked(&hit.row, &hit.row_hits, t)),
                    )
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(t.muted)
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
