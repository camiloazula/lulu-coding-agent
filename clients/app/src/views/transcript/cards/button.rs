//! The buttons of a card (`app.md` §4): 30 px tall, 6 px radius, a 1 px
//! `line` border on `surface`; the primary one is `accent`.

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, App, ClickEvent, ElementId, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window,
};

use crate::theme::{space, TextRole, Tokens, Type as _};

/// A button saying `label`. `primary` is the one to press.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(in crate::views) fn pill(
    id: impl Into<ElementId>,
    label: &'static str,
    primary: bool,
    t: &Tokens,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let t = *t;
    let (fill, edge, ink) = if primary {
        (t.accent, t.accent, t.bg)
    } else {
        (t.surface, t.line, t.text)
    };
    div()
        .id(id)
        .test_support()
        .flex()
        .flex_none()
        .items_center()
        .h(px(space::control(t.size) + 2.))
        .px(px(12.))
        .rounded(px(6.))
        .border_1()
        .border_color(edge)
        .bg(fill)
        .text_color(ink)
        .slot(TextRole::Ui, &t)
        .strong()
        .whitespace_nowrap()
        .cursor_pointer()
        .when(!primary, move |button| {
            button.hover(move |b| b.bg(t.raised))
        })
        .aria_label(label)
        .child(label)
        .on_click(on_click)
}

/// A button that cannot be pressed yet: [`pill`] dimmed, with no pointer and
/// no click. `id` is still drawn, so a screen reader finds what is missing.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(in crate::views) fn pill_off(
    id: impl Into<ElementId>,
    label: &'static str,
    primary: bool,
    t: &Tokens,
) -> impl IntoElement {
    let (fill, edge, ink) = if primary {
        (t.accent, t.accent, t.bg)
    } else {
        (t.surface, t.line, t.text)
    };
    crate::theme::dimmed(
        div()
            .id(id)
            .test_support()
            .flex()
            .flex_none()
            .items_center()
            .h(px(space::control(t.size) + 2.))
            .px(px(12.))
            .rounded(px(6.))
            .border_1()
            .border_color(edge)
            .bg(fill)
            .text_color(ink)
            .slot(TextRole::Ui, t)
            .strong()
            .whitespace_nowrap()
            .aria_label(label)
            .child(label),
    )
}
