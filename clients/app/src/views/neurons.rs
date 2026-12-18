//! The neurons behind an empty session (`app.md` §9.16): [`crate::neuron_field`]'s
//! field painted as a ghost under the welcome, in the theme's own colours: the
//! cells in `muted` over `sunk` (the ground, the sidebar's colour), the light of a signal in `accent` and `glint`.
//!
//! It is a view of its own, mounted cached in the shell under the session in
//! front while that session is drawn empty (the session draws no ground of its
//! own then: the field is its ground). Like the running line it is kept
//! small: it moves on [`FRAME`] at a time only while the empty session is in
//! front of the active window, on a clock that moves, with no less motion
//! asked for, and a frame draws it and the shell, never the session. The
//! resting cells are built once for a size and a look, as a few large shapes,
//! and are a cached view of their own ([`Resting`]) drawn again only when a
//! depth has drifted a quarter pixel; a frame builds only the light: the lit
//! fibres, the signals and the glows. The shell mounts the two side by side,
//! the cells under the light, never one inside the other: a cached view drawn
//! again draws everything inside it again. A held clock, or less motion, shows the
//! field still with every sixth cell lit, the same on every run.
//!
//! The pointer wakes the cell it passes over the field, and each key typed in
//! the composer lights a cell beside it.

mod field_paint;

use self::field_paint::{layer, paint, paint_layer, paint_light, stepped, CellLayer, PaintOp};

use std::time::{Duration, Instant};

use gpui_kit::{
    canvas, point, px, size, AppContext as _, Bounds, ContentMask, Context, DispatchPhase, Entity,
    IntoElement, MouseMoveEvent, Pixels, Render, Styled as _, Subscription, Task, WeakEntity,
    Window,
};

use super::{empty, SessionView};
use crate::neuron_field::{At, NeuronField, DEPTHS, SPEED};
use crate::theme::neuron_colours::NeuronColours;
use crate::theme::tokens;

/// How long a frame of the field is: thirty a second, enough for light
/// that drifts, and a third of what the display would ask for.
pub const FRAME: Duration = Duration::from_millis(33);

/// The longest step of time a frame moves the field on by, so a window that
/// was away comes back where it was.
const LONGEST: f32 = 0.05;

/// The field is built for its size rounded up to this, in px.
const STEP: f32 = 64.;

/// The resting cells are moved by their drift to the nearest this, in px: a
/// depth drifts well under a pixel a second, so they are drawn again only
/// now and then.
const DRIFT_STEP: f32 = 0.25;

/// How far the fog reaches past the block: beside the composer, above its
/// middle (the setup row is there, and over it the mark, whose room
/// [`empty::mark_room`] is added to this) and under it (the chips), and how
/// softly it fades out past that.
const FOG_SIDE: f32 = 64.;
const FOG_UP: f32 = 130.;
const FOG_DOWN: f32 = 150.;
const FOG_SOFT: f32 = 80.;

/// How soon after waking a cell the pointer may wake another.
const POKE_EVERY: Duration = Duration::from_millis(160);

/// Whether the field lies under `session_view`: it is drawn as the empty session.
#[must_use]
pub fn shows(session_view: &SessionView) -> bool {
    empty::applies(session_view) && !session_view.pane_expanded()
}

/// How far each depth has drifted, to the nearest [`DRIFT_STEP`].
type Drift = [At; 3];

/// Each depth's drift from `field`, to the nearest [`DRIFT_STEP`].
fn drift_of(field: &NeuronField) -> Drift {
    let near = |offset: f32| (offset / DRIFT_STEP).round() * DRIFT_STEP;
    std::array::from_fn(|depth| {
        let [x, y] = field.drift(depth);
        [near(x), near(y)]
    })
}

/// The resting cells: a view of their own under the light, drawn again only
/// when the size, the look or a depth's drift (to [`DRIFT_STEP`]) changes, so
/// a frame of the field replays them from GPUI's cache and builds only its
/// light.
pub struct Resting {
    /// Each depth's cells, and the look and the size they were built for.
    layers: Option<(NeuronColours, (f32, f32), Vec<CellLayer>)>,
    drift: Drift,
    renders: u64,
    builds: u64,
}

impl Resting {
    const fn new() -> Self {
        Self {
            layers: None,
            drift: [[0.; 2]; 3],
            renders: 0,
            builds: 0,
        }
    }

    /// How many times the resting cells have been drawn.
    #[must_use]
    pub const fn renders(&self) -> u64 {
        self.renders
    }

    /// How many times the resting cells have been built, for a new size or
    /// look.
    #[must_use]
    pub const fn builds(&self) -> u64 {
        self.builds
    }

    /// What to paint in `bounds`: the ground, then each depth's cells moved
    /// by its drift. The cells are built for the size rounded up to [`STEP`],
    /// from the same field the light runs on.
    fn scene(&mut self, bounds: Bounds<Pixels>, look: NeuronColours) -> Vec<PaintOp> {
        let built = (
            stepped(bounds.size.width.as_f32()),
            stepped(bounds.size.height.as_f32()),
        );
        if self
            .layers
            .as_ref()
            .is_none_or(|(was, size, _)| *was != look || *size != built)
        {
            let field = NeuronField::new(built.0, built.1);
            let layers = (0..DEPTHS.len())
                .map(|depth| layer(&field, depth, look))
                .collect();
            self.layers = Some((look, built, layers));
            self.builds += 1;
        }
        let mut ops = vec![PaintOp::Ground(bounds, look.ground())];
        if let Some((_, _, layers)) = self.layers.as_ref() {
            for (depth, layer) in layers.iter().enumerate() {
                let [x, y] = self.drift[depth];
                paint_layer(&mut ops, layer, bounds.origin + point(px(x), px(y)));
            }
        }
        ops
    }
}

impl Render for Resting {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.renders += 1;
        let look = NeuronColours::of(tokens(cx));
        let this = cx.entity().downgrade();
        canvas(
            move |bounds, _, cx| {
                this.update(cx, |resting, _| resting.scene(bounds, look))
                    .unwrap_or_default()
            },
            move |bounds, ops, window, _| {
                window.with_content_mask(Some(ContentMask { bounds }), |window| {
                    for op in ops {
                        paint(op, window);
                    }
                });
            },
        )
        .size_full()
    }
}

/// The field, its paint, and what drives it.
pub struct Neurons {
    field: Option<NeuronField>,
    /// The resting cells, under the light.
    resting: Entity<Resting>,
    /// The drift the resting cells were last given.
    drift: Drift,
    /// The session in front, held weakly.
    front: Option<WeakEntity<SessionView>>,
    watch: Option<Subscription>,
    /// The composer's count of edits last seen: a new one is a key typed.
    edits: u64,
    /// Whether the field moves now.
    moving: bool,
    /// Whether the frames are running.
    running: bool,
    frames: Option<Task<()>>,
    last: Option<Instant>,
    poked: Option<Instant>,
    /// The size of what shows of the field; the field is built a little
    /// larger ([`STEP`]).
    shown: (f32, f32),
    renders: u64,
}

impl Neurons {
    /// A field under no session yet.
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            field: None,
            resting: cx.new(|_| Resting::new()),
            drift: [[0.; 2]; 3],
            front: None,
            watch: None,
            edits: 0,
            moving: false,
            running: false,
            frames: None,
            last: None,
            poked: None,
            shown: (0., 0.),
            renders: 0,
        }
    }

    /// Follow `front`, the session now in front: what it does decides
    /// whether the field moves, and a key typed in its composer lights it.
    pub fn follow(&mut self, front: Option<Entity<SessionView>>, cx: &mut Context<Self>) {
        if self
            .front
            .as_ref()
            .map(|session_view| session_view.entity_id())
            == front.as_ref().map(Entity::entity_id)
        {
            return;
        }
        self.edits = front
            .as_ref()
            .map_or(0, |session_view| session_view.read(cx).welcome().edits());
        self.watch = front.as_ref().map(|session_view| {
            cx.observe(session_view, |neurons, session_view, cx| {
                let edits = session_view.read(cx).welcome().edits();
                if edits != neurons.edits {
                    neurons.edits = edits;
                    if neurons.moving {
                        let (width, height) = neurons.shown;
                        if let Some(field) = neurons.field.as_mut() {
                            field.typed(
                                empty::composer_middle(width, height),
                                empty::composer_half(width),
                            );
                        }
                    }
                }
                cx.notify();
            })
        });
        self.front = front.as_ref().map(Entity::downgrade);
        cx.notify();
    }

    /// How many times the light has been drawn.
    #[must_use]
    pub const fn renders(&self) -> u64 {
        self.renders
    }

    /// The resting cells under the light.
    #[must_use]
    pub const fn resting(&self) -> &Entity<Resting> {
        &self.resting
    }

    /// Whether the field moves now.
    #[must_use]
    pub const fn is_moving(&self) -> bool {
        self.moving
    }

    /// Whether its frames are running.
    #[must_use]
    pub const fn is_running(&self) -> bool {
        self.running
    }

    /// The field as last drawn, once it has been.
    #[must_use]
    pub const fn field(&self) -> Option<&NeuronField> {
        self.field.as_ref()
    }

    /// Whether the field should move: the session in front is drawn empty in
    /// the active window, its clock moves, and no less motion is asked for.
    fn should_move(&self, cx: &Context<Self>) -> bool {
        !cx.reduce_motion()
            && self
                .front
                .as_ref()
                .and_then(WeakEntity::upgrade)
                .is_some_and(|session_view| {
                    let session_view = session_view.read(cx);
                    shows(session_view)
                        && session_view.attention().is_looking()
                        && !session_view.ticker().is_still()
                })
    }

    /// Start the frames, if the field moves and they are not running.
    fn keep_moving(&mut self, cx: &mut Context<Self>) {
        if !self.moving || self.running {
            return;
        }
        self.running = true;
        self.last = Some(cx.background_executor().now());
        self.frames = Some(cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(FRAME).await;
            let on = this.update(cx, Self::frame).unwrap_or(false);
            if !on {
                break;
            }
        }));
    }

    /// One frame: the field moves on by the time since the last, and its
    /// light is drawn again; the resting cells only when a depth has drifted
    /// a [`DRIFT_STEP`]. Whether the frames go on.
    fn frame(&mut self, cx: &mut Context<Self>) -> bool {
        self.moving = self.should_move(cx);
        if !self.moving {
            self.running = false;
            return false;
        }
        // The executor's clock: the system's, or a test's.
        let now = cx.background_executor().now();
        let delta = self
            .last
            .map_or(0., |last| now.duration_since(last).as_secs_f32())
            .min(LONGEST);
        self.last = Some(now);
        if let Some(field) = self.field.as_mut() {
            field.step(delta * SPEED);
        }
        self.sync_drift(cx);
        cx.notify();
        true
    }

    /// Hand the resting cells the field's drift, when it has moved a step.
    fn sync_drift(&mut self, cx: &mut Context<Self>) {
        let Some(field) = self.field.as_ref() else {
            return;
        };
        let drift = drift_of(field);
        if drift != self.drift {
            self.drift = drift;
            self.resting.update(cx, |resting, cx| {
                resting.drift = drift;
                cx.notify();
            });
        }
    }

    /// The pointer is at `point` over the field.
    fn poke(&mut self, point: At, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        if !self.moving
            || self
                .poked
                .is_some_and(|at| now.saturating_duration_since(at) < POKE_EVERY)
        {
            return;
        }
        if self.field.as_mut().is_some_and(|field| field.poke(point)) {
            self.poked = Some(now);
        }
    }

    /// What to paint in `bounds` over the resting cells: each depth's light,
    /// moved by its drift, and the fog over the middle. The field is built
    /// for the size rounded up to [`STEP`] and clipped to `bounds`, so a
    /// window being resized builds it again only now and then, and goes on
    /// from the old one's time.
    fn scene(&mut self, bounds: Bounds<Pixels>, look: NeuronColours) -> Vec<PaintOp> {
        let (width, height) = (bounds.size.width.as_f32(), bounds.size.height.as_f32());
        self.shown = (width, height);
        let built = (stepped(width), stepped(height));
        let stale = self
            .field
            .as_ref()
            .is_none_or(|field| (field.width, field.height) != built);
        if stale {
            let mut field = NeuronField::new(built.0, built.1);
            match self.field.as_ref() {
                Some(old) => field.carry(old),
                None if !self.moving => field.still(),
                None => {}
            }
            self.field = Some(field);
        }
        let Some(field) = self.field.as_ref() else {
            return Vec::new();
        };
        let drift = drift_of(field);
        let mut ops = Vec::new();
        for (depth, [x, y]) in drift.iter().enumerate() {
            let by = bounds.origin + point(px(*x), px(*y));
            paint_light(&mut ops, field, depth, by, look);
        }
        // The middle, where the welcome's block is (the mark, the setup row,
        // the composer, the chips), quieter: the ground at 72 %, fading out
        // to nothing past it.
        let [middle_x, middle_y] = empty::composer_middle(width, height);
        let reach = empty::composer_half(width) + FOG_SIDE;
        let up = FOG_UP + empty::mark_room();
        let fog = Bounds::new(
            bounds.origin + point(px((middle_x - reach).max(0.)), px(middle_y - up)),
            size(px((2. * reach).min(width)), px(up + FOG_DOWN)),
        );
        ops.push(PaintOp::Fog(fog, FOG_SOFT, look.fog()));
        ops
    }
}

impl Render for Neurons {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.renders += 1;
        let look = NeuronColours::of(tokens(cx));
        self.moving = self.should_move(cx);
        self.keep_moving(cx);
        self.sync_drift(cx);
        let this = cx.entity().downgrade();
        let pointer = this.clone();
        canvas(
            move |bounds, _, cx| {
                this.update(cx, |neurons, _| neurons.scene(bounds, look))
                    .unwrap_or_default()
            },
            move |bounds, ops, window, _| {
                window.with_content_mask(Some(ContentMask { bounds }), |window| {
                    for op in ops {
                        paint(op, window);
                    }
                });
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                    if phase != DispatchPhase::Bubble || !bounds.contains(&event.position) {
                        return;
                    }
                    let at = event.position - bounds.origin;
                    let _ = pointer.update(cx, |neurons, cx| {
                        neurons.poke([at.x.as_f32(), at.y.as_f32()], cx);
                    });
                });
            },
        )
        .size_full()
    }
}

#[cfg(test)]
mod tests {
    use super::field_paint::body;
    use super::*;
    use crate::neuron_field::fan;
    use crate::theme::Tokens;

    fn signed_area(polygon: &[At]) -> f32 {
        polygon
            .iter()
            .zip(polygon.iter().cycle().skip(1))
            .map(|(here, next)| here[0] * next[1] - next[0] * here[1])
            .sum::<f32>()
            / 2.
    }

    #[test]
    fn every_depth_is_drawn_on_a_large_screen() {
        // A 4K column: every depth is one shape of its triangles as they are,
        // three points each.
        let field = NeuronField::new(3840., 2160.);
        let look = NeuronColours::of(&Tokens::dark());
        for depth in 0..DEPTHS.len() {
            let built = layer(&field, depth, look);
            assert_eq!(built.rim.len(), 1, "depth {depth}");
            let triangles: usize = field
                .fibres
                .iter()
                .filter(|fibre| fibre.depth == depth)
                .map(|fibre| fibre.triangles(0.).len())
                .sum();
            assert!(
                built.rim[0].vertices.len() > 3 * triangles,
                "and the bodies"
            );
            assert_eq!(built.rim[0].vertices.len() % 3, 0);
        }
    }

    #[test]
    fn a_body_is_a_fan_of_its_ellipse() {
        let mut triangles = Vec::new();
        fan(&mut triangles, &body([0., 0.], 10., 0., 0.));
        assert_eq!(triangles.len(), 18);
        let covered: f32 = triangles
            .iter()
            .map(|triangle| signed_area(triangle).abs())
            .sum();
        assert!((covered - signed_area(&body([0., 0.], 10., 0., 0.)).abs()).abs() < 0.01);
    }

    #[test]
    fn the_field_is_built_for_a_size_rounded_up() {
        assert!((stepped(1180.) - 1216.).abs() < 1e-3);
        assert!((stepped(1216.) - 1216.).abs() < 1e-3);
        assert!((stepped(0.) - STEP).abs() < 1e-3);
    }

    #[test]
    fn a_body_inset_is_smaller() {
        let outer = signed_area(&body([0., 0.], 10., 0., 0.)).abs();
        let inner = signed_area(&body([0., 0.], 10., 0., 1.4)).abs();
        assert!(inner < outer);
    }
}
