//! The buttons of a card (`app.md` §4): 30 px tall, 6 px radius, a 1 px
//! `line` border on `surface`; the primary one is `accent`.

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, App, ClickEvent, ElementId, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window,
};

use crate::theme::{space, TextRole, Tokens, Type as _};

/// A button saying `label`. `primary` is the one to press.
pub(in crate::views) fn pill(
    id: impl Into<ElementId>,
    label: &'static str,
    primary: bool,
    tokens: &Tokens,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let tokens = *tokens;
    let (fill, edge, ink) = if primary {
        (tokens.accent, tokens.accent, tokens.bg)
    } else {
        (tokens.surface, tokens.line, tokens.text)
    };
    div()
        .id(id)
        .test_support()
        .flex()
        .flex_none()
        .items_center()
        .h(px(space::control(tokens.size) + 2.))
        .px(px(12.))
        .rounded(px(6.))
        .border_1()
        .border_color(edge)
        .bg(fill)
        .text_color(ink)
        .slot(TextRole::Ui, &tokens)
        .strong()
        .whitespace_nowrap()
        .cursor_pointer()
        .when(!primary, move |button| {
            button.hover(move |hovered| hovered.bg(tokens.raised))
        })
        .aria_label(label)
        .child(label)
        .on_click(on_click)
}

/// A button that cannot be pressed yet: [`pill`] dimmed, with no pointer and
/// no click. `id` is still drawn, so a screen reader finds what is missing.
pub(in crate::views) fn pill_off(
    id: impl Into<ElementId>,
    label: &'static str,
    primary: bool,
    tokens: &Tokens,
) -> impl IntoElement {
    let (fill, edge, ink) = if primary {
        (tokens.accent, tokens.accent, tokens.bg)
    } else {
        (tokens.surface, tokens.line, tokens.text)
    };
    crate::theme::dimmed(
        div()
            .id(id)
            .test_support()
            .flex()
            .flex_none()
            .items_center()
            .h(px(space::control(tokens.size) + 2.))
            .px(px(12.))
            .rounded(px(6.))
            .border_1()
            .border_color(edge)
            .bg(fill)
            .text_color(ink)
            .slot(TextRole::Ui, tokens)
            .strong()
            .whitespace_nowrap()
            .aria_label(label)
            .child(label),
    )
}
