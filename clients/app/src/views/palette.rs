//! The palette (`app.md` §9.13): an overlay over a scrim, 640 px wide and
//! 120 px from the top, with gpui-component's `Command` for the filter and
//! the list. The rows, their groups and their order are `crate::palette`'s;
//! this draws them: a command's key beside its name as a bordered key, the
//! typed letters marked in `accent`, the alias or the quote at the end of
//! the description, and a keys row under the list.
//!
//! `enter` runs, opens or loads the focused row, `tab` completes a command
//! or skill into the composer, `esc` clears the filter and then closes. The
//! view does none of that itself: it says what happened as a
//! [`PaletteEvent`] and the window acts.

use std::collections::HashMap;
use std::ops::Range;

use gpui_kit::component::command::{Command, CommandItem, CommandState};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{h_flex, Disableable as _, IndexPath};
use gpui_kit::{
    div, px, AppContext as _, Context, Entity, EventEmitter, HighlightStyle,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, Styled as _, StyledText,
    Subscription, TestSupportExt as _, Window,
};

use super::keycap::keycap;
use super::popover::{overlay, shell, Place};
use crate::icons::Chrome;
use crate::keymap::{Context as KeyContext, BINDINGS};
use crate::palette::{matching, Entry, Row, Scope};
use crate::theme::{space, tokens, Slot, TextSize, Tokens, Type as _, STRONG};

/// How tall the list may grow before it scrolls.
const LIST_HEIGHT: f32 = 430.;
/// The panel's width (§9.13).
pub const WIDTH: f32 = 640.;
/// The filter row's and the keys row's heights.
fn filter_height(size: TextSize) -> f32 {
    Slot::Filter.line_at(size) + 2. * space::S
}
const KEYS_ROW: f32 = 40.;
/// The panel's height with its list at `LIST_HEIGHT`, its rows and its
/// border, at `size`: it is centred in the window at this height, and a
/// shorter list keeps its top, so the filter does not move as you type.
#[must_use]
pub fn tallest(size: TextSize) -> f32 {
    filter_height(size) + LIST_HEIGHT + KEYS_ROW + 2.
}

/// What the palette asks the window to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PaletteEvent {
    /// `enter` on a row, or a click: run, open or load it, with what was
    /// typed after a command's name (the palette opened by `/`).
    Run { row: Row, arg: String },
    /// `tab` on a command or skill: put it in the composer.
    Complete(String),
    /// The filter changed: the transcripts may hold it.
    Query(String),
    /// `esc` on an empty filter, or a click on the scrim. From `/`, what
    /// was typed goes back to the composer.
    Close { typed: Option<String> },
}

pub struct Palette {
    state: Entity<CommandState>,
    /// The filter: drawn by the palette, not by `Command`, so that its text
    /// is [`FILTER_SIZE`] (`Command` fixes its own field's).
    input: Entity<InputState>,
    entries: Vec<Entry>,
    scope: Scope,
    query: String,
    /// The query the focus was last chosen for.
    focused_for: Option<String>,
    /// How long ago each session was last used, by id.
    whens: HashMap<String, String>,
    /// The rows as of the last frame, for the row `enter` and `tab` mean.
    shown: Vec<Row>,
    /// Which row of [`Self::shown`] each list item is; a heading is none.
    item_rows: Vec<Option<usize>>,
    /// The words around the filter in the sessions' transcripts, by session
    /// id, for the filter they were found for.
    quotes: HashMap<String, String>,
    /// Takes `tab` before the filter does (it would move the focus out of
    /// it; here it completes the focused row), and `esc` from `/`.
    _tab: Subscription,
    _typing: Subscription,
}

impl EventEmitter<PaletteEvent> for Palette {}

impl Palette {
    /// A palette over `entries`, with the filter focused. `whens` says how
    /// long ago each session id was used.
    pub fn new(
        entries: Vec<Entry>,
        scope: Scope,
        whens: HashMap<String, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let state = cx.new(|cx| CommandState::new(window, cx));
        let placeholder = match scope {
            Scope::Everything => "commands, settings, skills, sessions across workspaces",
            Scope::Commands => "commands and skills",
        };
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
        input.update(cx, |input, cx| input.focus(window, cx));
        let typing = cx.subscribe_in(&input, window, Self::on_typing);
        let this = cx.entity().downgrade();
        let own = window.window_handle();
        let tab = cx.intercept_keystrokes(move |event, window, cx| {
            let key = &event.keystroke;
            // Only the window the palette is over: a `tab` elsewhere is not
            // ours.
            if window.window_handle() != own || key.modifiers.modified() {
                return;
            }
            match key.key.as_str() {
                "tab" => {
                    let _ = this.update(cx, Palette::complete_focused);
                    cx.stop_propagation();
                }
                // Opened by `/`, `esc` leaves with what was typed (the
                // filter's own `esc` would clear it first).
                "escape" => {
                    let from_slash = this
                        .update(cx, |palette, cx| {
                            let from_slash = palette.scope == Scope::Commands;
                            if from_slash {
                                cx.emit(palette.closing());
                            }
                            from_slash
                        })
                        .unwrap_or(false);
                    if from_slash {
                        cx.stop_propagation();
                    }
                }
                _ => {}
            }
        });
        Self {
            state,
            input,
            entries,
            scope,
            query: String::new(),
            focused_for: None,
            whens,
            shown: Vec::new(),
            item_rows: Vec::new(),
            quotes: HashMap::new(),
            _tab: tab,
            _typing: typing,
        }
    }

    /// The filter's text changed.
    fn on_typing(
        &mut self,
        input: &Entity<InputState>,
        event: &InputEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !matches!(event, InputEvent::Change) {
            return;
        }
        let query = input.read(cx).value().to_string();
        if self.query != query {
            self.quotes.clear();
            self.query.clone_from(&query);
            cx.emit(PaletteEvent::Query(query));
        }
        cx.notify();
    }

    /// Replace what the palette lists, as the sessions' index arrives.
    pub fn set_entries(
        &mut self,
        entries: Vec<Entry>,
        whens: HashMap<String, String>,
        cx: &mut Context<Self>,
    ) {
        self.entries = entries;
        self.whens = whens;
        cx.notify();
    }

    /// The filter as a command line: the verb to match, and what follows
    /// it, which only a palette opened by `/` takes as the command's
    /// argument.
    fn split(&self) -> (&str, &str) {
        match self.scope {
            Scope::Everything => (self.query.as_str(), ""),
            Scope::Commands => {
                let line = self.query.trim_start();
                line.split_once(char::is_whitespace)
                    .map_or((line, ""), |(verb, arg)| (verb, arg.trim()))
            }
        }
    }

    /// Show the transcripts' hits for `query`, if it is still the filter.
    pub fn set_quotes(
        &mut self,
        query: &str,
        quotes: HashMap<String, String>,
        cx: &mut Context<Self>,
    ) {
        if query == self.query {
            self.quotes = quotes;
            cx.notify();
        }
    }

    /// What closing says: from `/`, the line typed so far.
    pub(super) fn closing(&self) -> PaletteEvent {
        PaletteEvent::Close {
            typed: (self.scope == Scope::Commands).then(|| format!("/{}", self.query)),
        }
    }

    /// The filter's text, for a test.
    #[must_use]
    pub fn query(&self) -> &str {
        &self.query
    }

    /// The rows listed as of the last frame, for a test.
    #[must_use]
    pub fn rows(&self) -> &[Row] {
        &self.shown
    }

    /// The row the focus is on.
    #[must_use]
    pub fn focused_row(&self, cx: &gpui_kit::App) -> Option<&Row> {
        let at = self.state.read(cx).selected_index()?;
        let row = (*self.item_rows.get(at.row)?)?;
        self.shown.get(row)
    }

    /// Run the focused row (`enter`), for a test.
    pub fn run_focused(&mut self, cx: &mut Context<Self>) {
        if let Some(row) = self.focused_row(cx).cloned() {
            let arg = self.split().1.to_string();
            cx.emit(PaletteEvent::Run { row, arg });
        }
    }

    /// Complete the focused row into the composer (`tab`).
    pub fn complete_focused(&mut self, cx: &mut Context<Self>) {
        if let Some(text) = self.focused_row(cx).and_then(|row| row.completes.clone()) {
            let arg = self.split().1;
            cx.emit(PaletteEvent::Complete(format!("{text}{arg}")));
        }
    }
}

/// `text` with the characters at `hits` (indices of characters) in `accent`
/// and bold.
pub(in crate::views) fn marked(text: &str, hits: &[usize], t: &Tokens) -> StyledText {
    let starts: Vec<usize> = text.char_indices().map(|(at, _)| at).collect();
    let mut ranges: Vec<Range<usize>> = Vec::new();
    for hit in hits {
        let Some(&from) = starts.get(*hit) else {
            continue;
        };
        let to = starts.get(hit + 1).copied().unwrap_or(text.len());
        match ranges.last_mut() {
            Some(last) if last.end == from => last.end = to,
            _ => ranges.push(from..to),
        }
    }
    StyledText::new(text.to_string()).with_highlights(ranges.into_iter().map(|range| {
        (
            range,
            HighlightStyle {
                color: Some(t.accent),
                font_weight: Some(STRONG),
                ..HighlightStyle::default()
            },
        )
    }))
}

/// One row of the list: the name with its key, the description, the value.
fn row_content(row: &Row, t: &Tokens) -> impl IntoElement {
    h_flex()
        .flex_1()
        .min_w_0()
        .gap(px(10.))
        .slot(Slot::Ui, t)
        .child(
            h_flex()
                .flex_none()
                .min_w(px(180.))
                .gap(px(8.))
                .strong()
                .text_color(t.text)
                .child(marked(&row.label, &row.hits, t))
                .children(row.key.clone().map(|key| keycap(key, t, false))),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .line_clamp(2)
                .text_color(t.muted)
                .child(row.description.clone()),
        )
        .child(
            div()
                .flex_none()
                .slot(Slot::Meta, t)
                .text_color(t.hint)
                .child(row.value.clone()),
        )
}

/// The filter above the list: a search icon in `hint`, then the text at
/// [`FILTER_SIZE`] and the placeholder in `hint` after the caret.
fn filter_row(input: &Entity<InputState>, t: &Tokens) -> impl IntoElement {
    h_flex()
        .id("palette-filter")
        .test_support()
        .flex_none()
        .h(px(filter_height(t.size)))
        .px(px(14.))
        .border_b_1()
        .border_color(t.line)
        .child(
            Input::new(input)
                .prefix(Chrome::Search.painted(t.hint))
                .appearance(false)
                .bordered(false)
                .p_0()
                .slot(Slot::Filter, t),
        )
}

/// The keys row under the list: the palette's own keys, from the keymap.
fn keys_row(t: &Tokens) -> impl IntoElement {
    h_flex()
        .id("palette-keys")
        .test_support()
        .flex_none()
        .h(px(KEYS_ROW))
        .px(px(14.))
        .gap(px(18.))
        .border_t_1()
        .border_color(t.line)
        .slot(Slot::Meta, t)
        .text_color(t.hint)
        .children(
            BINDINGS
                .iter()
                .filter(|binding| binding.context == KeyContext::Palette)
                .map(|binding| {
                    h_flex()
                        .gap(px(4.))
                        .child(
                            div()
                                .strong()
                                .slot(Slot::Meta, t)
                                .text_color(t.text)
                                .child(binding.label()),
                        )
                        .child(binding.word().to_lowercase())
                }),
        )
}

impl Render for Palette {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = *tokens(cx);
        let whens = &self.whens;
        let (verb, _) = self.split();
        let (rows, focus) = matching(
            &self.entries,
            verb,
            self.scope,
            |id| whens.get(id).cloned().unwrap_or_default(),
            &self.quotes,
        );
        // The list: a heading before the first row of each group, a
        // disabled item the focus skips.
        let mut items = Vec::with_capacity(rows.len() + 4);
        let mut item_rows = Vec::with_capacity(rows.len() + 4);
        let mut focus_item = 0;
        let mut group = None;
        for (at, row) in rows.iter().enumerate() {
            if group != Some(row.group) {
                group = Some(row.group);
                let heading = row.group.heading();
                items.push(CommandItem::new().disabled(true).child(move |_, _| {
                    div()
                        .pt(px(4.))
                        .slot(Slot::Meta, &t)
                        .strong()
                        .text_color(t.hint)
                        .child(heading)
                }));
                item_rows.push(None);
            }
            if at == focus {
                focus_item = items.len();
            }
            let row = row.clone();
            items.push(CommandItem::new().child(move |_, _| row_content(&row, &t)));
            item_rows.push(Some(at));
        }
        self.shown = rows;
        self.item_rows = item_rows;
        // A new query chooses its focus: the row it names whole, else the
        // first. The list is rebuilt around it after this frame.
        if self.focused_for.as_deref() != Some(&self.query) {
            self.focused_for = Some(self.query.clone());
            let state = self.state.clone();
            window.defer(cx, move |window, cx| {
                state.update(cx, |state, cx| {
                    state.set_selected_index(Some(IndexPath::new(focus_item)), window, cx);
                });
            });
        }
        // Weak: the list holds these callbacks and the palette holds the list.
        let this = cx.entity().downgrade();
        let on_confirm = {
            let this = this.clone();
            move |at: IndexPath, _: &mut Window, cx: &mut gpui_kit::App| {
                let _ = this.update(cx, |palette, cx| {
                    if let Some(row) = palette
                        .item_rows
                        .get(at.row)
                        .copied()
                        .flatten()
                        .and_then(|row| palette.shown.get(row))
                        .cloned()
                    {
                        let arg = palette.split().1.to_string();
                        cx.emit(PaletteEvent::Run { row, arg });
                    }
                });
            }
        };
        // `esc` clears the filter, and closes when it is already empty.
        let on_cancel = {
            move |window: &mut Window, cx: &mut gpui_kit::App| {
                let this = this.clone();
                window.defer(cx, move |window, cx| {
                    let _ = this.update(cx, |palette, cx| {
                        if palette.query.is_empty() {
                            cx.emit(palette.closing());
                        } else {
                            palette.input.update(cx, |input, cx| {
                                input.set_value("", window, cx);
                            });
                            palette.quotes.clear();
                            palette.query.clear();
                            cx.emit(PaletteEvent::Query(String::new()));
                            cx.notify();
                        }
                    });
                });
            }
        };
        let input = self.input.clone();
        let close = cx.listener(|palette, _, _, cx| cx.emit(palette.closing()));
        let panel = shell("palette-panel", WIDTH, &t).test_support().child(
            Command::new(&self.state)
                .filterable(false)
                .searchable(false)
                .bordered(false)
                .header(move |_, _, _| filter_row(&input, &t))
                .max_h(px(LIST_HEIGHT))
                .items(items)
                .on_confirm(on_confirm)
                .on_cancel(on_cancel)
                .footer(move |_, _, _| keys_row(&t)),
        );
        overlay(
            "palette",
            Place::Steady(tallest(t.size)),
            panel,
            &t,
            window,
            close,
        )
    }
}
