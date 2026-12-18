//! The small controls the Settings sheet is made of (`app.md` §9.12, §10):
//! a heading, a text field with its note, a switch row, buttons, a choose-one
//! list row, a text box. Every colour is a token.
//!
//! A heading, a field, a row and a choice are also what the search takes you
//! to (`index`): the one a search aimed at ([`SearchAim`]) is marked and reports
//! where it was laid out, so the page can bring it into view.

mod aim;
mod controls;
mod text_boxes;

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, AnyElement, App, Bounds, ClickEvent, ElementId, Entity, Focusable, Hsla as Paint,
    InteractiveElement as _, IntoElement, ParentElement as _, Pixels, ScrollHandle, SharedString,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window,
};

pub(super) use self::aim::reach;
pub use self::aim::{aiming, heading_id, recording, DrawnPart, PagePart, Reach, SearchAim};
pub use self::controls::{
    button, choice, icon_button, locked_word, menu_is_open, picture, problem_details, problem_pill,
    switch, switch_disabled, ButtonPurpose, PICTURE_SIZE,
};
pub use self::text_boxes::{input_box, input_box_disabled, input_box_keyed, secret_box};
use crate::theme::{space, Colour, TextRole, Tokens, Type as _};

/// How a line of words is meant: the token it takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Text,
    Muted,
    Hint,
    Ok,
    Err,
}

impl Tone {
    pub fn colour(self, tokens: &Tokens) -> Paint {
        match self {
            Self::Text => tokens.text,
            Self::Muted => tokens.muted,
            Self::Hint => tokens.hint,
            Self::Ok => tokens.ok,
            Self::Err => tokens.err,
        }
    }
}

/// The page's title: the section or the provider being edited.
pub fn title(text: impl Into<SharedString>, tokens: &Tokens) -> impl IntoElement {
    div()
        .slot(TextRole::Heading, tokens)
        .strong()
        .child(text.into())
}

/// A group's heading inside a page: `Meta`, medium, in `hint`.
pub fn heading(text: &str, tokens: &Tokens) -> impl IntoElement {
    let id = heading_id(text);
    reach(div().id(id.clone()), &id, PagePart::Heading, text, tokens)
        .pt(px(6.))
        .slot(TextRole::Meta, tokens)
        .strong()
        .text_color(tokens.hint)
        .child(text.to_string())
}

/// A group's heading the search does not take you to ([`heading`] without
/// the id): drawn the same, for a group whose own rows are what the search
/// finds (Security's sandbox and permission mode).
pub fn heading_plain(text: &str, tokens: &Tokens) -> AnyElement {
    div()
        .pt(px(6.))
        .slot(TextRole::Meta, tokens)
        .strong()
        .text_color(tokens.hint)
        .child(text.to_string())
        .into_any_element()
}

/// A line of small words: a note under a field, a status, a footer.
pub fn note(
    id: impl Into<ElementId>,
    text: impl Into<SharedString>,
    tone: Tone,
    tokens: &Tokens,
) -> AnyElement {
    div()
        .id(id)
        .test_support()
        .slot(TextRole::Meta, tokens)
        .text_color(tone.colour(tokens))
        .child(text.into())
        .into_any_element()
}

/// A text field: the label in `muted` over the control, then the note under
/// it (`hint`, or `err` when the field is a warning). Both are the page's
/// width less 24 px (`app.md` §9.12), so a long label or note wraps with the
/// page and not in a column of its own.
pub fn field(
    id: impl Into<ElementId>,
    label: &str,
    control: impl IntoElement,
    detail: Option<(String, Tone)>,
    tokens: &Tokens,
) -> AnyElement {
    let id = id.into();
    reach(v_flex().id(id.clone()), &id, PagePart::Field, label, tokens)
        .test_support()
        .gap(px(6.))
        .pr(px(24.))
        .child(div().text_color(tokens.muted).child(label.to_string()))
        .child(control)
        .children(detail.map(|(words, tone)| {
            div()
                .id((id.clone(), "note"))
                .test_support()
                .aria_label(words.clone())
                .slot(TextRole::Meta, tokens)
                .text_color(tone.colour(tokens))
                .child(words)
        }))
        .into_any_element()
}

/// A switch or choice row: the name in `text` over its description in
/// `muted`, both on the left and wrapping, the control on the right and
/// centred (`app.md` §9.12). The row's accessibility label is the name; the
/// rule between rows is [`rows`]'.
pub fn row(
    id: impl Into<ElementId>,
    label: &str,
    control: impl IntoElement,
    description: Option<&str>,
    tokens: &Tokens,
) -> AnyElement {
    let id = id.into();
    reach(h_flex().id(id.clone()), &id, PagePart::Row, label, tokens)
        .test_support()
        .items_center()
        .gap(px(16.))
        .aria_label(label.to_string())
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap(px(2.))
                .child(
                    div()
                        .text_color(tokens.text)
                        .strong()
                        .child(label.to_string()),
                )
                .children(description.map(|words| {
                    div()
                        .slot(TextRole::Meta, tokens)
                        .text_color(tokens.muted)
                        .child(words.to_string())
                })),
        )
        .child(div().flex_none().child(control))
        .into_any_element()
}

/// A run of [`row`]s (or anything else the page lists the same way): padded
/// alike, with a `line` rule between one and the next and none after the last.
pub fn rows(items: Vec<AnyElement>, tokens: &Tokens) -> AnyElement {
    let last = items.len().saturating_sub(1);
    v_flex()
        .children(items.into_iter().enumerate().map(|(at, item)| {
            div()
                .py(px(10.))
                .when(at < last, |item| {
                    item.border_b_1().border_color(tokens.line)
                })
                .child(item)
        }))
        .into_any_element()
}

/// The width of a [`hex_field`]'s pill.
const HEX_WIDTH: f32 = 124.;
/// The width of a [`hex_field`]'s dot, which is round.
const DOT: f32 = 14.;
/// The side of the button the dot sits in, so it is not a small mark to hit.
const DOT_BUTTON: f32 = 22.;

/// What a click on a [`Dot`] does.
pub type Clicked = Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// The button in a [`hex_field`]: its id, its words, the colour of its dot,
/// whether what it opens is open, where it and the pill round it were drawn
/// (written at every draw, so a press on one can be told from a press
/// elsewhere, and what it opens can be placed against the pill) and what a
/// click does.
pub struct Dot {
    pub id: &'static str,
    pub label: &'static str,
    pub colour: Colour,
    pub expanded: bool,
    pub sensed: Rc<Cell<Option<Bounds<Pixels>>>>,
    pub pill: Rc<Cell<Option<Bounds<Pixels>>>>,
    pub on_click: Clicked,
}

/// A colour field's parts: the text box `state`, the name `id` it goes by
/// (the box is `{id}-box`), the [`Dot`] beside it, and the `popover` its
/// owner places against the pill's bounds, which [`Dot::pill`] holds.
pub struct HexField<'a> {
    pub state: &'a Entity<InputState>,
    pub id: SharedString,
    pub dot: Dot,
    pub popover: Option<AnyElement>,
}

/// A colour typed as `#rrggbb`, as one round-ended pill on `surface` and a
/// `line` border (`hint` while the box has the keyboard): a button holding a
/// 14 px round dot of the field's [`Dot`] (the colour in force, which may not
/// be what was typed), then the field's text box with no border of its own,
/// and its popover, if any.
pub fn hex_field(hex: HexField<'_>, tokens: &Tokens, window: &Window, cx: &App) -> AnyElement {
    let HexField {
        state,
        id,
        dot,
        popover,
    } = hex;
    let focused = Focusable::focus_handle(state, cx).is_focused(window);
    let height = space::control(tokens.size);
    let raised = tokens.raised;
    let Dot {
        id: dot_id,
        label,
        colour,
        expanded,
        sensed,
        pill,
        on_click,
    } = dot;
    let field = h_flex()
        .relative()
        .flex_none()
        .items_center()
        .gap(px(4.))
        .w(px(HEX_WIDTH))
        .h(px(height))
        .pl(px(8.))
        .pr(px(12.))
        .rounded_full()
        .bg(tokens.surface)
        .border_1()
        .border_color(if focused { tokens.hint } else { tokens.line })
        .child(
            div()
                .id(dot_id)
                .test_support()
                .relative()
                .flex_none()
                .size(px(DOT_BUTTON))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .cursor_pointer()
                .hover(move |dot| dot.bg(raised))
                .aria_label(label)
                .aria_expanded(expanded)
                .tooltip(move |window, cx| Tooltip::new("Pick a colour").build(window, cx))
                .child(
                    div()
                        .size(px(DOT))
                        .rounded_full()
                        .border_1()
                        .border_color(tokens.line)
                        .bg(colour),
                )
                .child(
                    gpui_kit::canvas(move |at, _, _| sensed.set(Some(at)), |_, (), _, _| {})
                        .absolute()
                        .size_full(),
                )
                .on_click(move |event, window, cx| on_click(event, window, cx)),
        )
        .child(
            div()
                .id(SharedString::from(format!("{id}-box")))
                .test_support()
                .flex_1()
                .min_w_0()
                .h(px(height))
                .child(
                    Input::new(state)
                        .accessibility_id(id)
                        .appearance(false)
                        .bordered(false)
                        .p_0()
                        .slot(TextRole::Ui, tokens),
                ),
        );
    // The pill's own bounds, border included: the wrapper has no border of
    // its own, so what it senses is the pill to the pixel.
    div()
        .relative()
        .flex_none()
        .child(field)
        .child(
            gpui_kit::canvas(move |at, _, _| pill.set(Some(at)), |_, (), _, _| {})
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
        )
        .children(popover)
        .into_any_element()
}

/// A row that is there and cannot be changed: `locked` in italic `hint`.
pub fn locked(
    id: impl Into<ElementId>,
    label: &str,
    description: &str,
    tokens: &Tokens,
) -> AnyElement {
    h_flex()
        .id(id)
        .test_support()
        .items_baseline()
        .gap(px(10.))
        .px(px(10.))
        .py(px(6.))
        .aria_label(label.to_string())
        .aria_value("locked")
        .child(div().w(px(12.)).flex_none())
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
        .child(locked_word(tokens))
        .into_any_element()
}

/// A section's page: its title, then what it holds, scrolling with `scroll`,
/// which a search moves to bring a setting into view.
pub fn page(
    scroll: &ScrollHandle,
    id: &'static str,
    heading_text: &str,
    body: Vec<AnyElement>,
    tokens: &Tokens,
) -> AnyElement {
    page_with(
        scroll,
        id,
        title(heading_text.to_string(), tokens).into_any_element(),
        body,
    )
}

/// [`page`] under a `header` of its own: the title with buttons beside it.
pub fn page_with(
    scroll: &ScrollHandle,
    id: &'static str,
    header: AnyElement,
    body: Vec<AnyElement>,
) -> AnyElement {
    v_flex()
        .id(id)
        .test_support()
        .size_full()
        .px(px(space::XL + space::XS))
        .py(px(space::XL))
        .gap(px(space::LARGE))
        .overflow_y_scroll()
        .track_scroll(scroll)
        .child(header)
        .children(body)
        .into_any_element()
}
