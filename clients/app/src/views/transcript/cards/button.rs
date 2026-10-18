//! The buttons of a card (`app.md` §4): 30 px tall, 6 px radius, a 1 px
//! `line` border on `surface`; the primary one is `accent`.

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, App, ClickEvent, ElementId, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window,
};

use crate::theme::Tokens;

/// A button saying `label`. `primary` is the one to press.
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
        .h(px(30.))
        .px(px(12.))
        .rounded(px(6.))
        .border_1()
        .border_color(edge)
        .bg(fill)
        .text_color(ink)
        .text_size(px(13.))
        .font_weight(if primary {
            FontWeight::SEMIBOLD
        } else {
            FontWeight::MEDIUM
        })
        .whitespace_nowrap()
        .cursor_pointer()
        .when(!primary, move |button| {
            button.hover(move |b| b.bg(t.raised))
        })
        .aria_label(label)
        .child(label)
        .on_click(on_click)
}
