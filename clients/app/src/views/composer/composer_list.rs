//! The list over the composer's top edge (`app.md` §9.13, §9.14): what the
//! `/` list and the `@` list are drawn in. The text keeps the keyboard and is
//! the filter, so the list has no field of its own: 6 px above the composer,
//! as wide as it up to 560 px, 320 px tall at most (less in a short window, 8 px from its top) before it
//! scrolls, the focused row in `raised`. Where the composer is not at the
//! bottom (the welcome's) and the list at its tallest would be cut above it,
//! with more room under, it drops from the composer's bottom edge instead;
//! the side is chosen for that height, never for the rows the text leaves, so
//! the list does not change sides as it is typed to.

use std::cell::Cell;

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    anchored, deferred, point, px, AnyElement, InteractiveElement as _, IntoElement, ParentElement,
    ScrollHandle, SharedString, StatefulInteractiveElement, Styled as _, TestSupportExt as _,
    Window,
};

use super::add_menu;
use super::popover::{drop_shadow, Side};
use crate::theme::{TextRole, Tokens, Type as _};
use crate::views::SessionView;

/// The gap between the list and the composer's top edge.
const GAP: f32 = 6.;
/// The list's widest.
const WIDTH: f32 = 560.;
/// The most the list shows before it scrolls.
const LIST_HEIGHT: f32 = 320.;
/// The room the list keeps from the window's edges.
const MARGIN: f32 = 8.;

/// Where a list is scrolled.
#[derive(Default)]
pub(in crate::views) struct Scroll {
    handle: ScrollHandle,
    /// The row the list was last scrolled to, so a wheel scroll is not pulled
    /// back to the focus on the next frame.
    scrolled_to: Cell<Option<usize>>,
}

impl Scroll {
    /// Before the list is drawn: scrolled to `focus` when the focus moved
    /// since it was last scrolled, so a wheel scroll is not pulled back on
    /// the next frame. Nothing is scrolled before the composer was drawn,
    /// as the list is not drawn then.
    pub(in crate::views) fn follow(&self, session_view: &SessionView, focus: usize) {
        let drawn = session_view
            .composer
            .fact_bounds
            .borrow()
            .contains_key(add_menu::COMPOSER_BOX);
        if drawn && self.scrolled_to.get() != Some(focus) {
            self.scrolled_to.set(Some(focus));
            self.handle.scroll_to_item(focus);
        }
    }
}

#[cfg(test)]
impl Scroll {
    /// The row the list was last scrolled to, for a pin.
    pub(in crate::views) fn scrolled_to(&self) -> Option<usize> {
        self.scrolled_to.get()
    }
}

/// Which list is over the composer: its id and where it is scrolled.
pub(in crate::views) struct ListBox<'a> {
    pub(in crate::views) id: &'static str,
    pub(in crate::views) scroll: &'a Scroll,
}

/// The list `list.id` over the composer, holding `rows`, where
/// [`Scroll::follow`] scrolled it; none before the composer was drawn.
pub(in crate::views) fn over_composer(
    session_view: &SessionView,
    list: ListBox<'_>,
    rows: Vec<AnyElement>,
    window: &Window,
    tokens: &Tokens,
) -> Option<AnyElement> {
    let composer = session_view
        .composer
        .fact_bounds
        .borrow()
        .get(add_menu::COMPOSER_BOX)
        .copied()?;
    let ListBox { id, scroll } = list;
    let width = composer.size.width.as_f32().min(WIDTH);
    // A short window leaves less room above the composer: the list drops
    // under it when that is where the room is, else gives way and scrolls.
    let above = composer.top().as_f32() - GAP - MARGIN;
    let below = window.viewport_size().height.as_f32() - composer.bottom().as_f32() - GAP - MARGIN;
    // The side is chosen for the list at its tallest, whatever is typed: the
    // rows it holds change with each key, and a list that changed sides with
    // them would jump as it is filtered.
    let side = Side::of(above, below, LIST_HEIGHT);
    let tallest = LIST_HEIGHT
        .min(match side {
            Side::Above => above,
            Side::Below => below,
        })
        .max(0.);
    let (y, anchor) = match side {
        Side::Above => (composer.top() - px(GAP), gpui_kit::Anchor::BottomLeft),
        Side::Below => (composer.bottom() + px(GAP), gpui_kit::Anchor::TopLeft),
    };
    let panel = v_flex()
        .id(id)
        .test_support()
        .w(px(width))
        .max_h(px(tallest))
        .py(px(4.))
        .overflow_y_scroll()
        .track_scroll(&scroll.handle)
        .bg(tokens.surface)
        .border_1()
        .border_color(tokens.line)
        .rounded(px(10.))
        .shadow(drop_shadow(tokens))
        .occlude()
        .slot(TextRole::Ui, tokens)
        .children(rows);
    Some(
        deferred(
            anchored()
                .position(point(composer.left(), y))
                .anchor(anchor)
                .child(panel),
        )
        .with_priority(1)
        .into_any_element(),
    )
}

/// A row of a list, `id`: inset, rounded, `raised` when focused or hovered.
pub(in crate::views) fn row(
    id: SharedString,
    focused: bool,
    tokens: &Tokens,
) -> impl StatefulInteractiveElement + ParentElement + IntoElement {
    h_flex()
        .id(id)
        .test_support()
        .mx(px(4.))
        .px(px(10.))
        .py(px(6.))
        .gap(px(12.))
        .items_center()
        .rounded(px(6.))
        .cursor_pointer()
        .hover(|style| style.bg(tokens.raised))
        .when(focused, |element| element.bg(tokens.raised))
}
