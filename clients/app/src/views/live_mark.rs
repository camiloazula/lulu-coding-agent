//! The critter on the running line (`app.md` §4, §5): [`crate::scene`]'s
//! scene for the phase the turn is in, painted over the line's mark slot.
//!
//! Like the running line it is kept small: a view of its own, mounted cached
//! in the shell over the session in front, and the one place the session
//! never draws. The session lays out the slot the mark lives in (a box of
//! the scene's size at the left of the line, which it reports through
//! [`Workspace::live_slot`] as it is laid out) and this view paints the
//! critter into it, so that a frame of the critter draws this view and the
//! shell around it and never the session: GPUI draws a view's ancestors with
//! it, and the session is not an ancestor of this one. It asks for the next
//! frame only while the session in front runs a turn in the active window, on
//! a clock that moves, with no less motion asked for ([`moves`]); a held
//! clock, a window behind another and less motion show the scene's still
//! frame and ask for none.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{FillOptions, FillRule, PathBuilder, PathStyle};
use gpui_kit::{
    canvas, div, point, px, size, Bounds, ContentMask, Context, Entity, InteractiveElement as _,
    IntoElement, ParentElement as _, Pixels, Render, Styled as _, Subscription,
    TestSupportExt as _, WeakEntity, Window,
};

use super::run_line::moves;
use super::Workspace;
use crate::scene::{self, Pose, Scene, STAGE};
use crate::theme::brand::Cast;
use crate::theme::tokens;

/// What was drawn last: the pose, and whether it moves.
#[derive(Debug, Clone, PartialEq)]
pub struct Shown {
    pub pose: Pose,
    /// The pose is one of a moving scene: frames are being asked for.
    pub moving: bool,
}

/// The view: the window's, over whichever session is in front.
pub struct LiveMark {
    /// The session in front, which the view follows ([`Self::follow`]): held
    /// weakly, so a session closed is never kept by it.
    front: Option<WeakEntity<Workspace>>,
    /// What draws the view again when the session in front changes.
    watch: Option<Subscription>,
    /// How many times the view was drawn.
    renders: u64,
    /// What it drew last.
    shown: Option<Shown>,
}

impl LiveMark {
    /// A view over no session yet.
    pub const fn new() -> Self {
        Self {
            front: None,
            watch: None,
            renders: 0,
            shown: None,
        }
    }

    /// Follow `front`, the session now in front: the view is drawn again each
    /// time it changes.
    pub fn follow(&mut self, front: Option<Entity<Workspace>>, cx: &mut Context<Self>) {
        if self.front.as_ref().map(|ws| ws.entity_id()) == front.as_ref().map(Entity::entity_id) {
            return;
        }
        self.watch = front
            .as_ref()
            .map(|ws| cx.observe(ws, |_, _, cx| cx.notify()));
        self.front = front.as_ref().map(Entity::downgrade);
        self.shown = None;
        cx.notify();
    }

    /// How many times the view has been drawn.
    #[must_use]
    pub const fn renders(&self) -> u64 {
        self.renders
    }

    /// What it drew last, `None` while no turn runs in the session in front.
    #[must_use]
    pub const fn shown(&self) -> Option<&Shown> {
        self.shown.as_ref()
    }
}

impl Default for LiveMark {
    fn default() -> Self {
        Self::new()
    }
}

impl Render for LiveMark {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.renders += 1;
        let layer = div().id("live-mark-layer").test_support().size_full();
        let Some(front) = self.front.as_ref().and_then(WeakEntity::upgrade) else {
            self.shown = None;
            return layer;
        };
        let (scene, ms, slot, moving) = {
            let ws = front.read(cx);
            let running = ws.conversation.running() && ws.conversation.question.is_none();
            (
                running.then(|| Scene::of(&ws.conversation.live().phase)),
                ws.conversation.phase_ms(),
                ws.live_slot(),
                moves(
                    ws.signal(),
                    ws.is_looking(),
                    ws.is_clock_still(),
                    cx.reduce_motion(),
                ),
            )
        };
        let Some(scene) = scene else {
            self.shown = None;
            return layer;
        };
        if moving {
            // The next frame draws this view again, and only this view of the
            // session's: it is mounted cached beside the session.
            window.request_animation_frame();
        }
        let pose = scene::pose(scene, moving.then_some(ms));
        let cast = Cast::on(tokens(cx));
        self.shown = Some(Shown {
            pose: pose.clone(),
            moving,
        });
        layer.child(
            canvas(
                |_, _, _| {},
                move |_, (), window, _| paint(window, &slot, &pose, &cast),
            )
            .size_full(),
        )
    }
}

/// `length` px made a whole number of device pixels on a display that draws
/// `scale` of them to a px, so that the critter does not shimmer as the
/// stage's corner falls between two device pixels.
fn snapped(length: f32, scale: f32) -> f32 {
    (length * scale).round() / scale
}

/// `pose` in the slot the session reported, if it did: each layer's polygons,
/// moved by its place, filled together in its colour and opacity, clipped to
/// the stage so that a carton dropped from above comes in at its top.
fn paint(window: &mut Window, slot: &Rc<Cell<Option<Bounds<Pixels>>>>, pose: &Pose, cast: &Cast) {
    let Some(slot) = slot.get() else {
        return;
    };
    let scale = window.scale_factor();
    let origin = point(
        px(snapped(slot.origin.x.as_f32(), scale)),
        px(snapped(slot.origin.y.as_f32(), scale)),
    );
    let per_unit = scene::px_per_unit();
    let (width, height) = scene::stage_px();
    let stage = Bounds::new(origin, size(px(width), px(height)));
    let at = |p: [f32; 2]| {
        point(
            origin.x + px((p[0] - STAGE[0]) * per_unit),
            origin.y + px((p[1] - STAGE[1]) * per_unit),
        )
    };
    window.with_content_mask(Some(ContentMask { bounds: stage }), |window| {
        for layer in &pose.layers {
            let mut path = PathBuilder::fill().with_style(PathStyle::Fill(
                FillOptions::default().with_fill_rule(FillRule::NonZero),
            ));
            for poly in layer.shapes.iter().flat_map(scene::Shape::polygons) {
                let mut corners = poly.iter().map(|&p| at(layer.at.apply(p)));
                let Some(first) = corners.next() else {
                    continue;
                };
                path.move_to(first);
                for corner in corners {
                    path.line_to(corner);
                }
                path.close();
            }
            if let Ok(path) = path.build() {
                window.paint_path(path, cast.paint(layer.paint, layer.opacity));
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_stage_corner_snaps_to_whole_device_pixels() {
        assert!((snapped(10.3, 2.) - 10.5).abs() < 1e-6);
        assert!((snapped(10.2, 2.) - 10.).abs() < 1e-6);
        assert!((snapped(10.3, 1.) - 10.).abs() < 1e-6);
    }
}
