//! The text boxes of the Settings sheet's fields: plain, keyed by a name
//! that is not their own, disabled, and masked for a secret.

use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::{
    div, px, App, Entity, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _,
};

use super::aim::Reach;
use crate::icons::Chrome;
use crate::theme::{space, Tokens};

/// A text box for a field: a control tall, the input's own border. `id` names
/// the field to a person using it and to a test; the box is `{id}-box`. Two
/// fields of a page that can share a name are drawn by [`input_box_keyed`].
pub fn input_box(
    state: &Entity<InputState>,
    id: impl Into<SharedString>,
    tokens: &Tokens,
) -> impl IntoElement {
    let id: SharedString = id.into();
    input_box_keyed(state, id.clone(), id, tokens)
}

/// [`input_box`] for a field whose name is not its own: `key`, which is
/// unique on the page (the field's id, not its words), is what the box is
/// `{key}-box` by, and `name` is what the field is called.
pub fn input_box_keyed(
    state: &Entity<InputState>,
    key: impl Into<SharedString>,
    name: impl Into<SharedString>,
    tokens: &Tokens,
) -> impl IntoElement {
    let key: SharedString = key.into();
    div()
        .id(SharedString::from(format!("{key}-box")))
        .test_support()
        .h(px(space::control(tokens.size)))
        .child(Input::new(state).accessibility_id(name.into()))
}

/// [`input_box_keyed`] for a field that cannot be edited: a setting that is
/// saved and has no effect now. It takes no focus and no text.
pub fn input_box_disabled(
    state: &Entity<InputState>,
    key: impl Into<SharedString>,
    name: impl Into<SharedString>,
    tokens: &Tokens,
) -> impl IntoElement {
    let key: SharedString = key.into();
    div()
        .id(SharedString::from(format!("{key}-box")))
        .test_support()
        .h(px(space::control(tokens.size)))
        .child(
            Input::new(state)
                .accessibility_id(name.into())
                .disabled(true),
        )
}

/// [`input_box_keyed`] for a secret: masked as typed, with an eye at its end
/// (`{key}-reveal`) that shows what was typed in clear and masks it again.
/// The box never holds a stored secret, so the eye shows only what was typed.
/// `reach` takes the box's bounds, the eye included, at each draw: a press
/// there is not a leaving of the field.
pub fn secret_box(
    state: &Entity<InputState>,
    key: impl Into<SharedString>,
    name: impl Into<SharedString>,
    reach: Reach,
    tokens: &Tokens,
    cx: &App,
) -> impl IntoElement {
    let key: SharedString = key.into();
    let masked = state.read(cx).presentation().is_masked();
    let (icon, words) = if masked {
        (Chrome::Reveal, "Show what was typed")
    } else {
        (Chrome::Conceal, "Hide what was typed")
    };
    let raised = tokens.raised;
    let flip = state.clone();
    let eye = div()
        .id(SharedString::from(format!("{key}-reveal")))
        .test_support()
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .size(px(22.))
        .rounded(px(4.))
        .cursor_pointer()
        .hover(move |eye| eye.bg(raised))
        .aria_label(words)
        .aria_value(if masked { "masked" } else { "shown" })
        .tooltip(move |window, cx| Tooltip::new(words).build(window, cx))
        .child(icon.painted(tokens.muted))
        // The keyboard stays in the box: the press does not take the focus.
        .on_mouse_down(gpui_kit::MouseButton::Left, |_, window, _| {
            window.prevent_default();
        })
        .on_click(move |_, window, cx| {
            flip.update(cx, |state, cx| {
                let masked = state.presentation().is_masked();
                state.set_masked(!masked, window, cx);
            });
        });
    div()
        .id(SharedString::from(format!("{key}-box")))
        .test_support()
        .relative()
        .h(px(space::control(tokens.size)))
        .child(Input::new(state).accessibility_id(name.into()).suffix(eye))
        .child(
            gpui_kit::canvas(move |at, _, _| reach.set(Some(at)), |_, (), _, _| {})
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
        )
}
