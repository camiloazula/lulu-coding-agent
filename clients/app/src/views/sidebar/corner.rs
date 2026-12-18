//! The buttons of the window's corners: 28 px, an icon alone, a press, one
//! of a set, or dead.

use gpui_kit::component::Icon;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, App, ClickEvent, InteractiveElement as _, IntoElement, MouseButton,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window,
};

use crate::theme::Tokens;

/// A corner button and the icon in it: the size of every icon-only button
/// of the window (the review pane's toolbar too), a step over the 14 px of
/// the icons beside text, and inside the 34 px strip. It holds no text, so it
/// stays this size at every text size.
const CORNER: f32 = 28.;

const CORNER_ICON: f32 = 16.;

/// The button of [`panel_toggle`] with a press of its own: the sheet's close
/// `×` is one.
pub(in crate::views) fn corner_button(
    id: &'static str,
    icon: Icon,
    label: &'static str,
    tip: String,
    tokens: &Tokens,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let button = CornerButton {
        id,
        icon,
        label,
        tip,
    };
    corner_control(button, Corner::Button, tokens, on_click)
}

/// One of a set of corner buttons, of which one is on (the strip's view
/// switch): the same button, and the one in use is on `raised` with its icon
/// painted by the caller in `accent`.
pub(in crate::views) fn corner_choice(
    id: &'static str,
    icon: Icon,
    label: &'static str,
    on: bool,
    tokens: &Tokens,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let button = CornerButton {
        id,
        icon,
        label,
        tip: label.to_string(),
    };
    corner_control(button, Corner::Choice(on), tokens, on_click)
}

/// What a corner button shows: its id, its icon, the label a screen reader
/// says and its tooltip.
pub(super) struct CornerButton {
    pub(super) id: &'static str,
    pub(super) icon: Icon,
    pub(super) label: &'static str,
    pub(super) tip: String,
}

/// What a corner button is: a press, one of a set of which one is on, or dead.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Corner {
    Button,
    Choice(bool),
    Dead,
}

/// A corner button that may have nowhere to go: then it is `line`, with no
/// pointer cursor, no hover and no click, and keeps its tooltip and its label.
/// Its press still never starts a drag of the window.
pub(super) fn corner_control(
    button: CornerButton,
    kind: Corner,
    tokens: &Tokens,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let CornerButton {
        id,
        icon,
        label,
        tip,
    } = button;
    let (raised, text) = (tokens.raised, tokens.text);
    let enabled = kind != Corner::Dead;
    div()
        .id(id)
        .test_support()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(CORNER))
        .rounded(px(5.))
        .text_color(if enabled { tokens.hint } else { tokens.line })
        .when(kind == Corner::Choice(true), |button| button.bg(raised))
        .when_some(
            match kind {
                Corner::Choice(on) => Some(on),
                _ => None,
            },
            gpui_kit::StatefulInteractiveElement::aria_selected,
        )
        .when(enabled, |button| {
            button
                .cursor_pointer()
                .hover(move |button| button.bg(raised).text_color(text))
                .on_click(on_click)
        })
        .aria_label(label)
        // A press on it is no press on the strip it sits in: it never starts
        // a drag of the window.
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .tooltip(move |window, cx| {
            gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx)
        })
        .child(gpui_kit::component::Sizable::with_size(
            icon,
            px(CORNER_ICON),
        ))
}
