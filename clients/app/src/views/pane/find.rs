//! The pane's two fields: the search on the Steps tab's toolbar, which
//! finds words in the step shown, and the filter on the Changes tab's, which
//! narrows its list of files. Each is made the first time its tab draws it.

use agent::turn::detail::{self, Search};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::{AppContext as _, Context, Entity, Subscription, Window};

use super::{Pane, Tab};
use crate::views::SessionView;

/// The field on the Changes tab's toolbar that narrows its list of files.
pub(super) struct Filter {
    pub(super) input: Entity<InputState>,
    /// The words typed, as typed.
    pub(super) query: String,
    _events: Subscription,
}

/// The search field on the Steps tab's toolbar.
pub(super) struct Find {
    pub(super) input: Entity<InputState>,
    pub(super) search: Search,
    _events: Subscription,
}

impl Pane {
    /// `/`: the keyboard in the search field, which is always on the toolbar.
    pub(super) fn open_find(&mut self, window: &mut Window, cx: &mut Context<SessionView>) {
        if self.tab != Tab::Steps {
            return;
        }
        self.ensure_find(window, cx);
        if let Some(find) = &self.find {
            find.input.update(cx, |state, cx| state.focus(window, cx));
        }
        self.notice = None;
        cx.notify();
    }

    /// The search field, made the first time the Steps tab draws it.
    pub(super) fn ensure_find(&mut self, window: &mut Window, cx: &mut Context<SessionView>) {
        if self.find.is_some() {
            return;
        }
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Search in this step"));
        let events = cx.subscribe_in(
            &input,
            window,
            |session_view, input, event: &InputEvent, window, cx| match event {
                InputEvent::Change => {
                    let query = input.read(cx).value().to_string();
                    session_view.pane.search_for(query, cx);
                }
                InputEvent::PressEnter { .. } => session_view.pane.next_match(cx),
                _ => {
                    let _ = window;
                }
            },
        );
        self.find = Some(Find {
            input,
            search: Search::default(),
            _events: events,
        });
    }

    /// `esc` in the search field: clear it and give the keys back to the
    /// pane, as the sessions' search does. The field stays.
    pub(super) fn close_find(&mut self, window: &mut Window, cx: &mut Context<SessionView>) {
        if let Some(find) = self.find.as_mut() {
            find.search = Search::default();
            find.input
                .update(cx, |state, cx| state.set_value("", window, cx));
        }
        self.reveal = None;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// Whether the search field holds words.
    pub(super) fn find_holds_words(&self) -> bool {
        self.find
            .as_ref()
            .is_some_and(|find| find.search.query.chars().next().is_some())
    }

    /// Whether the keyboard is in the Steps search field or the Changes
    /// filter: the pane's own keys are the field's then.
    pub(super) fn find_focused(&self, window: &Window, cx: &gpui_kit::App) -> bool {
        use gpui_kit::Focusable as _;
        let focused =
            |input: &Entity<InputState>| input.read(cx).focus_handle(cx).is_focused(window);
        self.find.as_ref().is_some_and(|find| focused(&find.input))
            || self
                .filter
                .as_ref()
                .is_some_and(|filter| focused(&filter.input))
    }

    /// The Changes tab's filter, made the first time the tab draws it.
    pub(super) fn ensure_filter(&mut self, window: &mut Window, cx: &mut Context<SessionView>) {
        if self.filter.is_some() {
            return;
        }
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Filter files"));
        let events = cx.subscribe_in(
            &input,
            window,
            |session_view, input, event: &InputEvent, _, cx| {
                if let InputEvent::Change = event {
                    let query = input.read(cx).value().to_string();
                    if let Some(filter) = session_view.pane.filter.as_mut() {
                        filter.query = query;
                    }
                    cx.notify();
                }
            },
        );
        self.filter = Some(Filter {
            input,
            query: String::new(),
            _events: events,
        });
    }

    /// `/` on the Changes tab: the keyboard in the filter.
    pub(super) fn focus_filter(&mut self, window: &mut Window, cx: &mut Context<SessionView>) {
        self.ensure_filter(window, cx);
        if let Some(filter) = &self.filter {
            filter.input.update(cx, |state, cx| state.focus(window, cx));
        }
        cx.notify();
    }

    /// `esc` in the filter: clear it and give the keys back to the pane.
    pub(super) fn clear_filter(&mut self, window: &mut Window, cx: &mut Context<SessionView>) {
        if let Some(filter) = self.filter.as_mut() {
            filter.query.clear();
            filter
                .input
                .update(cx, |state, cx| state.set_value("", window, cx));
        }
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// The words the Changes filter holds, if any.
    pub(super) fn filter_words(&self) -> Option<&str> {
        self.filter
            .as_ref()
            .map(|filter| filter.query.trim())
            .filter(|query| !query.is_empty())
    }

    /// The query changed: the first occurrence at or below the top.
    pub(super) fn search_for(&mut self, query: String, cx: &mut Context<SessionView>) {
        let rows = self.shown_lines();
        let Some(find) = self.find.as_mut() else {
            return;
        };
        find.search.query = agent::field::TextField::new(query);
        let found =
            detail::occurrences(rows.iter().map(|row| row.text.as_str()), &find.search.query);
        self.reveal = find.search.seek(&found, 0);
        cx.notify();
    }

    /// `enter` in the search field: the next occurrence, the last to the first.
    pub(super) fn next_match(&mut self, cx: &mut Context<SessionView>) {
        let rows = self.shown_lines();
        let Some(find) = self.find.as_mut() else {
            return;
        };
        let found =
            detail::occurrences(rows.iter().map(|row| row.text.as_str()), &find.search.query);
        find.search.advance(found.len());
        self.reveal = found.get(find.search.current).map(|(row, _)| *row);
        cx.notify();
    }
}
