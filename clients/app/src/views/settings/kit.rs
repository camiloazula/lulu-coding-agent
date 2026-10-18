//! The small controls the Settings window is made of (`app.md` §9.12, §10):
//! a heading, a labelled field row with its note, buttons, a switch with its
//! word, a choose-one list row, a text box. Every colour is a token.

use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::{
    div, px, AnyElement, App, ClickEvent, Entity, FontWeight, Hsla as Paint,
    InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window,
};

use crate::theme::Tokens;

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
    pub fn colour(self, t: &Tokens) -> Paint {
        match self {
            Self::Text => t.text,
            Self::Muted => t.muted,
            Self::Hint => t.hint,
            Self::Ok => t.ok,
            Self::Err => t.err,
        }
    }
}

/// The page's title: the section or the provider being edited.
pub fn title(text: impl Into<SharedString>) -> impl IntoElement {
    div()
        .text_size(px(15.))
        .font_weight(FontWeight::SEMIBOLD)
        .child(text.into())
}

/// A group's heading inside a page: small capitals in `hint`.
pub fn heading(text: &str, t: &Tokens) -> impl IntoElement {
    div()
        .pt(px(6.))
        .text_size(px(11.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(t.hint)
        .child(text.to_uppercase())
}

/// A line of small words: a note under a field, a status, a footer.
pub fn note(
    id: impl Into<gpui_kit::ElementId>,
    text: impl Into<SharedString>,
    tone: Tone,
    t: &Tokens,
) -> AnyElement {
    div()
        .id(id)
        .test_support()
        .text_size(px(12.))
        .text_color(tone.colour(t))
        .child(text.into())
        .into_any_element()
}

/// A labelled field: the label in a 140 px column, the control beside it, and
/// under the control the note (`hint`, or `err` when the field is a warning).
pub fn field(
    id: impl Into<gpui_kit::ElementId>,
    label: &str,
    control: impl IntoElement,
    detail: Option<(String, Tone)>,
    t: &Tokens,
) -> AnyElement {
    let id = id.into();
    v_flex()
        .id(id.clone())
        .test_support()
        .gap(px(4.))
        .child(
            h_flex()
                .items_center()
                .gap(px(16.))
                .child(
                    div()
                        .w(px(140.))
                        .flex_none()
                        .text_color(t.muted)
                        .child(label.to_string()),
                )
                .child(div().flex_1().min_w_0().child(control)),
        )
        .children(detail.map(|(words, tone)| {
            h_flex().child(div().w(px(156.)).flex_none()).child(
                div()
                    .id((id.clone(), "note"))
                    .test_support()
                    .aria_label(words.clone())
                    .flex_1()
                    .min_w_0()
                    .text_size(px(12.))
                    .text_color(tone.colour(t))
                    .child(words),
            )
        }))
        .into_any_element()
}

/// What a button is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Plain,
    Primary,
    Danger,
}

/// A 30 px button, 6 px radius: `surface` on a `line` border; the primary one
/// is `accent`; the one that deletes has its word in `err`.
pub fn button(
    id: impl Into<gpui_kit::ElementId>,
    label: &str,
    kind: Kind,
    t: &Tokens,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let (fill, border, word) = match kind {
        Kind::Plain => (t.surface, t.line, t.text),
        Kind::Primary => (t.accent, t.accent, t.bg),
        Kind::Danger => (t.surface, t.line, t.err),
    };
    let raised = t.raised;
    h_flex()
        .id(id)
        .test_support()
        .flex_none()
        .items_center()
        .justify_center()
        .gap(px(6.))
        .h(px(30.))
        .px(px(12.))
        .rounded(px(6.))
        .border_1()
        .border_color(border)
        .bg(fill)
        .text_color(word)
        .font_weight(if kind == Kind::Primary {
            FontWeight::SEMIBOLD
        } else {
            FontWeight::MEDIUM
        })
        .cursor_pointer()
        .hover(move |button| {
            if kind == Kind::Primary {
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

/// A switch with its word beside it: `on` in `ok`, `off` in `hint`.
pub fn switch(
    id: impl Into<gpui_kit::ElementId>,
    on: bool,
    label: &str,
    t: &Tokens,
    on_change: impl Fn(&bool, &mut Window, &mut App) + 'static,
) -> AnyElement {
    h_flex()
        .items_center()
        .gap(px(8.))
        .child(
            Switch::new(id)
                .checked(on)
                .color(t.ok)
                .accessibility_label(label.to_string())
                .on_change(on_change),
        )
        .child(
            div()
                .text_color(if on { t.ok } else { t.hint })
                .child(if on { "on" } else { "off" }),
        )
        .into_any_element()
}

/// A row of a choose-one list: `●` chosen, `○` the others, the label, what it
/// is in `muted`; the focused one is `raised`.
pub fn choice(
    id: impl Into<gpui_kit::ElementId>,
    label: &str,
    description: &str,
    chosen: bool,
    t: &Tokens,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let raised = t.raised;
    h_flex()
        .id(id)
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
                .text_color(if chosen { t.accent } else { t.hint })
                .child(if chosen { "●" } else { "○" }),
        )
        .child(
            div()
                .min_w(px(150.))
                .flex_none()
                .font_weight(FontWeight::MEDIUM)
                .child(label.to_string()),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_color(t.muted)
                .child(description.to_string()),
        )
        .on_click(on_click)
        .into_any_element()
}

/// A row that is there and cannot be changed: `locked` in italic `hint`.
pub fn locked(
    id: impl Into<gpui_kit::ElementId>,
    label: &str,
    description: &str,
    t: &Tokens,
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
                .font_weight(FontWeight::MEDIUM)
                .child(label.to_string()),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_color(t.muted)
                .child(description.to_string()),
        )
        .child(
            div()
                .flex_none()
                .italic()
                .text_size(px(12.))
                .text_color(t.hint)
                .child("locked"),
        )
        .into_any_element()
}

/// A text box for a field: 28 px tall, the input's own border.
pub fn input_box(state: &Entity<InputState>, id: impl Into<SharedString>) -> impl IntoElement {
    div()
        .h(px(28.))
        .child(Input::new(state).accessibility_id(id.into()))
}

/// A section's page: its title, then what it holds, scrolling.
pub fn page(id: &'static str, heading_text: &str, body: Vec<AnyElement>) -> AnyElement {
    v_flex()
        .id(id)
        .test_support()
        .size_full()
        .px(px(28.))
        .py(px(22.))
        .gap(px(14.))
        .overflow_y_scroll()
        .child(title(heading_text.to_string()))
        .children(body)
        .into_any_element()
}
