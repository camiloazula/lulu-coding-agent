//! The small parts of the pane: a 30 px button (`app.md` §4: 6 px radius),
//! and the footer row of keys.

use gpui_kit::component::h_flex;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, App, ClickEvent, ElementId, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _,
    TestSupportExt as _, Window,
};

use crate::theme::Tokens;
use crate::views::keycap::keycap;

/// How a button reads: the primary one is `accent`, the dangerous one
/// colours its words `err`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Look {
    Plain,
    Primary,
    Danger,
}

/// A button (§4: 30 px tall, 6 px radius). A disabled one answers no click.
pub(super) fn button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    look: Look,
    enabled: bool,
    t: &Tokens,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let label: SharedString = label.into();
    let t = *t;
    let (fill, border, words) = match look {
        Look::Primary => (t.accent, t.accent, t.bg),
        Look::Danger => (t.surface, t.line, t.err),
        Look::Plain => (t.surface, t.line, t.text),
    };
    h_flex()
        .id(id)
        .test_support()
        .aria_label(label.clone())
        .flex_none()
        .items_center()
        .h(px(30.))
        .px(px(12.))
        .rounded(px(6.))
        .border_1()
        .border_color(border)
        .bg(fill)
        .text_color(if enabled { words } else { t.hint })
        .font_weight(if look == Look::Primary {
            FontWeight::SEMIBOLD
        } else {
            FontWeight::MEDIUM
        })
        .text_size(px(13.))
        .when(enabled, |button| {
            button
                .cursor_pointer()
                // The primary button keeps its fill: `raised` is a tint of
                // white or black and would grey it.
                .when(look != Look::Primary, |button| {
                    button.hover(move |button| button.bg(t.raised))
                })
                .on_click(on_click)
        })
        .child(label)
}

/// A row of keys and what they do, `←→ previous or next step`, in `hint`.
pub(super) fn keys_row(keys: &[(String, &'static str)], t: &Tokens) -> impl IntoElement {
    h_flex()
        .id("pane-keys")
        .test_support()
        .flex_none()
        .flex_wrap()
        .gap_x(px(18.))
        .gap_y(px(4.))
        .px(px(16.))
        .py(px(8.))
        .border_t_1()
        .border_color(t.line)
        .text_size(px(12.))
        .text_color(t.hint)
        .children(keys.iter().map(|(key, words)| {
            h_flex()
                .gap(px(6.))
                .child(keycap(key.clone(), t, false))
                .child(div().child(*words))
        }))
}
