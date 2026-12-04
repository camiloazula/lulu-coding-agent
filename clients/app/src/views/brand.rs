//! Lulu's mark (`app.md` §4): the round neuron with two eyes, drawn in the
//! window as the app icon draws it. GPUI paints an SVG as a one-colour mask
//! tinted by the text colour, so the mark is three stacked layers in one box,
//! each its own small drawing in `assets/brand/` (the outline, the body laid
//! over it and the eyes), each tinted by a colour of [`Mark`]. All three share
//! one tight view box, so the box is the mark's ink and its height follows its
//! width ([`height`]). The colours are the theme's (`theme::brand`): the
//! mark stays orange whatever accent the person picks.

use gpui_kit::component::v_flex;
use gpui_kit::{
    div, px, svg, InteractiveElement as _, IntoElement, ParentElement as _, Styled as _,
    TestSupportExt as _,
};

use crate::assets::{MARK_BODY, MARK_EYES, MARK_EYES_CLOSED, MARK_OUTLINE};
use crate::theme::brand::{self, Mark};

/// The mark's shape: its view box is 560 by 440.
const ASPECT: f32 = 440. / 560.;

/// How wide the mark's box is, in the app icon, as a share of the icon's
/// tile: the box is the view box's 560 units, a tile is 824 (the ink itself
/// runs 557 of them).
const ICON_SHARE: f32 = 560. / 824.;

/// The view box's width, in the units the eyes' look is stated in.
const VIEW_WIDTH: f32 = 560.;

/// How far the eyes look to either side, in view box units.
const LOOK: f32 = 34.;

/// Ticks in one round of the eyes looking around: left, back, right, back and
/// a blink, on the window's tick (80 ms), about two seconds.
pub(super) const ROUND: u32 = 24;

/// Where the mark's eyes are: moved sideways by `shift` view box units
/// (negative is left), open or closed.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Eyes {
    pub shift: f32,
    pub open: bool,
}

impl Eyes {
    /// Open and in the middle: the mark at rest.
    pub(super) const CENTRED: Self = Self {
        shift: 0.,
        open: true,
    };
}

/// The eyes on `tick` of the window's clock, `calm` where the mark stands
/// still (a held clock, or less motion asked for): in a round of [`ROUND`]
/// ticks, `s` being the tick in it, centred on 0 to 2, left on 3 to 8,
/// centred on 9 and 10, right on 11 to 16 and centred on 17 to 23, with a
/// blink, the eyes closed, on 21 and 22.
#[must_use]
pub(super) const fn eyes_at(tick: u32, calm: bool) -> Eyes {
    if calm {
        return Eyes::CENTRED;
    }
    let s = tick % ROUND;
    Eyes {
        shift: match s {
            3..=8 => -LOOK,
            11..=16 => LOOK,
            _ => 0.,
        },
        open: !matches!(s, 21 | 22),
    }
}

/// The mark's height at `width`.
#[must_use]
pub(super) fn height(width: f32) -> f32 {
    width * ASPECT
}

/// The mark, `width` px wide, in `colours`: one box of the mark's own shape
/// that holds a layer for each colour it has. Not interactive, and takes no
/// press.
pub(super) fn mark(id: &'static str, width: f32, colours: Mark) -> impl IntoElement {
    looking(id, width, colours, Eyes::CENTRED, 1.)
}

/// `length` px made a whole number of device pixels on a display that draws
/// `scale` of them to a px: GPUI snaps each svg layer to a device pixel of its
/// own, so a shift of a px and a bit would come out one device pixel one way
/// and two the other.
#[must_use]
fn snapped(length: f32, scale: f32) -> f32 {
    (length * scale).round() / scale
}

/// [`mark`] with its eyes at `eyes`: the eyes' layer, in a box of its own
/// (`(id, 1)`), is moved by the shift's share of the mark's width, in whole
/// device pixels at `scale`, or drawn closed.
pub(super) fn looking(
    id: &'static str,
    width: f32,
    colours: Mark,
    eyes: Eyes,
    scale: f32,
) -> impl IntoElement {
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
        .children(colours.outline.map(|colour| layer(MARK_OUTLINE, colour)))
        .child(layer(MARK_BODY, colours.body))
        .child(
            div()
                .id((id, 1_usize))
                .test_support()
                .absolute()
                .top_0()
                .left(px(snapped(eyes.shift / VIEW_WIDTH * width, scale)))
                .size_full()
                .child(
                    svg()
                        .path(if eyes.open {
                            MARK_EYES
                        } else {
                            MARK_EYES_CLOSED
                        })
                        .size_full()
                        .text_color(colours.eyes),
                ),
        )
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
        .bg(brand::tile())
        .child(mark("mark-icon", size * ICON_SHARE, Mark::icon()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_box_has_the_aspect_of_the_view_box() {
        assert!((height(56.) - 44.).abs() < 1e-4);
        assert!((height(16.) - 12.571_428).abs() < 1e-3);
    }

    /// The eyes of each tick of one round, as (shift, open).
    fn round() -> Vec<(i32, bool)> {
        (0..ROUND)
            .map(|tick| {
                let eyes = eyes_at(tick, false);
                (eyes.shift as i32, eyes.open)
            })
            .collect()
    }

    #[test]
    fn the_eyes_look_left_then_right_and_come_back_to_the_middle() {
        let round = round();
        for (tick, (shift, _)) in round.iter().enumerate() {
            let want = match tick {
                3..=8 => -34,
                11..=16 => 34,
                _ => 0,
            };
            assert_eq!(*shift, want, "tick {tick}");
        }
    }

    #[test]
    fn the_eyes_blink_on_ticks_21_and_22_in_the_middle() {
        let round = round();
        for (tick, (shift, open)) in round.iter().enumerate() {
            assert_eq!(*open, !(tick == 21 || tick == 22), "tick {tick}");
            if !open {
                assert_eq!(*shift, 0, "tick {tick}: blinks are in the middle");
            }
        }
    }

    #[test]
    fn the_shift_is_a_whole_number_of_device_pixels_the_same_both_ways() {
        let shift = LOOK / VIEW_WIDTH * 18.;
        for scale in [1., 2., 3.] {
            let (left, right) = (snapped(-shift, scale), snapped(shift, scale));
            assert!((left + right).abs() < 1e-6, "{scale}: {left} {right}");
            assert!(
                (left * scale - (left * scale).round()).abs() < 1e-5,
                "{scale}: {left}"
            );
        }
        assert!(
            (snapped(shift, 2.) - 1.).abs() < 1e-6,
            "1.09 px is 2 of 2x's"
        );
        assert!((snapped(shift, 1.) - 1.).abs() < 1e-6);
    }

    #[test]
    fn a_calm_mark_stands_still_with_its_eyes_open_in_the_middle() {
        for tick in 0..2 * ROUND {
            assert_eq!(eyes_at(tick, true), Eyes::CENTRED, "tick {tick}");
        }
    }

    #[test]
    fn the_icons_mark_box_holds_the_ink_the_app_icon_draws() {
        // The icon draws the view box's 560 units at 1:1 on a tile 824 wide, the
        // limbs' ink (233.5 to 790.5) inside it.
        assert!(((790.5 - 233.5) / 824. - ICON_SHARE).abs() < 0.01);
    }
}
