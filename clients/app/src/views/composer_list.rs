//! The list over the composer's top edge (`app.md` §9.13, §9.14): what the
//! `/` list and the `@` list are drawn in. The text keeps the keyboard and is
//! the filter, so the list has no field of its own: 6 px above the composer,
//! as wide as it up to 560 px, 320 px tall at most (less in a short window, 8 px from its top) before it
//! scrolls, the
//! focused row in `raised`.

use std::cell::Cell;

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    anchored, deferred, point, px, AnyElement, InteractiveElement as _, IntoElement, ParentElement,
    ScrollHandle, SharedString, StatefulInteractiveElement, Styled as _, TestSupportExt as _,
};

use super::popover::drop_shadow;
use super::{add_menu, Workspace};
use crate::theme::{Slot, Tokens, Type as _};

/// The gap between the list and the composer's top edge.
const GAP: f32 = 6.;
/// The list's widest.
const WIDTH: f32 = 560.;
/// The most the list shows before it scrolls.
const LIST_HEIGHT: f32 = 320.;
/// The room the list keeps from the window's top.
const MARGIN: f32 = 8.;

/// Where a list is scrolled.
#[derive(Default)]
pub(super) struct Scroll {
    handle: ScrollHandle,
    /// The row the list was last scrolled to, so a wheel scroll is not pulled
    /// back to the focus on the next frame.
    scrolled_to: Cell<Option<usize>>,
}

/// The list `id` over the composer, holding `rows`, scrolled to `focus`
/// when it moved; none before the composer was drawn.
pub(super) fn over_composer(
    ws: &Workspace,
    id: &'static str,
    scroll: &Scroll,
    focus: usize,
    rows: Vec<AnyElement>,
    t: &Tokens,
) -> Option<AnyElement> {
    let composer = ws
        .composer
        .fact_bounds
        .borrow()
        .get(add_menu::COMPOSER_BOX)
        .copied()?;
    if scroll.scrolled_to.get() != Some(focus) {
        scroll.scrolled_to.set(Some(focus));
        scroll.handle.scroll_to_item(focus);
    }
    let width = composer.size.width.as_f32().min(WIDTH);
    // A short window leaves less room above the composer: the list gives way
    // and scrolls.
    let tallest = LIST_HEIGHT
        .min(composer.top().as_f32() - GAP - MARGIN)
        .max(0.);
    let panel = v_flex()
        .id(id)
        .test_support()
        .w(px(width))
        .max_h(px(tallest))
        .py(px(4.))
        .overflow_y_scroll()
        .track_scroll(&scroll.handle)
        .bg(t.surface)
        .border_1()
        .border_color(t.line)
        .rounded(px(10.))
        .shadow(drop_shadow(t))
        .occlude()
        .slot(Slot::Ui, t)
        .children(rows);
    Some(
        deferred(
            anchored()
                .position(point(composer.left(), composer.top() - px(GAP)))
                .anchor(gpui_kit::Anchor::BottomLeft)
                .child(panel),
        )
        .with_priority(1)
        .into_any_element(),
    )
}

/// A row of a list, `id`: inset, rounded, `raised` when focused or hovered.
pub(super) fn row(
    id: SharedString,
    focused: bool,
    t: &Tokens,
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
        .hover(|style| style.bg(t.raised))
        .when(focused, |el| el.bg(t.raised))
}
