//! The map of the Trace plane (`app.md` §16): a strip down the plane's right
//! edge, under the zoom control, every turn's frame a block scaled to its
//! height and the part of the plane on screen a rectangle over them. A press
//! or a drag in it pans the plane there. It draws blocks, never nodes, and is
//! drawn only when the session is taller than the view: it is a strip down
//! the plane, and a session only too wide for the view (the pane opened
//! beside it) does not call for one.

use std::rc::Rc;

use gpui_kit::{
    canvas, point, px, quad, size, BorderStyle, Bounds, InteractiveElement as _, IntoElement,
    MouseButton, ParentElement as _, Pixels, StatefulInteractiveElement as _, Styled as _,
    TestSupportExt as _, WeakEntity,
};

use super::geometry::{self, Metrics, Pan, Plane, Rect, View};
use crate::theme::{space, Tokens};
use crate::views::Workspace;

/// The room inside the map over its first block and under its last.
const PAD: f32 = space::S;
/// A block is never thinner than this, however short its turn.
const BLOCK_FLOOR: f32 = 2.;
/// Nor is the rectangle of what is on screen.
const VIEW_FLOOR: f32 = 6.;
/// The least height a map is drawn at: under it there is nothing to read.
const LEAST: f32 = 48.;

/// Where the map is in the view and how it scales the plane.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Map {
    /// The map in the view's own pixels (from the plane's top left).
    pub rect: Rect,
    /// The plane's top: the map's first block.
    top: f32,
    /// The map's pixels for one of the plane's.
    scale: f32,
}

impl Map {
    /// The map of `plane` in a view of `view`, under the zoom control at
    /// the right edge; `None` when the session is no taller than the view,
    /// or the view leaves it no room.
    #[must_use]
    pub fn of(plane: &Plane, m: &Metrics, view: View) -> Option<Self> {
        if plane.frames.is_empty() || geometry::fits_tall(plane, m, view) {
            return None;
        }
        let top = space::M + m.control_h + space::S;
        let rect = Rect {
            x: view.w - space::M - m.map_w,
            y: top,
            w: m.map_w,
            h: view.h - top - space::M,
        };
        if rect.h < LEAST || rect.x < 0. {
            return None;
        }
        let scale = (rect.h - 2. * PAD) / plane.bounds.h.max(1.);
        Some(Self {
            rect,
            top: plane.bounds.y,
            scale,
        })
    }

    /// Each frame's block, by its place in [`Plane::frames`], inside the
    /// map.
    #[must_use]
    pub fn blocks(&self, plane: &Plane) -> Vec<Rect> {
        let inset = space::S + space::XS;
        plane
            .frames
            .iter()
            .map(|frame| Rect {
                x: self.rect.x + inset,
                y: (self.rect.y + PAD + (frame.rect.y - self.top) * self.scale).round(),
                w: self.rect.w - 2. * inset,
                h: (frame.rect.h * self.scale).round().max(BLOCK_FLOOR),
            })
            .collect()
    }

    /// The part of the plane on screen at `pan`, as a rectangle of the map,
    /// inside it.
    #[must_use]
    pub fn view_box(&self, pan: Pan, view: View) -> Rect {
        let (least, most) = (self.rect.y + PAD / 2., self.rect.bottom() - PAD / 2.);
        let top = self.rect.y + PAD + (-pan.y - self.top) * self.scale;
        let bottom = top + view.h * self.scale;
        let (top, bottom) = (top.clamp(least, most), bottom.clamp(least, most));
        let (top, bottom) = if bottom - top < VIEW_FLOOR {
            let top = top.min(most - VIEW_FLOOR);
            (top, top + VIEW_FLOOR)
        } else {
            (top, bottom)
        };
        Rect {
            x: self.rect.x + space::XS,
            y: top.round(),
            w: self.rect.w - 2. * space::XS,
            h: (bottom - top).round(),
        }
    }

    /// Where a press `at_y` down the view, in the map, pans the plane: the
    /// part of the plane it points at in the middle of the view, across as
    /// it was.
    #[must_use]
    pub fn pan_at(&self, at_y: f32, pan: Pan, view: View) -> Pan {
        let y = self.top + (at_y - self.rect.y - PAD) / self.scale;
        Pan {
            x: pan.x,
            y: (view.h / 2. - y).round(),
        }
    }
}

/// What the map is drawn from, taken once per frame.
pub(super) struct Drawn {
    pub map: Map,
    pub plane: Rc<Plane>,
    pub pan: Pan,
    pub view: View,
    /// The turn marked: the one of the node chosen, or the turn chosen.
    pub marked: Option<usize>,
    pub t: Tokens,
}

/// The map: on `surface` in a `line` border, its blocks in `line` and the
/// marked one in `muted` (a turn that fills the map is never one block of
/// `accent`), the rectangle of what is on screen outlined in `muted`. A press in it pans the plane there, and holds it so a drag
/// goes on panning.
pub(super) fn render(drawn: Drawn, view: WeakEntity<Workspace>) -> impl IntoElement {
    let (rect, t) = (drawn.map.rect, drawn.t);
    gpui_kit::div()
        .id("trace-map")
        .test_support()
        .aria_label("Map")
        .absolute()
        .left(px(rect.x))
        .top(px(rect.y))
        .w(px(rect.w))
        .h(px(rect.h))
        .bg(t.surface)
        .border_1()
        .border_color(t.line)
        .rounded(px(8.))
        .cursor_pointer()
        // The cards under it neither hover nor take a press; the wheel still
        // reaches the plane.
        .block_mouse_except_scroll()
        .on_mouse_down(MouseButton::Left, {
            let view = view.clone();
            move |event, window, cx| {
                cx.stop_propagation();
                let y = event.position.y.as_f32();
                let _ = view.update(cx, |ws, cx| {
                    ws.press_trace_map(y);
                    ws.trace_takes_keys(window, cx);
                    cx.notify();
                });
            }
        })
        // A drag that began here goes on here: the plane under it hears no
        // move while the map covers it.
        .on_mouse_move({
            let view = view.clone();
            move |event, _, cx| {
                let _ = view.update(cx, |ws, cx| ws.trace_mouse_move(event, cx));
            }
        })
        .on_mouse_up(MouseButton::Left, move |_, _, cx| {
            let _ = view.update(cx, Workspace::trace_mouse_up);
        })
        .child(
            canvas(
                |_, _, _| {},
                move |bounds, (), window, _| paint(&drawn, bounds, window),
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full(),
        )
}

/// The blocks and the rectangle, from the map's own top left.
fn paint(drawn: &Drawn, bounds: Bounds<Pixels>, window: &mut gpui_kit::Window) {
    let t = &drawn.t;
    let (origin_x, origin_y) = (drawn.map.rect.x, drawn.map.rect.y);
    let at = |rect: Rect| Bounds {
        origin: point(
            bounds.origin.x + px(rect.x - origin_x),
            bounds.origin.y + px(rect.y - origin_y),
        ),
        size: size(px(rect.w), px(rect.h)),
    };
    for (turn, block) in drawn.map.blocks(&drawn.plane).into_iter().enumerate() {
        let colour = if drawn.marked == Some(drawn.plane.frames[turn].turn) {
            t.muted
        } else {
            t.line
        };
        window.paint_quad(gpui_kit::fill(at(block), colour).corner_radii(px(2.)));
    }
    let shown = drawn.map.view_box(drawn.pan, drawn.view);
    window.paint_quad(quad(
        at(shown),
        px(4.),
        t.clear(),
        px(1.),
        t.muted,
        BorderStyle::Solid,
    ));
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::theme::TextSize;
    use crate::views::trace::geometry::{FramePlace, Zoom};

    /// A plane of `turns` frames each `h` tall, `gap` apart.
    fn plane(turns: usize, h: f32, gap: f32) -> Plane {
        let frames: Vec<FramePlace> = (0..turns)
            .map(|at| {
                FramePlace::bare(
                    at,
                    Rect {
                        x: -150.,
                        y: at as f32 * (h + gap),
                        w: 300.,
                        h,
                    },
                )
            })
            .collect();
        let bounds = Rect {
            x: -150.,
            y: 0.,
            w: 300.,
            h: turns as f32 * (h + gap) - gap,
        };
        Plane {
            frames,
            bounds,
            ..Plane::default()
        }
    }

    fn m() -> Metrics {
        Metrics::at(Zoom::Near, TextSize::DEFAULT)
    }

    /// The map scales the whole session into its height: the first block at
    /// its top, the last at its foot, each as tall as its turn is.
    #[test]
    fn the_map_scales_the_session_to_its_height() {
        let (plane, view) = (plane(10, 500., 32.), View { w: 1_000., h: 700. });
        let map = Map::of(&plane, &m(), view).expect("a long session has a map");
        assert_eq!(map.rect.right(), view.w - space::M, "at the right edge");
        assert_eq!(
            map.rect.y,
            geometry::Safe::of(&m(), true).top,
            "under the one row of controls, where the safe part begins"
        );
        let blocks = map.blocks(&plane);
        assert_eq!(blocks.len(), 10);
        assert!((blocks[0].y - (map.rect.y + PAD)).abs() < 1.);
        assert!((blocks[9].bottom() - (map.rect.bottom() - PAD)).abs() < 1.5);
        let ratio = blocks[0].h / 500.;
        assert!((ratio - map.scale).abs() < 0.01);
        for pair in blocks.windows(2) {
            assert!(pair[0].bottom() <= pair[1].y, "in order, apart");
        }
    }

    /// A short turn among long ones keeps a block that can be seen.
    #[test]
    fn a_block_is_never_thinner_than_its_floor() {
        let mut plane = plane(200, 400., 32.);
        plane.frames[3].rect.h = 1.;
        let map = Map::of(&plane, &m(), View { w: 1_000., h: 600. }).unwrap();
        assert_eq!(map.blocks(&plane)[3].h, BLOCK_FLOOR);
    }

    /// The rectangle is where the view is: at the plane's top when the
    /// plane is at its top, and as tall as the view is on the map's scale.
    #[test]
    fn the_rectangle_is_where_the_view_is() {
        let (plane, view) = (plane(10, 500., 32.), View { w: 1_000., h: 700. });
        let map = Map::of(&plane, &m(), view).unwrap();
        let top = map.view_box(Pan { x: 0., y: 0. }, view);
        assert!((top.y - (map.rect.y + PAD)).abs() < 1.);
        assert!((top.h - view.h * map.scale).abs() < 1.);
        let down = map.view_box(Pan { x: 0., y: -2_000. }, view);
        assert!((down.y - (map.rect.y + PAD + 2_000. * map.scale)).abs() < 1.);
        // Past the foot it stays inside the map.
        let past = map.view_box(
            Pan {
                x: 0.,
                y: -100_000.,
            },
            view,
        );
        assert!(past.bottom() <= map.rect.bottom() && past.h >= VIEW_FLOOR);
    }

    /// A press in the map puts the part of the plane it points at in the
    /// middle of the view, and the rectangle then is under the press.
    #[test]
    fn a_press_in_the_map_pans_there() {
        let (plane, view) = (plane(10, 500., 32.), View { w: 1_000., h: 700. });
        let map = Map::of(&plane, &m(), view).unwrap();
        let at = map.rect.y + map.rect.h / 2.;
        let pan = map.pan_at(at, Pan { x: 30., y: 0. }, view);
        assert_eq!(pan.x, 30., "across as it was");
        let shown = map.view_box(pan, view);
        assert!(
            (shown.y + shown.h / 2. - at).abs() < 1.5,
            "{shown:?} around {at}"
        );
    }

    /// A session in view whole has no map.
    #[test]
    fn a_session_in_view_has_no_map() {
        let view = View { w: 1_000., h: 700. };
        assert!(Map::of(&plane(1, 300., 32.), &m(), view).is_none());
        assert!(Map::of(&Plane::default(), &m(), view).is_none());
        assert!(Map::of(&plane(3, 300., 32.), &m(), view).is_some());
    }
}
