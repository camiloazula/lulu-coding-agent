//! Where a menu from the tray hangs: the side of its fact it opens on, the
//! point its corner sits on, the room its list has there, and the sheet it
//! is drawn on.

use gpui_kit::component::v_flex;
use gpui_kit::{point, px, BoxShadow, InteractiveElement as _, Styled as _, Window};

use super::super::{add_menu, OpenPopover, TrayFact};
use super::{MARGIN, MENU_GAP, MENU_INSET, MENU_LIST_HEIGHT};
use crate::popover_rows::PopoverSheet;
use crate::theme::{space, TextRole, Tokens, Type as _};
use crate::views::SessionView;

/// Which side of what it hangs from a menu opens on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::views) enum Side {
    /// Over it, rising: the tray's menus, with the conversation above.
    Above,
    /// Under it, dropping.
    Below,
}

impl Side {
    /// The side of the room there is to open on: above when what is wanted
    /// fits there or there is no less room than below, else below. `above` and
    /// `below` are the room each side leaves, `wanted` what the menu is tall
    /// when whole.
    pub(in crate::views) fn of(above: f32, below: f32, wanted: f32) -> Self {
        if above >= wanted || above >= below {
            Self::Above
        } else {
            Self::Below
        }
    }

    /// `above`'s anchor, the corner of a menu that sits on its point, turned
    /// to the corner a menu dropping from it sits on.
    pub(in crate::views) fn anchor(self, above: gpui_kit::Anchor) -> gpui_kit::Anchor {
        match (self, above) {
            (Self::Above, anchor) => anchor,
            (Self::Below, gpui_kit::Anchor::BottomLeft) => gpui_kit::Anchor::TopLeft,
            (Self::Below, gpui_kit::Anchor::BottomRight) => gpui_kit::Anchor::TopRight,
            (Self::Below, anchor) => anchor,
        }
    }
}

/// Where a menu hangs: the point its corner sits on, the side of it it
/// opens on, and how tall its list may be there before it scrolls.
pub(super) struct Hang {
    pub(super) at: gpui_kit::Point<gpui_kit::Pixels>,
    pub(super) side: Side,
    pub(super) room: f32,
}

/// The height the menu's rows come to when whole, to the cap: a list whose
/// length is not known yet (the model list, still loading) is taken as tall as
/// it gets, so the menu does not change sides as it fills.
fn natural_height(sheet: &PopoverSheet, tokens: &Tokens) -> f32 {
    if sheet.filterable() {
        return MENU_LIST_HEIGHT;
    }
    let rows = sheet.visible();
    let headed = rows.iter().all(|row| row.group.is_some());
    let row = space::row(tokens.size) + 1.;
    let mut total = 0.;
    let mut group = None;
    for one in &rows {
        if one.group.as_deref() != group {
            group = one.group.as_deref();
            if total > 0. {
                total += 10.;
            }
            if headed && group.is_some() {
                total += 22.;
            }
        }
        total += row;
    }
    total.min(MENU_LIST_HEIGHT)
}

/// Where `open`'s menu hangs, from its fact, its left edge on the fact's; with
/// none drawn, over the tray's left. The Add menu's `+` is inside the
/// composer's box, so the menu stands over (or under) the box, not the `+`,
/// and never covers its edge. It opens above unless that would cut it and
/// there is more room below: the composer is not always at the bottom of the
/// window (`app.md` §9.16).
pub(super) fn hang(
    session_view: &SessionView,
    open: &OpenPopover,
    fact: Option<&'static str>,
    window: &Window,
    tokens: &Tokens,
) -> Hang {
    let drawn = session_view.composer.fact_bounds.borrow();
    let over = match open.which {
        TrayFact::Add => drawn.get(add_menu::COMPOSER_BOX).copied(),
        _ => None,
    };
    let found = fact.and_then(|fact| drawn.get(fact).copied());
    drop(drawn);
    let height = window.viewport_size().height.as_f32();
    let (left, top, bottom) = if let Some(bounds) = found {
        let edge = over.unwrap_or(bounds);
        (bounds.left(), edge.top().as_f32(), edge.bottom().as_f32())
    } else {
        let top = height - MARGIN - 40.;
        (px(MARGIN), top + MENU_GAP, top + MENU_GAP)
    };
    // The list scrolls where the window is shorter than it: the search field
    // and the menu's padding come off the room.
    let search = if open.sheet.filterable() {
        space::row(tokens.size) + 10.
    } else {
        0.
    };
    let above = top - MENU_GAP - MARGIN - search - 10.;
    let below = height - bottom - MENU_GAP - MARGIN - search - 10.;
    let side = Side::of(above, below, natural_height(&open.sheet, tokens));
    let (y, room) = match side {
        Side::Above => (top - MENU_GAP, above),
        Side::Below => (bottom + MENU_GAP, below),
    };
    Hang {
        at: point(left, px(y)),
        side,
        room: room.max(space::row(tokens.size)),
    }
}

/// A menu's sheet: `surface`, a `line` border, 8 px radius and a shadow, the
/// keyboard's key context; it occludes what is under it.
pub(super) fn panel(
    id: &'static str,
    width: f32,
    tokens: &Tokens,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    v_flex()
        .id(id)
        .key_context("Popover")
        .w(px(width))
        .p(px(MENU_INSET - 1.))
        .rounded(px(8.))
        .border_1()
        .border_color(tokens.line)
        .bg(tokens.surface)
        .shadow(vec![BoxShadow {
            color: tokens.shadow,
            offset: point(px(0.), px(10.)),
            blur_radius: px(30.),
            spread_radius: px(0.),
            inset: false,
        }])
        .occlude()
        .slot(TextRole::Ui, tokens)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_menu_opens_above_unless_that_cuts_it_and_there_is_more_room_below() {
        // Room for it above: above, whatever is below.
        assert_eq!(Side::of(400., 600., 300.), Side::Above);
        // Cut above, more room below: below.
        assert_eq!(Side::of(150., 400., 300.), Side::Below);
        // Cut on both sides: where there is more room (it scrolls there).
        assert_eq!(Side::of(150., 100., 300.), Side::Above);
        assert_eq!(Side::of(100., 150., 300.), Side::Below);
        // The tray at the bottom of a window: nothing below, always above.
        assert_eq!(Side::of(80., 0., 300.), Side::Above);
    }

    #[test]
    fn a_menu_dropping_sits_on_its_point_by_its_top_corner() {
        use gpui_kit::Anchor;
        assert_eq!(Side::Above.anchor(Anchor::BottomLeft), Anchor::BottomLeft);
        assert_eq!(Side::Below.anchor(Anchor::BottomLeft), Anchor::TopLeft);
        assert_eq!(Side::Below.anchor(Anchor::BottomRight), Anchor::TopRight);
    }
}
