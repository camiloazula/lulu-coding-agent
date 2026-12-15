//! The small parts of the pane: a 30 px button (`app.md` §4: 6 px radius),
//! and the toolbar under a tab with its icon buttons.

use gpui_kit::component::{h_flex, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, App, ClickEvent, ElementId, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window,
};

use crate::icons::Chrome;
use crate::theme::{space, TextRole, TextSize, Tokens, Type as _};

/// An icon-only toolbar button, and the icon in it: the size of every
/// icon-only button of the window (the corner's too,
/// `sidebar::corner_button`), a step over the 14 px of the icons beside
/// text. They hold no text, so they stay this size at every text size; a
/// button with words is a control tall ([`space::control`]).
const TOOL: f32 = space::control(TextSize::DEFAULT);
const TOOL_ICON: f32 = 16.;

/// How a button reads: the primary one is `accent`, the dangerous one
/// colours its words `err`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ButtonLook {
    Plain,
    Primary,
    Danger,
}

/// A button (§4: 30 px tall, 6 px radius). A disabled one answers no click.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(super) fn button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    look: ButtonLook,
    enabled: bool,
    t: &Tokens,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let label: SharedString = label.into();
    let t = *t;
    let (fill, border, words) = match look {
        ButtonLook::Primary => (t.accent, t.accent, t.bg),
        ButtonLook::Danger => (t.surface, t.line, t.err),
        ButtonLook::Plain => (t.surface, t.line, t.text),
    };
    h_flex()
        .id(id)
        .test_support()
        .aria_label(label.clone())
        .flex_none()
        .items_center()
        .h(px(space::control(t.size)))
        .px(px(12.))
        .rounded(px(6.))
        .border_1()
        .border_color(border)
        .bg(fill)
        .text_color(if enabled { words } else { t.hint })
        .strong()
        .slot(TextRole::Ui, &t)
        .when(enabled, |button| {
            button
                .cursor_pointer()
                // The primary button keeps its fill: `raised` is a tint of
                // white or black and would grey it.
                .when(look != ButtonLook::Primary, |button| {
                    button.hover(move |button| button.bg(t.raised))
                })
                .on_click(on_click)
        })
        .child(label)
}

/// The row of controls between the tabs and what the tab shows, over a `line` rule: what can be done to
/// what the tab shows, each a button you can see and press. It never says
/// which key does the same; Help and the palette tell that.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(super) fn toolbar(controls: Vec<gpui_kit::AnyElement>, t: &Tokens) -> impl IntoElement {
    h_flex()
        .id("pane-toolbar")
        .test_support()
        .flex_none()
        .items_center()
        .gap(px(4.))
        .px(px(12.))
        .py(px(4.))
        .border_b_1()
        .border_color(t.line)
        .children(controls)
}

/// A 28 px icon button of the toolbar, its words in its tooltip and its
/// accessible label. `on` draws it held (the search field is open); a
/// disabled one is `hint` and answers no click.
#[expect(clippy::too_many_arguments, reason = "over the 6-parameter limit")]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(super) fn tool(
    id: &'static str,
    chrome: Chrome,
    label: impl Into<SharedString>,
    enabled: bool,
    on: bool,
    t: &Tokens,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> gpui_kit::AnyElement {
    let (raised, muted, text, hint) = (t.raised, t.muted, t.text, t.hint);
    let label: SharedString = label.into();
    let tip = label.clone();
    div()
        .id(id)
        .test_support()
        .aria_label(label)
        .aria_expanded(on)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(TOOL))
        .rounded(px(5.))
        .text_color(if enabled { muted } else { hint })
        .when(on, |button| button.bg(raised).text_color(text))
        .tooltip(move |window, cx| {
            gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx)
        })
        .when(enabled, |button| {
            button
                .cursor_pointer()
                .hover(move |button| button.bg(raised).text_color(text))
                .on_click(on_click)
        })
        .child(gpui_kit::component::Icon::new(chrome.shape()).with_size(px(TOOL_ICON)))
        .into_any_element()
}

/// The toolbar's labelled button: an icon and its words (`← Back to steps`).
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(super) fn tool_with_words(
    id: &'static str,
    chrome: Chrome,
    label: &'static str,
    t: &Tokens,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> gpui_kit::AnyElement {
    let (raised, muted, text) = (t.raised, t.muted, t.text);
    h_flex()
        .id(id)
        .test_support()
        .aria_label(label)
        .items_center()
        .gap(px(6.))
        .h(px(space::control(t.size)))
        .px(px(8.))
        .rounded(px(5.))
        .cursor_pointer()
        .slot(TextRole::Ui, t)
        .text_color(muted)
        .hover(move |button| button.bg(raised).text_color(text))
        .on_click(on_click)
        .child(gpui_kit::component::Icon::new(chrome.shape()).with_size(px(TOOL_ICON)))
        .child(label)
        .into_any_element()
}

/// A search field drawn as the sessions' search is (`sidebar::search_field`):
/// a search icon and the words in a bordered box, and at its end, once it
/// holds words, `place` (`1 of 3`). A press in it is the field's, so the
/// pane does not take the keyboard back from it; `esc` in it does
/// `on_escape`.
/// What names a [`search_box`]: its id, the id of its place, its label.
pub(in crate::views) struct Named {
    pub id: &'static str,
    pub place_id: &'static str,
    pub label: &'static str,
}

#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(in crate::views) fn search_box(
    named: Named,
    input: &gpui_kit::Entity<gpui_kit::component::input::InputState>,
    value: String,
    place: Option<String>,
    t: &Tokens,
    on_escape: impl Fn(&gpui_kit::component::input::Escape, &mut Window, &mut App) + 'static,
) -> gpui_kit::AnyElement {
    let Named {
        id,
        place_id,
        label,
    } = named;
    h_flex()
        .id(id)
        .test_support()
        .aria_label(label)
        .aria_value(value)
        .flex_1()
        .min_w_0()
        .h(px(space::control(t.size)))
        .px(px(8.))
        .gap(px(6.))
        .items_center()
        .border_1()
        .border_color(t.line)
        .rounded(px(4.))
        .bg(t.bg)
        .slot(TextRole::Meta, t)
        .on_mouse_down(gpui_kit::MouseButton::Left, |_, _, cx| {
            cx.stop_propagation();
        })
        .on_action(on_escape)
        .child(Chrome::Search.painted(t.hint))
        .child(
            div().flex_1().min_w_0().child(
                gpui_kit::component::input::Input::new(input)
                    .appearance(false)
                    .bordered(false)
                    .aria_label(label),
            ),
        )
        .children(place.map(|place| {
            div()
                .id(place_id)
                .test_support()
                .aria_value(place.clone())
                .flex_none()
                .text_color(t.hint)
                .child(place)
        }))
        .into_any_element()
}
