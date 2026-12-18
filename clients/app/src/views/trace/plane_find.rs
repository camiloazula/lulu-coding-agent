//! The plane's `Search nodes` field and its flows: what was typed, the
//! nodes it finds in every turn, and the hit the plane is on.

use std::rc::Rc;

use agent::turn::detail::Search;
use agent::turn::trace::NodeId;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::{AppContext as _, Context, Entity, Subscription, Window};

use super::SessionView;
use crate::views::pane::Choosing;

/// The plane's `Search nodes` field: what was typed and the hit the plane
/// is on.
pub(super) struct PlaneFind {
    pub(super) input: Entity<InputState>,
    pub(super) search: Search,
    /// The hits of the query, by the query they are of: found again only
    /// when the words change or the trace is read again.
    pub(super) hits: Option<(String, Rc<Vec<NodeId>>)>,
    _events: Subscription,
}

impl SessionView {
    /// The `Search nodes` field, made the first time the plane draws it.
    pub(super) fn ensure_trace_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.trace.find.is_some() {
            return;
        }
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Search nodes"));
        let events = cx.subscribe_in(
            &input,
            window,
            |session_view, input, event: &InputEvent, _, cx| match event {
                InputEvent::Change => {
                    let query = input.read(cx).value().to_string();
                    session_view.search_trace(query, cx);
                }
                InputEvent::PressEnter { .. } => session_view.next_hit(cx),
                _ => {}
            },
        );
        self.trace.find = Some(PlaneFind {
            input,
            search: Search::default(),
            hits: None,
            _events: events,
        });
    }

    /// `/` on the plane: the keyboard in its search field.
    pub(super) fn focus_trace_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ensure_trace_find(window, cx);
        if let Some(find) = &self.trace.find {
            find.input.update(cx, |state, cx| state.focus(window, cx));
        }
        cx.notify();
    }

    /// Whether the plane's search field has the keyboard.
    pub(super) fn trace_find_focused(&self, window: &Window, cx: &gpui_kit::App) -> bool {
        use gpui_kit::Focusable as _;
        self.trace
            .find
            .as_ref()
            .is_some_and(|find| find.input.read(cx).focus_handle(cx).is_focused(window))
    }

    /// `esc` in the search field: it is cleared and the plane has the
    /// keyboard again.
    pub(super) fn close_trace_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(find) = self.trace.find.as_mut() {
            find.search = Search::default();
            find.input
                .update(cx, |state, cx| state.set_value("", window, cx));
        }
        self.trace_takes_keys(window, cx);
        cx.notify();
    }

    /// The nodes the search finds, in every turn, in reading order.
    fn trace_hits(&mut self) -> Rc<Vec<NodeId>> {
        let Some(find) = self.trace.find.as_ref() else {
            return Rc::default();
        };
        let query = find.search.query.to_string();
        if let Some((of, hits)) = &find.hits {
            if *of == query {
                return hits.clone();
            }
        }
        let hits: Rc<Vec<NodeId>> = Rc::new(
            self.trace
                .placing
                .drawn()
                .map(|drawn| {
                    drawn
                        .turns
                        .iter()
                        .flat_map(|turn| turn.find(&query))
                        .collect()
                })
                .unwrap_or_default(),
        );
        if let Some(find) = self.trace.find.as_mut() {
            find.hits = Some((query, hits.clone()));
        }
        hits
    }

    /// The words typed changed: the plane goes to the first hit.
    fn search_trace(&mut self, query: String, cx: &mut Context<Self>) {
        if let Some(find) = self.trace.find.as_mut() {
            find.search.query = agent::field::TextField::new(query);
            find.search.current = 0;
        }
        self.go_to_trace_hit(cx);
    }

    /// `enter` in the search field: the next hit, the last round to the
    /// first; for a scripted window too.
    pub fn next_trace_hit(&mut self, cx: &mut Context<Self>) {
        self.next_hit(cx);
    }

    fn next_hit(&mut self, cx: &mut Context<Self>) {
        let found = self.trace_hits().len();
        if let Some(find) = self.trace.find.as_mut() {
            find.search.advance(found);
        }
        self.go_to_trace_hit(cx);
    }

    /// The hit the search is on is chosen, its caption shows (at Far its
    /// turn's, whose block comes into view) and it comes into view; with the
    /// pane open beside the plane, the pane shows it.
    fn go_to_trace_hit(&mut self, cx: &mut Context<Self>) {
        let hits = self.trace_hits();
        let current = self
            .trace
            .find
            .as_ref()
            .map_or(0, |find| find.search.current);
        if let Some(stop) = hits
            .get(current)
            .copied()
            .and_then(|id| self.trace.stop_of(id))
        {
            let choosing = Choosing {
                pane: self.beside_or_keep(),
                caption: true,
                rail: true,
            };
            self.choose_stop(&stop, choosing, None, cx);
        }
        cx.notify();
    }

    /// Where the search is among its hits: nothing while empty, `no
    /// matches`, `2 of 5`.
    pub(super) fn trace_find_place(&mut self) -> Option<String> {
        let holds = self
            .trace
            .find
            .as_ref()?
            .search
            .query
            .chars()
            .next()
            .is_some();
        if !holds {
            return None;
        }
        let found = self.trace_hits().len();
        self.trace
            .find
            .as_ref()
            .map(|find| find.search.place(found))
    }

    /// Type `query` into the plane's search field, for a scripted window.
    pub fn search_trace_for(&mut self, query: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.ensure_trace_find(window, cx);
        if let Some(find) = &self.trace.find {
            find.input.update(cx, |state, cx| {
                state.set_value(query.to_string(), window, cx);
            });
        }
        self.search_trace(query.to_string(), cx);
    }
}
