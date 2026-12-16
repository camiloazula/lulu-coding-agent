//! Lulu's mark (`app.md` §4): the round neuron with two eyes, drawn in the
//! window as the app icon draws it. GPUI paints an SVG as a one-colour mask
//! tinted by the text colour, so the mark is three stacked layers in one box,
//! each its own small drawing in `assets/brand/` (the outline, the body laid
//! over it and the eyes), each tinted by a colour of [`BrandColours`]. All three share
//! one tight view box, so the box is the mark's ink and its height follows its
//! width ([`height`]). The colours are the theme's (`theme::brand_colours`): the
//! mark stays orange whatever accent the person picks. The running line's
//! critter, which moves, is `crate::scene`, drawn by `views::live_mark`.

use gpui_kit::component::v_flex;
use gpui_kit::{
    div, px, svg, InteractiveElement as _, IntoElement, ParentElement as _, Styled as _,
    TestSupportExt as _,
};

use crate::assets::{MARK_BODY, MARK_EYES, MARK_OUTLINE};
use crate::theme::brand_colours::{self, BrandColours};

/// The mark's shape: its view box is 560 by 440.
const ASPECT: f32 = 440. / 560.;

/// How wide the mark's box is, in the app icon, as a share of the icon's
/// tile: the box is the view box's 560 units, a tile is 824 (the ink itself
/// runs 557 of them).
const ICON_SHARE: f32 = 560. / 824.;

/// The mark's height at `width`.
#[must_use]
pub(super) fn height(width: f32) -> f32 {
    width * ASPECT
}

/// The mark, `width` px wide, in `colours`: one box of the mark's own shape
/// that holds a layer for each colour it has. Not interactive, and takes no
/// press.
pub(super) fn mark(id: &'static str, width: f32, colours: BrandColours) -> impl IntoElement {
    let layer = |path: &'static str, colour| {
        svg()
            .path(path)
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .text_color(colour)
    };
    div()
        .id(id)
        .test_support()
        .relative()
        .flex_none()
        .w(px(width))
        .h(px(height(width)))
        .child(layer(MARK_OUTLINE, colours.outline))
        .child(layer(MARK_BODY, colours.body))
        .child(layer(MARK_EYES, colours.eyes))
}

/// The app icon as About shows it, `size` px square: the icon's tile, rounded
/// as the icon's is (184 of 824), with the outlined mark in the middle, in
/// the dark set's colours whichever set the window is in.
pub(super) fn icon(id: &'static str, size: f32) -> impl IntoElement {
    v_flex()
        .id(id)
        .test_support()
        .size(px(size))
        .flex_none()
        .items_center()
        .justify_center()
        .rounded(px(size * 184. / 824.))
        .bg(brand_colours::tile())
        .child(mark("mark-icon", size * ICON_SHARE, BrandColours::icon()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_box_has_the_aspect_of_the_view_box() {
        assert!((height(56.) - 44.).abs() < 1e-4);
        assert!((height(16.) - 12.571_428).abs() < 1e-3);
    }

    #[test]
    fn the_icons_mark_box_holds_the_ink_the_app_icon_draws() {
        // The icon draws the view box's 560 units at 1:1 on a tile 824 wide, the
        // limbs' ink (233.5 to 790.5) inside it.
        assert!(((790.5 - 233.5) / 824. - ICON_SHARE).abs() < 0.01);
    }
}
