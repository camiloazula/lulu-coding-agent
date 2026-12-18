//! The critter on the running line (`app.md` §4, §5): [`crate::scene`]'s
//! scene for the phase the turn is in, painted over the line's mark slot.
//!
//! Like the running line it is kept small: a view of its own, mounted cached
//! in the shell over the session in front, and the one place the session
//! never draws. The session lays out the slot the mark lives in (a box of
//! the scene's size at the left of the line, which it reports through
//! [`SessionView::live_slot`] as it is laid out) and this view paints the
//! critter into it, so that a frame of the critter draws this view and the
//! shell around it and never the session: GPUI draws a view's ancestors with
//! it, and the session is not an ancestor of this one. It asks for the next
//! frame only while the session in front runs a turn in the active window, on
//! a clock that moves, with no less motion asked for ([`moves`]); a held
//! clock, a window behind another and less motion show the scene's still
//! frame and ask for none.

use std::cell::Cell;

use gpui::{App, EntityId, FillOptions, FillRule, PathBuilder, PathStyle};
use gpui_kit::{
    canvas, div, point, px, size, Bounds, ContentMask, Context, Entity, InteractiveElement as _,
    IntoElement, ParentElement as _, Pixels, Render, Styled as _, Subscription,
    TestSupportExt as _, WeakEntity, Window,
};

use super::{moves, Motion};
use crate::scene::{self, Pose, Scene, STAGE};
use crate::theme::brand_colours::Cast;
use crate::theme::tokens;
use crate::views::SessionView;

/// Where the critter's box is in the window, shared by the session that lays
/// it out and the view that paints into it.
///
/// The session clears it as it is drawn again and sets it as the line is laid
/// out ([`Self::place`]); the view reads it as it paints ([`Self::get`]). A
/// view drawn from its cache repeats what it painted, so a session that is
/// drawn again for another reason (a view inside it was notified) and lays the
/// line out somewhere else would leave the critter where it was: `place`
/// notices that the box is not where the critter was last painted, and asks the
/// view to paint again.
#[derive(Debug, Default)]
pub struct MarkBox {
    /// Where the line's box is now, `None` while the line is not drawn.
    bounds: Cell<Option<Bounds<Pixels>>>,
    /// Where the view last painted (`None`: nothing).
    painted: Cell<Option<Bounds<Pixels>>>,
    /// The view that paints into the box.
    owner: Cell<Option<EntityId>>,
}

impl MarkBox {
    /// The view that paints into the box, which is told when the box moves.
    pub fn owned_by(&self, view: EntityId) {
        self.owner.set(Some(view));
    }

    /// The session is drawn again: the line says where its box is if it is
    /// drawn.
    pub fn clear(&self) {
        self.bounds.set(None);
    }

    /// The line was laid out with its box at `bounds`: the view paints again,
    /// after this frame, if it painted the critter anywhere else.
    pub fn place(&self, bounds: Bounds<Pixels>, cx: &mut App) {
        self.bounds.set(Some(bounds));
        if self.painted.get() != Some(bounds) {
            if let Some(view) = self.owner.get() {
                cx.defer(move |cx| cx.notify(view));
            }
        }
    }

    /// Where the box is, as the view paints into it.
    #[must_use]
    pub fn get(&self) -> Option<Bounds<Pixels>> {
        let bounds = self.bounds.get();
        self.painted.set(bounds);
        bounds
    }

    /// Where the box is now, as a test reads it.
    #[must_use]
    pub fn peek(&self) -> Option<Bounds<Pixels>> {
        self.bounds.get()
    }
}

/// What was drawn last: the pose, and whether it moves.
#[derive(Debug, Clone, PartialEq)]
pub struct ShownPose {
    pub pose: Pose,
    /// The pose is one of a moving scene: frames are being asked for.
    pub moving: bool,
}

/// The view: the window's, over whichever session is in front.
pub struct LiveMark {
    /// The session in front, which the view follows ([`Self::follow`]): held
    /// weakly, so a session closed is never kept by it.
    front: Option<WeakEntity<SessionView>>,
    /// What draws the view again when the session in front changes.
    watch: Option<Subscription>,
    /// How many times the view was drawn.
    renders: u64,
    /// What it drew last.
    shown: Option<ShownPose>,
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
    pub fn follow(&mut self, front: Option<Entity<SessionView>>, cx: &mut Context<Self>) {
        if self
            .front
            .as_ref()
            .map(|session_view| session_view.entity_id())
            == front.as_ref().map(Entity::entity_id)
        {
            return;
        }
        if let Some(session_view) = &front {
            session_view.read(cx).live_slot().owned_by(cx.entity_id());
        }
        self.watch = front
            .as_ref()
            .map(|session_view| cx.observe(session_view, |_, _, cx| cx.notify()));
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
    pub const fn shown(&self) -> Option<&ShownPose> {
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
            let session_view = front.read(cx);
            let running =
                session_view.conversation.running() && session_view.conversation.question.is_none();
            let scene = running.then(|| Scene::of(&session_view.conversation.live().phase));
            (
                scene,
                // How long the scene has played: from its phase's start, and
                // again from its start when another verb's call replaces it.
                scene.map_or(0, |scene| session_view.conversation.scene_ms(scene)),
                session_view.live_slot(),
                moves(
                    session_view.signal(),
                    Motion {
                        looking: session_view.attention().is_looking(),
                        clock_still: session_view.ticker().is_still(),
                        reduce_motion: cx.reduce_motion(),
                    },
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
        self.shown = Some(ShownPose {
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
fn paint(window: &mut Window, slot: &MarkBox, pose: &Pose, cast: &Cast) {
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
    let at = |spot: [f32; 2]| {
        point(
            origin.x + px((spot[0] - STAGE[0]) * per_unit),
            origin.y + px((spot[1] - STAGE[1]) * per_unit),
        )
    };
    window.with_content_mask(Some(ContentMask { bounds: stage }), |window| {
        for layer in &pose.layers {
            let mut path = PathBuilder::fill().with_style(PathStyle::Fill(
                FillOptions::default().with_fill_rule(FillRule::NonZero),
            ));
            for poly in scene::polygons(layer).iter() {
                let mut corners = poly.iter().map(|&corner| at(layer.at.apply(corner)));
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
