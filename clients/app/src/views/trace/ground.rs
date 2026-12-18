//! What the Trace plane paints rather than lays out (`app.md` §16): the
//! ground's dot grid, which moves with the plane so a drag is felt, the
//! edges as curves from an out port to an in port, and the ports over the
//! cards. Nothing here moves on a frame of its own: the dash on the edge
//! into a running node steps with the window's 80 ms tick.

use std::cell::Cell;
use std::rc::Rc;

use agent::turn::trace::{NodeId, TraceTurn};
use gpui_kit::{
    canvas, point, px, quad, size, BorderStyle, Bounds, IntoElement, PathBuilder, Pixels,
    Styled as _, Window,
};

use super::geometry::{self, Pan, Plane, Pt, TraceMetrics, VisibleNodes};
use crate::icons::TraceNodeKind;
use crate::theme::Tokens;

/// A dot of the ground, across.
const DOT: f32 = 2.;
/// An edge's stroke.
const STROKE: f32 = 1.;
/// The dash of the edge into a running node: drawn, then left out.
const DASH: (f32, f32) = (4., 4.);
/// How far the dash moves at each tick of the window.
const DASH_STEP: f32 = 2.;
/// The points an edge is drawn through when it is dashed.
const SAMPLES: usize = 24;

/// What the ground is painted from, taken once per frame.
pub(super) struct Ground {
    pub plane: Rc<Plane>,
    /// What of it meets the view: only those edges are painted.
    pub shown: Rc<VisibleNodes>,
    pub tokens: Tokens,
    pub metrics: TraceMetrics,
    pub pan: Pan,
    pub tick: u32,
    pub chosen: Option<NodeId>,
}

/// A point of the plane on the window, in a plane drawn in `bounds` at
/// `pan`: the spine is the bounds' middle across.
fn on_window(at: Pt, bounds: Bounds<Pixels>, pan: Pan) -> gpui_kit::Point<Pixels> {
    point(
        bounds.origin.x + bounds.size.width / 2. + px(at.x + pan.x),
        bounds.origin.y + px(at.y + pan.y),
    )
}

/// How an edge is drawn, quietest first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum EdgeLook {
    /// At rest, in the edges' quiet colour.
    Quiet,
    /// Touching the node chosen: brighter.
    Bright,
    /// Into a node that runs: dashed in `accent`, the dash moving.
    Live,
}

/// How `edge` is drawn with `chosen` chosen.
fn look_of(edge: &geometry::EdgePlace, chosen: Option<NodeId>) -> EdgeLook {
    if edge.live {
        EdgeLook::Live
    } else if chosen.is_some_and(|id| edge.from == id || edge.to == id) {
        EdgeLook::Bright
    } else {
        EdgeLook::Quiet
    }
}

/// The ground and the edges, under everything, and the measure of the
/// plane: when its size is not the one `seen` holds, it is kept there and a
/// frame is asked for, in which the plane follows and stays in view at it.
/// Where it is in the window is kept in `origin`, for a pointer's place.
pub(super) fn paint(
    ground: Ground,
    seen: Rc<Cell<Option<geometry::Viewport>>>,
    origin: Rc<Cell<(f32, f32)>>,
) -> impl IntoElement {
    canvas(
        move |bounds, window, _| {
            origin.set((bounds.origin.x.as_f32(), bounds.origin.y.as_f32()));
            let size = geometry::Viewport {
                width: bounds.size.width.as_f32(),
                height: bounds.size.height.as_f32(),
            };
            // One frame asked for a size that changed, and only then: the
            // next frame measures the same size and asks for none, so this
            // never asks again by itself (on a held clock no more than on
            // the wall clock). GPUI tells an element its size only as it is
            // drawn, so the plane, placed before it is measured, is placed
            // again in that one frame.
            if seen.get() != Some(size) {
                seen.set(Some(size));
                window.request_animation_frame();
            }
        },
        move |bounds, (), window, _| {
            dots(&ground, bounds, window);
            edges(&ground, bounds, window);
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

/// The dot grid in `line`, every [`TraceMetrics::dot_pitch`], moved with the
/// plane.
fn dots(ground: &Ground, bounds: Bounds<Pixels>, window: &mut Window) {
    let pitch = ground.metrics.dot_pitch;
    let (width, height) = (bounds.size.width.as_f32(), bounds.size.height.as_f32());
    let first_x = (width / 2. + ground.pan.x).rem_euclid(pitch);
    let first_y = ground.pan.y.rem_euclid(pitch);
    let mut y = first_y;
    while y < height {
        let mut x = first_x;
        while x < width {
            let at = Bounds {
                origin: point(
                    bounds.origin.x + px(x - DOT / 2.),
                    bounds.origin.y + px(y - DOT / 2.),
                ),
                size: size(px(DOT), px(DOT)),
            };
            window.paint_quad(gpui_kit::fill(at, ground.tokens.line).corner_radii(px(DOT / 2.)));
            x += pitch;
        }
        y += pitch;
    }
}

/// The edges: a cubic from the out port down to the in port, upright at
/// both ends, 1 px in the edges' quiet colour; brighter where it touches the
/// node chosen, and dashed in `accent` into a node that runs, the dash moved
/// on with each tick.
fn edges(ground: &Ground, bounds: Bounds<Pixels>, window: &mut Window) {
    let tokens = &ground.tokens;
    // The quiet ones first, so a bright or a live one is never under them.
    let mut order: Vec<&geometry::EdgePlace> = ground
        .shown
        .edges
        .iter()
        .map(|at| &ground.plane.edges[*at])
        .collect();
    order.sort_by_key(|edge| look_of(edge, ground.chosen));
    for edge in order {
        let start = on_window(edge.start, bounds, ground.pan);
        let end = on_window(edge.end, bounds, ground.pan);
        if edge.live {
            let points: Vec<Pt> = geometry::along(edge.start, edge.end, SAMPLES)
                .into_iter()
                .map(|at| {
                    let on = on_window(at, bounds, ground.pan);
                    Pt {
                        x: on.x.as_f32(),
                        y: on.y.as_f32(),
                    }
                })
                .collect();
            let period = (DASH.0 + DASH.1) / DASH_STEP;
            let offset = (ground.tick as f32 % period) * DASH_STEP;
            let mut path = PathBuilder::stroke(px(STROKE));
            for dash in geometry::dashes(&points, DASH.0, DASH.1, offset) {
                let dash: Vec<_> = dash.iter().map(|at| point(px(at.x), px(at.y))).collect();
                path.add_polygon(&dash, false);
            }
            if let Ok(path) = path.build() {
                window.paint_path(path, tokens.accent);
            }
            continue;
        }
        let (first_control, second_control) = geometry::controls(edge.start, edge.end);
        let mut path = PathBuilder::stroke(px(STROKE));
        path.move_to(start);
        path.cubic_bezier_to(
            end,
            on_window(first_control, bounds, ground.pan),
            on_window(second_control, bounds, ground.pan),
        );
        if let Ok(path) = path.build() {
            let colour = match look_of(edge, ground.chosen) {
                EdgeLook::Bright => tokens.muted,
                _ => tokens.trace_edge(),
            };
            window.paint_path(path, colour);
        }
    }
}

/// What the ports are drawn over: the plane as laid out, what of it is
/// shown, the turns read, and the node chosen.
pub(super) struct PortsOf {
    pub(super) plane: Rc<Plane>,
    pub(super) shown: Rc<VisibleNodes>,
    pub(super) turns: Vec<Rc<TraceTurn>>,
    pub(super) chosen: Option<NodeId>,
}

/// The ports over the cards: a 6 px ring on the top edge where an edge comes
/// in and on the bottom edge where one leaves, in the edges' colour on the
/// window's ground; filled with its kind's colour on the node chosen.
pub(super) fn ports(
    of: PortsOf,
    tokens: &Tokens,
    metrics: TraceMetrics,
    pan: Pan,
) -> impl IntoElement {
    let PortsOf {
        plane,
        shown,
        turns,
        chosen,
    } = of;
    let tokens = *tokens;
    canvas(
        |_, _, _| {},
        move |bounds, (), window, _| {
            let radius = metrics.port / 2.;
            for placed in shown.nodes.iter().map(|at| &plane.nodes[*at]) {
                let node = &turns[placed.turn].nodes[placed.node];
                let (fill, rim) = if chosen == Some(placed.id) {
                    let paint = TraceNodeKind::of(&node.kind).paint(&tokens);
                    (paint, paint)
                } else {
                    (tokens.bg, tokens.trace_edge())
                };
                let ends = [
                    (placed.has_in, placed.rect.in_port()),
                    (placed.has_out, placed.rect.out_port()),
                ];
                for (_, at) in ends.into_iter().filter(|(drawn, _)| *drawn) {
                    let centre = on_window(at, bounds, pan);
                    let ring = Bounds {
                        origin: point(centre.x - px(radius), centre.y - px(radius)),
                        size: size(px(metrics.port), px(metrics.port)),
                    };
                    window.paint_quad(quad(
                        ring,
                        px(radius),
                        fill,
                        px(1.),
                        rim,
                        BorderStyle::Solid,
                    ));
                }
            }
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edge(from: u64, to: u64, live: bool) -> geometry::EdgePlace {
        geometry::EdgePlace {
            turn: 0,
            from: NodeId(from),
            to: NodeId(to),
            start: Pt::default(),
            end: Pt::default(),
            live,
        }
    }

    /// The edges touching the node chosen are brighter than the rest, the
    /// edge into a running node is the live one whatever is chosen, and the
    /// bright and the live are drawn over the quiet.
    #[test]
    fn the_edges_touching_the_chosen_node_are_brighter() {
        let chosen = Some(NodeId(2));
        assert_eq!(look_of(&edge(1, 2, false), chosen), EdgeLook::Bright);
        assert_eq!(look_of(&edge(2, 3, false), chosen), EdgeLook::Bright);
        assert_eq!(look_of(&edge(3, 4, false), chosen), EdgeLook::Quiet);
        assert_eq!(look_of(&edge(1, 2, false), None), EdgeLook::Quiet);
        assert_eq!(look_of(&edge(3, 4, true), chosen), EdgeLook::Live);
        assert!(EdgeLook::Quiet < EdgeLook::Bright && EdgeLook::Bright < EdgeLook::Live);
    }
}
