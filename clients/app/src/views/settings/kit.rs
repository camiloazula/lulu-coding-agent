//! The small controls the Settings sheet is made of (`app.md` §9.12, §10):
//! a heading, a text field with its note, a switch row, buttons, a choose-one
//! list row, a text box. Every colour is a token.
//!
//! A heading, a field, a row and a choice are also what the search takes you
//! to (`index`): the one a search aimed at ([`SearchAim`]) is marked and reports
//! where it was laid out, so the page can bring it into view.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::Disableable as _;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, AnyElement, App, Bounds, ClickEvent, Div, ElementId, Entity, Focusable, Hsla as Paint,
    InteractiveElement as _, IntoElement, ParentElement as _, Pixels, ScrollHandle, SharedString,
    Stateful, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window,
};

use crate::icons::Chrome;
use crate::theme::{space, Colour, TextRole, Tokens, Type as _};

/// What a page draws that the search can take you to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PagePart {
    Heading,
    Field,
    Row,
    Choice,
}

/// One heading, field, row or choice a page drew, with the id it gave it and
/// the words it shows for it (a choice's label, a heading's text).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DrawnPart {
    pub part: PagePart,
    pub id: ElementId,
    pub label: String,
}

/// What the page being drawn is told, for the length of the draw.
#[derive(Default)]
struct Drawing {
    /// The element a search sent the person to.
    aim: Option<SearchAim>,
    /// Where a test collects what the page drew.
    drawn: Option<Vec<DrawnPart>>,
}

thread_local! {
    static DRAWING: RefCell<Drawing> = RefCell::new(Drawing::default());
}

/// The element a search sent the person to: marked while the page draws it,
/// and the place it was laid out, which [`Self::reveal`] scrolls into view.
#[derive(Clone)]
pub struct SearchAim {
    id: ElementId,
    bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
}

/// How far a page's scroll keeps an element from its edge when it brings it
/// into view.
const REVEAL_MARGIN: f32 = 16.;
/// How far a marked element reaches left of its words, so the mark does not
/// move them: its 2 px bar and the padding after it.
const MARK_BLEED: f32 = 8.;
/// The width of the mark's bar.
const MARK_BAR: f32 = 2.;

impl SearchAim {
    #[must_use]
    pub fn new(id: ElementId) -> Self {
        Self {
            id,
            bounds: Rc::default(),
        }
    }

    /// Where the element was laid out in the last frame that drew it; `None`
    /// when that frame did not draw it.
    #[must_use]
    pub fn bounds(&self) -> Option<Bounds<Pixels>> {
        self.bounds.get()
    }

    /// Forget where the element was: the page about to be drawn says it again
    /// if it draws the element.
    pub fn forget(&self) {
        self.bounds.set(None);
    }

    /// Both are the one aim (a clone of it), not two aims at the same id.
    #[must_use]
    pub fn same(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.bounds, &other.bounds)
    }

    /// A child that fills the element and tells where it was laid out.
    fn sense(&self) -> impl IntoElement {
        let bounds = self.bounds.clone();
        gpui_kit::canvas(move |at, _, _| bounds.set(Some(at)), |_, (), _, _| {})
            .absolute()
            .size_full()
    }

    /// Scroll `page` the least it takes to show the element, with a margin
    /// round it; one taller than the page shows its top. Nothing moves when
    /// it is not laid out.
    pub fn reveal(&self, page: &ScrollHandle) {
        let Some(target) = self.bounds.get() else {
            return;
        };
        let (view, margin) = (page.bounds(), px(REVEAL_MARGIN));
        let mut offset = page.offset();
        if target.size.height > view.size.height - margin * 2. || target.top() < view.top() + margin
        {
            offset.y += view.top() + margin - target.top();
        } else if target.bottom() > view.bottom() - margin {
            offset.y -= target.bottom() - (view.bottom() - margin);
        }
        offset.y = offset.y.min(px(0.)).max(-page.max_offset().y);
        page.set_offset(offset);
    }
}

/// Draw with `aim` the element a search sent the person to: the heading, field,
/// row or choice with its id is marked and reports where it sits.
pub fn aiming<R>(aim: Option<&SearchAim>, draw: impl FnOnce() -> R) -> R {
    let before = DRAWING.with(|drawing| drawing.borrow_mut().aim.take());
    DRAWING.with(|drawing| drawing.borrow_mut().aim = aim.cloned());
    let drawn = draw();
    DRAWING.with(|drawing| drawing.borrow_mut().aim = before);
    drawn
}

/// Run `draw` and say which headings, fields, rows and choices it drew: for
/// the test that keeps the search's index in step with the pages.
pub fn recording<R>(draw: impl FnOnce() -> R) -> (R, Vec<DrawnPart>) {
    let before = DRAWING.with(|drawing| drawing.borrow_mut().drawn.replace(Vec::new()));
    let result = draw();
    let drawn = DRAWING.with(|drawing| std::mem::replace(&mut drawing.borrow_mut().drawn, before));
    (result, drawn.unwrap_or_default())
}

/// A part of a page, on its way into the tree: told to the test that records,
/// and, when a search aimed at it, given the sensor and (for a heading, a
/// field or a row) the mark, a bar of `accent` at its left. A choice is not marked: it is chosen or hovered
/// already.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(super) fn reach(
    element: Stateful<Div>,
    id: &ElementId,
    part: PagePart,
    label: &str,
    t: &Tokens,
) -> Stateful<Div> {
    let aim = DRAWING.with(|drawing| {
        let mut drawing = drawing.borrow_mut();
        if let Some(list) = drawing.drawn.as_mut() {
            list.push(DrawnPart {
                part,
                id: id.clone(),
                label: label.to_string(),
            });
        }
        drawing.aim.clone().filter(|aim| aim.id == *id)
    });
    let Some(aim) = aim else {
        return element;
    };
    let element = element.relative().child(aim.sense());
    if part == PagePart::Choice {
        return element;
    }
    // A bar of `accent` at the left and no fill, as the sidebar's current row
    // has: a fill would swallow a switch's off track, which is a dark grey.
    element
        .border_l_2()
        .border_color(t.accent)
        .ml(px(-MARK_BLEED))
        .pl(px(MARK_BLEED - MARK_BAR))
}

/// The id of the heading `text`, as the index names it.
#[must_use]
pub fn heading_id(text: &str) -> ElementId {
    (ElementId::from("heading"), text.to_string()).into()
}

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
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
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
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub fn title(text: impl Into<SharedString>, t: &Tokens) -> impl IntoElement {
    div().slot(TextRole::Heading, t).strong().child(text.into())
}

/// A group's heading inside a page: `Meta`, medium, in `hint`.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub fn heading(text: &str, t: &Tokens) -> impl IntoElement {
    let id = heading_id(text);
    reach(div().id(id.clone()), &id, PagePart::Heading, text, t)
        .pt(px(6.))
        .slot(TextRole::Meta, t)
        .strong()
        .text_color(t.hint)
        .child(text.to_string())
}

/// A group's heading the search does not take you to ([`heading`] without
/// the id): drawn the same, for a group whose own rows are what the search
/// finds (Security's sandbox and permission mode).
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub fn heading_plain(text: &str, t: &Tokens) -> AnyElement {
    div()
        .pt(px(6.))
        .slot(TextRole::Meta, t)
        .strong()
        .text_color(t.hint)
        .child(text.to_string())
        .into_any_element()
}

/// A line of small words: a note under a field, a status, a footer.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub fn note(
    id: impl Into<ElementId>,
    text: impl Into<SharedString>,
    tone: Tone,
    t: &Tokens,
) -> AnyElement {
    div()
        .id(id)
        .test_support()
        .slot(TextRole::Meta, t)
        .text_color(tone.colour(t))
        .child(text.into())
        .into_any_element()
}

/// A text field: the label in `muted` over the control, then the note under
/// it (`hint`, or `err` when the field is a warning). Both are the page's
/// width less 24 px (`app.md` §9.12), so a long label or note wraps with the
/// page and not in a column of its own.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub fn field(
    id: impl Into<ElementId>,
    label: &str,
    control: impl IntoElement,
    detail: Option<(String, Tone)>,
    t: &Tokens,
) -> AnyElement {
    let id = id.into();
    reach(v_flex().id(id.clone()), &id, PagePart::Field, label, t)
        .test_support()
        .gap(px(6.))
        .pr(px(24.))
        .child(div().text_color(t.muted).child(label.to_string()))
        .child(control)
        .children(detail.map(|(words, tone)| {
            div()
                .id((id.clone(), "note"))
                .test_support()
                .aria_label(words.clone())
                .slot(TextRole::Meta, t)
                .text_color(tone.colour(t))
                .child(words)
        }))
        .into_any_element()
}

/// A switch or choice row: the name in `text` over its description in
/// `muted`, both on the left and wrapping, the control on the right and
/// centred (`app.md` §9.12). The row's accessibility label is the name; the
/// rule between rows is [`rows`]'.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub fn row(
    id: impl Into<ElementId>,
    label: &str,
    control: impl IntoElement,
    description: Option<&str>,
    t: &Tokens,
) -> AnyElement {
    let id = id.into();
    reach(h_flex().id(id.clone()), &id, PagePart::Row, label, t)
        .test_support()
        .items_center()
        .gap(px(16.))
        .aria_label(label.to_string())
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap(px(2.))
                .child(div().text_color(t.text).strong().child(label.to_string()))
                .children(description.map(|words| {
                    div()
                        .slot(TextRole::Meta, t)
                        .text_color(t.muted)
                        .child(words.to_string())
                })),
        )
        .child(div().flex_none().child(control))
        .into_any_element()
}

/// A run of [`row`]s (or anything else the page lists the same way): padded
/// alike, with a `line` rule between one and the next and none after the last.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub fn rows(items: Vec<AnyElement>, t: &Tokens) -> AnyElement {
    let last = items.len().saturating_sub(1);
    v_flex()
        .children(items.into_iter().enumerate().map(|(at, item)| {
            div()
                .py(px(10.))
                .when(at < last, |item| item.border_b_1().border_color(t.line))
                .child(item)
        }))
        .into_any_element()
}

/// What a button is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ButtonPurpose {
    Plain,
    Primary,
    Danger,
}

/// A 30 px button, 6 px radius: `surface` on a `line` border; the primary one
/// is `accent`; the one that deletes has its word in `err`.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub fn button(
    id: impl Into<ElementId>,
    label: &str,
    kind: ButtonPurpose,
    t: &Tokens,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let (fill, border, word) = match kind {
        ButtonPurpose::Plain => (t.surface, t.line, t.text),
        ButtonPurpose::Primary => (t.accent, t.accent, t.bg),
        ButtonPurpose::Danger => (t.surface, t.line, t.err),
    };
    let raised = t.raised;
    h_flex()
        .id(id)
        .test_support()
        .flex_none()
        .items_center()
        .justify_center()
        .gap(px(6.))
        .h(px(space::control(t.size)))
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
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub fn problem_pill(
    id: impl Into<ElementId>,
    word: impl Into<SharedString>,
    open: Option<bool>,
    colour: Paint,
    t: &Tokens,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let word: SharedString = word.into();
    let tip = word.clone();
    let raised = t.raised;
    let pill = h_flex()
        .id(id)
        .test_support()
        .max_w_full()
        .min_w_0()
        .items_center()
        .gap(px(6.))
        .px(px(10.))
        .h(px(TextRole::Ui.line_at(t.size) + 6.))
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
            .child(
                div()
                    .flex_none()
                    .text_color(t.hint)
                    .child(if open { "▾" } else { "▸" }),
            )
            .on_click(on_click)
            .into_any_element(),
        None => pill.aria_label(word).into_any_element(),
    }
}

/// The raw words behind a [`problem_pill`], as the server or the transport
/// said them: in code, in `err`, on a sunk block under the pill. Its label is
/// the words themselves.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub fn problem_details(
    id: impl Into<ElementId>,
    words: &str,
    mono: SharedString,
    t: &Tokens,
) -> AnyElement {
    div()
        .id(id)
        .test_support()
        .aria_label(words.to_string())
        .p(px(10.))
        .rounded(px(6.))
        .border_1()
        .border_color(t.line)
        .bg(t.sunk)
        .code(TextRole::Meta, t, mono)
        .text_color(t.err)
        .child(words.to_string())
        .into_any_element()
}

/// A 30 px square [`button`] that shows `icon` in `muted`; `label` is its
/// tooltip and its accessibility label, so it carries no word of its own.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub fn icon_button(
    id: impl Into<ElementId>,
    icon: Chrome,
    label: impl Into<SharedString>,
    t: &Tokens,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let label = label.into();
    let tip = label.clone();
    let raised = t.raised;
    h_flex()
        .id(id)
        .test_support()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(30.))
        .rounded(px(6.))
        .border_1()
        .border_color(t.line)
        .bg(t.surface)
        .cursor_pointer()
        .hover(move |button| button.bg(raised))
        .aria_label(label)
        .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
        .child(icon.painted(t.muted))
        .on_click(on_click)
        .into_any_element()
}

/// A switch: its colour is the state (`ok` when on, the track when off) and
/// its accessibility label names the row, so it carries no word of its own.
/// The control of a [`row`].
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub fn switch(
    id: impl Into<ElementId>,
    on: bool,
    label: &str,
    t: &Tokens,
    on_change: impl Fn(&bool, &mut Window, &mut App) + 'static,
) -> AnyElement {
    Switch::new(id)
        .checked(on)
        .color(t.ok)
        .accessibility_label(label.to_string())
        .on_change(on_change)
        .into_any_element()
}

/// A [`switch`] that cannot be turned: a setting that is saved and has no
/// effect now (`agent::commands::security::SecurityRow::dormant`). Its state is what
/// is saved, and a press does nothing.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub fn switch_disabled(id: impl Into<ElementId>, on: bool, label: &str, t: &Tokens) -> AnyElement {
    Switch::new(id)
        .checked(on)
        .color(t.ok)
        .accessibility_label(label.to_string())
        .disabled(true)
        .into_any_element()
}

/// What a [`row`] holds where its switch would be when it cannot be turned
/// off: `locked` in italic `hint`.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub fn locked_word(t: &Tokens) -> AnyElement {
    div()
        .italic()
        .slot(TextRole::Meta, t)
        .text_color(t.hint)
        .child("locked")
        .into_any_element()
}

/// A row of a choose-one list: `●` chosen, `○` the others, the label, what it
/// is in `muted`; the focused one is `raised`.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub fn choice(
    id: impl Into<ElementId>,
    label: &str,
    description: &str,
    chosen: bool,
    t: &Tokens,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let raised = t.raised;
    let id = id.into();
    reach(h_flex().id(id.clone()), &id, PagePart::Choice, label, t)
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
                .strong()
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

/// The width of a [`picture`]'s art, and its height.
pub const PICTURE_SIZE: (f32, f32) = (88., 56.);
/// The width of a [`hex_field`]'s pill.
const HEX_WIDTH: f32 = 124.;
/// The width of a [`hex_field`]'s dot, which is round.
const DOT: f32 = 14.;
/// The side of the button the dot sits in, so it is not a small mark to hit.
const DOT_BUTTON: f32 = 22.;

/// A picture button: `art` in a 6 px radius box on a `line` border, inside a
/// 2 px ring that is `text` when `chosen` and clear when not (the accent never
/// borders a box, §4). No word under it: `label` is its tooltip and its
/// accessibility label, and it says whether it is chosen. A choice of the
/// row it sits in, which is what the search finds, so it does not
/// [`reach`].
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub fn picture(
    id: impl Into<ElementId>,
    label: &str,
    chosen: bool,
    art: impl IntoElement,
    t: &Tokens,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let label = SharedString::from(label.to_string());
    let tip = label.clone();
    let hint = t.hint;
    div()
        .id(id)
        .test_support()
        .flex_none()
        .p(px(2.))
        .rounded(px(9.))
        .border_2()
        .border_color(if chosen { t.text } else { t.clear() })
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
                .border_color(t.line)
                .overflow_hidden()
                .child(art),
        )
        .on_click(on_click)
        .into_any_element()
}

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

/// A colour typed as `#rrggbb`, as one round-ended pill on `surface` and a
/// `line` border (`hint` while the box has the keyboard): a button holding a
/// 14 px round dot of `dot` (the colour in force, which may not be what was
/// typed), then the text box `state` with no border of its own. `id` names
/// the box (`{id}-box`). `popover` is placed by its owner against the pill's
/// bounds, which [`Dot::pill`] holds.
#[expect(clippy::too_many_arguments, reason = "over the 6-parameter limit")]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub fn hex_field(
    state: &Entity<InputState>,
    id: impl Into<SharedString>,
    dot: Dot,
    popover: Option<AnyElement>,
    t: &Tokens,
    window: &Window,
    cx: &App,
) -> AnyElement {
    let id: SharedString = id.into();
    let focused = Focusable::focus_handle(state, cx).is_focused(window);
    let height = space::control(t.size);
    let raised = t.raised;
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
        .bg(t.surface)
        .border_1()
        .border_color(if focused { t.hint } else { t.line })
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
                        .border_color(t.line)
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
                        .slot(TextRole::Ui, t),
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
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub fn locked(id: impl Into<ElementId>, label: &str, description: &str, t: &Tokens) -> AnyElement {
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
                .text_color(t.muted)
                .child(description.to_string()),
        )
        .child(locked_word(t))
        .into_any_element()
}

/// A text box for a field: a control tall, the input's own border. `id` names
/// the field to a person using it and to a test; the box is `{id}-box`. Two
/// fields of a page that can share a name are drawn by [`input_box_keyed`].
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub fn input_box(
    state: &Entity<InputState>,
    id: impl Into<SharedString>,
    t: &Tokens,
) -> impl IntoElement {
    let id: SharedString = id.into();
    input_box_keyed(state, id.clone(), id, t)
}

/// [`input_box`] for a field whose name is not its own: `key`, which is
/// unique on the page (the field's id, not its words), is what the box is
/// `{key}-box` by, and `name` is what the field is called.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub fn input_box_keyed(
    state: &Entity<InputState>,
    key: impl Into<SharedString>,
    name: impl Into<SharedString>,
    t: &Tokens,
) -> impl IntoElement {
    let key: SharedString = key.into();
    div()
        .id(SharedString::from(format!("{key}-box")))
        .test_support()
        .h(px(space::control(t.size)))
        .child(Input::new(state).accessibility_id(name.into()))
}

/// [`input_box_keyed`] for a field that cannot be edited: a setting that is
/// saved and has no effect now. It takes no focus and no text.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub fn input_box_disabled(
    state: &Entity<InputState>,
    key: impl Into<SharedString>,
    name: impl Into<SharedString>,
    t: &Tokens,
) -> impl IntoElement {
    let key: SharedString = key.into();
    div()
        .id(SharedString::from(format!("{key}-box")))
        .test_support()
        .h(px(space::control(t.size)))
        .child(
            Input::new(state)
                .accessibility_id(name.into())
                .disabled(true),
        )
}

/// Where a box was last drawn, set by its own draw: what a press is measured
/// against.
pub type Reach = Rc<Cell<Option<Bounds<Pixels>>>>;

/// [`input_box_keyed`] for a secret: masked as typed, with an eye at its end
/// (`{key}-reveal`) that shows what was typed in clear and masks it again.
/// The box never holds a stored secret, so the eye shows only what was typed.
/// `reach` takes the box's bounds, the eye included, at each draw: a press
/// there is not a leaving of the field.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub fn secret_box(
    state: &Entity<InputState>,
    key: impl Into<SharedString>,
    name: impl Into<SharedString>,
    reach: Reach,
    t: &Tokens,
    cx: &App,
) -> impl IntoElement {
    let key: SharedString = key.into();
    let masked = state.read(cx).presentation().is_masked();
    let (icon, words) = if masked {
        (Chrome::Reveal, "Show what was typed")
    } else {
        (Chrome::Conceal, "Hide what was typed")
    };
    let raised = t.raised;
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
        .child(icon.painted(t.muted))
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
        .h(px(space::control(t.size)))
        .child(Input::new(state).accessibility_id(name.into()).suffix(eye))
        .child(
            gpui_kit::canvas(move |at, _, _| reach.set(Some(at)), |_, (), _, _| {})
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
        )
}

/// A section's page: its title, then what it holds, scrolling with `scroll`,
/// which a search moves to bring a setting into view.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub fn page(
    scroll: &ScrollHandle,
    id: &'static str,
    heading_text: &str,
    body: Vec<AnyElement>,
    t: &Tokens,
) -> AnyElement {
    page_with(
        scroll,
        id,
        title(heading_text.to_string(), t).into_any_element(),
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
        .gap(px(space::L))
        .overflow_y_scroll()
        .track_scroll(scroll)
        .child(header)
        .children(body)
        .into_any_element()
}
