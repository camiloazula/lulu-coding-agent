//! The Settings sheet's controls: buttons, the problem pill, switches, a
//! choose-one row and a picture button.

use gpui_kit::component::h_flex;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::Disableable as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, AnyElement, App, ClickEvent, ElementId, Entity, Focusable, Hsla as Paint,
    InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window,
};

use super::aim::{reach, PagePart};
use crate::icons::Chrome;
use crate::theme::{space, TextRole, Tokens, Type as _};

/// What a button is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ButtonPurpose {
    Plain,
    Primary,
    Danger,
}

/// A 30 px button, 6 px radius: `surface` on a `line` border; the primary one
/// is `accent`; the one that deletes has its word in `err`.
pub fn button(
    id: impl Into<ElementId>,
    label: &str,
    kind: ButtonPurpose,
    tokens: &Tokens,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let (fill, border, word) = match kind {
        ButtonPurpose::Plain => (tokens.surface, tokens.line, tokens.text),
        ButtonPurpose::Primary => (tokens.accent, tokens.accent, tokens.bg),
        ButtonPurpose::Danger => (tokens.surface, tokens.line, tokens.err),
    };
    let raised = tokens.raised;
    h_flex()
        .id(id)
        .test_support()
        .flex_none()
        .items_center()
        .justify_center()
        .gap(px(6.))
        .h(px(space::control(tokens.size)))
        .px(px(12.))
        .rounded(px(6.))
        .border_1()
        .border_color(border)
        .bg(fill)
        .text_color(word)
        .strong()
        .cursor_pointer()
        .hover(move |button| {
            if kind == ButtonPurpose::Primary {
                button
            } else {
                button.bg(raised)
            }
        })
        .aria_label(label.to_string())
        .child(label.to_string())
        .on_click(on_click)
        .into_any_element()
}

/// Whether the menu of a searchable `select` is open. While it is, the select's
/// focus is its search field's, and while it is shut its own (`trigger`, read
/// when the select was made). That field takes `esc` before the sheet's ladder
/// does and would close the sheet under the open menu, so the sheet asks.
pub fn menu_is_open<D>(
    select: &Entity<gpui_kit::component::select::SelectState<D>>,
    trigger: &gpui_kit::FocusHandle,
    window: &Window,
    cx: &App,
) -> bool
where
    D: gpui_kit::component::searchable_list::SearchableListDelegate + 'static,
    <D::Item as gpui_kit::component::searchable_list::SearchableListItem>::Value: PartialEq + Clone,
{
    let current = select.read(cx).focus_handle(cx);
    current != *trigger && current.is_focused(window)
}

/// What is wrong, as a pill: a dot, `word` and, when there is more to say,
/// `▸` (`▾` while open). `colour` is the dot, the border and the word; it is
/// the one an MCP server's `Error` and a provider's failed model list and
/// failed test are drawn with. `open` is `None` for a pill with nothing behind
/// it: no chevron, not pressable, its label the word. Otherwise pressing it
/// calls `on_click` (the page opens or closes [`problem_details`]) and its
/// label says what a press does. A long word is cut short in the pill and
/// whole in its tooltip.
pub fn problem_pill(
    id: impl Into<ElementId>,
    word: impl Into<SharedString>,
    open: Option<bool>,
    colour: Paint,
    tokens: &Tokens,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let word: SharedString = word.into();
    let tip = word.clone();
    let raised = tokens.raised;
    let pill = h_flex()
        .id(id)
        .test_support()
        .max_w_full()
        .min_w_0()
        .items_center()
        .gap(px(6.))
        .px(px(10.))
        .h(px(TextRole::Ui.line_at(tokens.size) + 6.))
        .rounded_full()
        .border_1()
        .border_color(colour)
        .text_color(colour)
        .strong()
        .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
        .child(div().flex_none().size(px(8.)).rounded_full().bg(colour))
        .child(div().min_w_0().truncate().child(word.clone()));
    match open {
        Some(open) => pill
            .cursor_pointer()
            .hover(move |pill| pill.bg(raised))
            .aria_label(if open {
                agent::present::HIDE_ERROR_LABEL
            } else {
                agent::present::SHOW_ERROR_LABEL
            })
            .child(div().flex_none().text_color(tokens.hint).child(if open {
                "▾"
            } else {
                "▸"
            }))
            .on_click(on_click)
            .into_any_element(),
        None => pill.aria_label(word).into_any_element(),
    }
}

/// The raw words behind a [`problem_pill`], as the server or the transport
/// said them: in code, in `err`, on a sunk block under the pill. Its label is
/// the words themselves.
pub fn problem_details(
    id: impl Into<ElementId>,
    words: &str,
    mono: SharedString,
    tokens: &Tokens,
) -> AnyElement {
    div()
        .id(id)
        .test_support()
        .aria_label(words.to_string())
        .p(px(10.))
        .rounded(px(6.))
        .border_1()
        .border_color(tokens.line)
        .bg(tokens.sunk)
        .code(TextRole::Meta, tokens, mono)
        .text_color(tokens.err)
        .child(words.to_string())
        .into_any_element()
}

/// A 30 px square [`button`] that shows `icon` in `muted`; `label` is its
/// tooltip and its accessibility label, so it carries no word of its own.
pub fn icon_button(
    id: impl Into<ElementId>,
    icon: Chrome,
    label: impl Into<SharedString>,
    tokens: &Tokens,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let label = label.into();
    let tip = label.clone();
    let raised = tokens.raised;
    h_flex()
        .id(id)
        .test_support()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(30.))
        .rounded(px(6.))
        .border_1()
        .border_color(tokens.line)
        .bg(tokens.surface)
        .cursor_pointer()
        .hover(move |button| button.bg(raised))
        .aria_label(label)
        .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
        .child(icon.painted(tokens.muted))
        .on_click(on_click)
        .into_any_element()
}

/// A switch: its colour is the state (`ok` when on, the track when off) and
/// its accessibility label names the row, so it carries no word of its own.
/// The control of a [`row`].
pub fn switch(
    id: impl Into<ElementId>,
    on: bool,
    label: &str,
    tokens: &Tokens,
    on_change: impl Fn(&bool, &mut Window, &mut App) + 'static,
) -> AnyElement {
    Switch::new(id)
        .checked(on)
        .color(tokens.ok)
        .accessibility_label(label.to_string())
        .on_change(on_change)
        .into_any_element()
}

/// A [`switch`] that cannot be turned: a setting that is saved and has no
/// effect now (`agent::commands::security::SecurityRow::dormant`). Its state is what
/// is saved, and a press does nothing.
pub fn switch_disabled(
    id: impl Into<ElementId>,
    on: bool,
    label: &str,
    tokens: &Tokens,
) -> AnyElement {
    Switch::new(id)
        .checked(on)
        .color(tokens.ok)
        .accessibility_label(label.to_string())
        .disabled(true)
        .into_any_element()
}

/// What a [`row`] holds where its switch would be when it cannot be turned
/// off: `locked` in italic `hint`.
pub fn locked_word(tokens: &Tokens) -> AnyElement {
    div()
        .italic()
        .slot(TextRole::Meta, tokens)
        .text_color(tokens.hint)
        .child("locked")
        .into_any_element()
}

/// A row of a choose-one list: `●` chosen, `○` the others, the label, what it
/// is in `muted`; the focused one is `raised`.
pub fn choice(
    id: impl Into<ElementId>,
    label: &str,
    description: &str,
    chosen: bool,
    tokens: &Tokens,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let raised = tokens.raised;
    let id = id.into();
    reach(
        h_flex().id(id.clone()),
        &id,
        PagePart::Choice,
        label,
        tokens,
    )
    .test_support()
    .items_baseline()
    .gap(px(10.))
    .px(px(10.))
    .py(px(6.))
    .rounded(px(4.))
    .cursor_pointer()
    .hover(move |row| row.bg(raised))
    .aria_label(label.to_string())
    .aria_value(if chosen { "chosen" } else { "not chosen" })
    .child(
        div()
            .w(px(12.))
            .flex_none()
            .text_color(if chosen { tokens.accent } else { tokens.hint })
            .child(if chosen { "●" } else { "○" }),
    )
    .child(
        div()
            .min_w(px(150.))
            .flex_none()
            .strong()
            .child(label.to_string()),
    )
    .child(
        div()
            .flex_1()
            .min_w_0()
            .text_color(tokens.muted)
            .child(description.to_string()),
    )
    .on_click(on_click)
    .into_any_element()
}

/// The width of a [`picture`]'s art, and its height.
pub const PICTURE_SIZE: (f32, f32) = (88., 56.);
/// A picture button: `art` in a 6 px radius box on a `line` border, inside a
/// 2 px ring that is `text` when `chosen` and clear when not (the accent never
/// borders a box, §4). No word under it: `label` is its tooltip and its
/// accessibility label, and it says whether it is chosen. A choice of the
/// row it sits in, which is what the search finds, so it does not
/// [`reach`].
pub fn picture(
    id: impl Into<ElementId>,
    label: &str,
    chosen: bool,
    art: impl IntoElement,
    tokens: &Tokens,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let label = SharedString::from(label.to_string());
    let tip = label.clone();
    let hint = tokens.hint;
    div()
        .id(id)
        .test_support()
        .flex_none()
        .p(px(2.))
        .rounded(px(9.))
        .border_2()
        .border_color(if chosen { tokens.text } else { tokens.clear() })
        .cursor_pointer()
        .when(!chosen, move |picture| {
            picture.hover(move |hovered| hovered.border_color(hint))
        })
        .aria_label(label)
        .aria_value(if chosen { "chosen" } else { "not chosen" })
        .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
        .child(
            div()
                .w(px(PICTURE_SIZE.0))
                .h(px(PICTURE_SIZE.1))
                .rounded(px(6.))
                .border_1()
                .border_color(tokens.line)
                .overflow_hidden()
                .child(art),
        )
        .on_click(on_click)
        .into_any_element()
}
