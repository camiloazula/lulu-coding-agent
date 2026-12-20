//! The Trace view (`app.md` §16): the session as a plane of what ran, in the
//! centre column's place while it is on. Every turn is a frame, every
//! request, call and wait a typed node, joined by edges, time running top to
//! bottom, drawn from the turn reducer's trace (`agent::turn::trace`), which
//! holds every rule of it; this module only places and draws.
//!
//! - [`geometry`] turns the trace's cells into rectangles, one set of sizes
//!   per zoom step, finds what of the plane is on screen, and holds the pan's
//!   rules (where the plane opens, how it follows a turn, how far it may go,
//!   how a step of zoom keeps the reader's place, where Fit puts a turn);
//! - [`node`] draws the cards (chips at Mid), the frames and the small nodes;
//! - [`lanes`] draws a turn at Far, a block of four lanes of time;
//! - [`ground`] paints the dot grid, the edges and the ports;
//! - [`zoom`] draws the zoom control, Fit and the `Follow` chip, and turns a
//!   pinch or `⌘` with the wheel into steps;
//! - [`plane`] draws the view: the timeline, the plane and the live area;
//! - [`timeline`] draws the strip across the plane's top, the session by
//!   time: a window on it marks what of the plane is in view, and a drag of
//!   it, or a press on a bar, moves the plane. It takes the place the turn
//!   rail has in the conversation;
//! - [`caption`] draws the caption a node shows when the pointer rests on
//!   it or the keyboard arrives on it, and the plane's `Search nodes` field.
//!
//! The state is the session's own ([`TraceState`], one per `SessionView`): which
//! view is on, the zoom step, where the plane is, whether it follows the
//! turn, the node or the turn chosen. Only this view reads the trace, so the
//! transcript pays nothing for it, and only what is on screen is built.
//! Its parts, each in its file: [`choice`], what is chosen; [`hover`], the
//! caption shown and the pointer's rest that brings one; [`gestures`], a
//! press held and the gestures that zoom; [`plane_cache`], the turns that
//! ended and their layouts, kept; [`placing`], where the plane was last drawn
//! and how it was placed.
//!
//! Reading a node is the pane's Steps tab (`pane::page`): a node chosen opens
//! there, its step or its page, with the SDK's facts over it. The node
//! chosen here and the stop the pane shows are one selection, set in one
//! place (`pane::walk`, `SessionView::choose_stop`), whatever chose it.

mod caption;
mod choice;
pub mod geometry;
mod gestures;
mod ground;
mod hover;
pub mod lanes;
mod node;
mod placing;
mod plane;
mod plane_cache;
mod plane_find;
pub mod timeline;
pub mod zoom;

use std::rc::Rc;

use agent::turn::trace::{NodeId, TraceTurn, WalkStop};
use gpui_kit::{Context, FocusHandle, Window};

pub(in crate::views) use self::caption::card_look;
use self::choice::Choice;
use self::geometry::{Pan, Plane, TraceMetrics, VisibleNodes, Zoom};
use self::gestures::Gestures;
use self::hover::Hover;
pub(super) use self::node::tile;
use self::placing::{PendingPan, Placed, Placing};
pub(super) use self::plane::TraceShown;
use self::plane_cache::PlaneCache;
use self::plane_find::PlaneFind;
use self::zoom::Toward;
use super::pane::{Choosing, Showing};
use super::SessionView;
use crate::theme::tokens;

/// What the centre column shows: the conversation, or its trace.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CentreColumn {
    #[default]
    Chat,
    Trace,
}

impl CentreColumn {
    /// Its name, in the strip's switch and its tooltip.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Chat => "Chat",
            Self::Trace => "Trace",
        }
    }
}

/// How far past the view what is built reaches, each way: a pan of a few
/// pixels shows nothing that was not built.
const BUILT_PAST: f32 = 64.;

/// What a caption is about: a node, or a turn by its block at Far.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaptionTarget {
    Node(NodeId),
    Turn(usize),
}

/// How long the pointer rests on a node before its caption shows.
pub const CAPTION_DELAY: std::time::Duration = std::time::Duration::from_millis(350);

/// The trace as last read, laid out.
struct LaidOutTrace {
    turns: Vec<Rc<TraceTurn>>,
    plane: Rc<Plane>,
    metrics: TraceMetrics,
}

/// The session's Trace view: which view is on, where the plane is, the node
/// chosen. Everything here goes with the session ([`Self::reset`]).
pub struct TraceState {
    view: CentreColumn,
    zoom: Zoom,
    /// Where the plane is; `None` until it is first drawn, when it opens on
    /// the last turn ([`geometry::opening`]).
    pan: Option<Pan>,
    /// The plane brings the newest of the turn into view when it leaves it,
    /// until the reader moves it; sending a message follows again.
    following: bool,
    /// The node or the turn chosen.
    choice: Choice,
    /// A turn to bring into view at the next frame (a search hit).
    reveal: Option<usize>,
    /// Where to place the plane at the next frame, after a step of zoom.
    pending: Option<PendingPan>,
    /// The `Follow` chip was pressed: the newest comes into view at the
    /// next frame.
    follow_now: bool,
    /// A press held, and the gestures that zoom.
    gestures: Gestures,
    /// Where the plane was last drawn and how it was placed.
    placing: Placing,
    /// The turns that ended and their layouts, kept.
    cache: PlaneCache,
    /// The plane's keyboard: its zoom, Fit, arrow, `enter`, `/` and `esc`
    /// keys while it has it.
    keys: Option<FocusHandle>,
    /// The caption shown and the pointer's rest that brings one.
    hover: Hover,
    /// The plane's `Search nodes` field, made the first time it is drawn.
    find: Option<PlaneFind>,
    /// The timeline over the plane: its lanes and a drag of its window.
    strip: timeline::TimelineStrip,
}

impl Default for TraceState {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
impl TraceState {
    /// Whether the plane's keyboard and its search field were made: what a
    /// frame of the plane writes, for a pin.
    pub(in crate::views) fn handles_made(&self) -> [bool; 2] {
        [self.keys.is_some(), self.find.is_some()]
    }

    /// The strip's lanes as last read, each by its address.
    pub(in crate::views) fn strip_lanes(&self) -> Vec<usize> {
        self.strip.lanes_read()
    }

    /// Mark the span of the strip from `from` to `to`, with `chosen` the
    /// node chosen as it was marked, as a drag on the strip does.
    pub(in crate::views) fn mark_span(
        &mut self,
        from: timeline::Point,
        to: timeline::Point,
        chosen: Option<NodeId>,
    ) {
        self.strip.mark(from, to, chosen);
    }
}

impl TraceState {
    /// On the chat, nothing read.
    #[must_use]
    pub fn new() -> Self {
        Self {
            view: CentreColumn::Chat,
            zoom: Zoom::Near,
            pan: None,
            following: true,
            choice: Choice::new(),
            reveal: None,
            pending: None,
            follow_now: false,
            gestures: Gestures::default(),
            placing: Placing::new(),
            cache: PlaneCache::new(),
            keys: None,
            hover: Hover::new(),
            find: None,
            strip: timeline::TimelineStrip::default(),
        }
    }

    /// The view that is on.
    #[must_use]
    pub const fn view(&self) -> CentreColumn {
        self.view
    }

    /// Put `view` on. Coming to the trace, the plane opens again on the last
    /// turn and follows it, or, with a stop chosen (a step opened from the
    /// conversation), brings that stop into view.
    pub fn set_view(&mut self, view: CentreColumn) {
        if view == CentreColumn::Trace && self.view != CentreColumn::Trace {
            self.pan = None;
            self.following = true;
            self.gestures.let_go();
            self.pending = None;
            self.cache.touch();
            self.choice.show_if_any();
        }
        self.hover.hide();
        self.view = view;
    }

    /// The other view.
    pub fn toggle(&mut self) {
        self.set_view(match self.view {
            CentreColumn::Chat => CentreColumn::Trace,
            CentreColumn::Trace => CentreColumn::Chat,
        });
    }

    /// The zoom step the plane is at.
    #[must_use]
    pub const fn zoom(&self) -> Zoom {
        self.zoom
    }

    /// Where the plane is, once it has been drawn.
    #[must_use]
    pub const fn pan(&self) -> Option<Pan> {
        self.pan
    }

    /// Whether the plane follows the turn.
    #[must_use]
    pub const fn is_following(&self) -> bool {
        self.following
    }

    /// The span marked on the timeline, if any.
    #[must_use]
    pub const fn marked(&self) -> Option<timeline::Range> {
        self.strip.range()
    }

    /// The node chosen, if any: the card drawn for the stop chosen.
    #[must_use]
    pub const fn chosen(&self) -> Option<NodeId> {
        self.choice.chosen()
    }

    /// The stop chosen, if any: the node chosen, or one that rides in it.
    #[must_use]
    pub const fn stop(&self) -> Option<NodeId> {
        self.choice.stop()
    }

    /// The turn marked (from 0): the one of the node chosen, else the turn
    /// chosen by its frame at Far.
    #[must_use]
    pub const fn marked_turn(&self) -> Option<usize> {
        self.choice.marked_turn()
    }

    /// The turn that holds node `id`: where the plane draws it, else (at
    /// Far, where it draws no node) the turn that has it.
    fn turn_of(&self, id: NodeId) -> Option<usize> {
        let drawn = self.placing.drawn()?;
        drawn.plane.turn_of(id).or_else(|| {
            drawn
                .turns
                .iter()
                .position(|turn| turn.nodes.iter().any(|node| node.id == id))
        })
    }

    /// Turn `at` (from 0) as last read, if it was.
    #[must_use]
    pub fn turn(&self, at: usize) -> Option<Rc<TraceTurn>> {
        self.placing.drawn()?.turns.get(at).cloned()
    }

    /// The caption shown, if any.
    #[must_use]
    pub const fn caption(&self) -> Option<CaptionTarget> {
        self.hover.caption()
    }

    /// The stop of node `id` as last read: what a choice of it opens in the
    /// pane (`Opens::of`) and the card drawn for it.
    #[must_use]
    pub fn stop_of(&self, id: NodeId) -> Option<WalkStop> {
        let turn = self.turn_of(id)?;
        let read = self.placing.drawn()?.turns.get(turn)?;
        WalkStop::of(read, read.node(id)?)
    }

    /// The plane as last laid out, for a test to find a node on it.
    #[must_use]
    pub fn plane(&self) -> Option<Rc<Plane>> {
        self.placing.drawn().map(|drawn| drawn.plane.clone())
    }

    /// The trace's turns as last read.
    #[must_use]
    pub fn turns(&self) -> Vec<Rc<TraceTurn>> {
        self.placing
            .drawn()
            .map(|drawn| drawn.turns.clone())
            .unwrap_or_default()
    }

    /// What of the plane was on screen when it was last drawn: what is built.
    #[must_use]
    pub fn shown(&self) -> Option<VisibleNodes> {
        let (drawn, pan, view) = (self.placing.drawn()?, self.pan?, self.placing.seen()?);
        Some(drawn.plane.shown(geometry::visible(pan, view), BUILT_PAST))
    }

    /// The trace as last read is the conversation's as it is now: nothing
    /// came since.
    #[must_use]
    pub(in crate::views) const fn is_current(&self) -> bool {
        !self.cache.is_stale()
    }

    /// The conversation moved on: read it again. The plane moves only if
    /// what came is a node out of view.
    pub fn touch(&mut self) {
        self.cache.touch();
    }

    /// A message was sent: the plane follows its turn again.
    pub fn follow_again(&mut self) {
        self.following = true;
        self.touch();
    }

    /// The `Follow` chip: the newest comes into view at the next frame, and
    /// the plane follows again.
    pub fn follow_now(&mut self) {
        self.follow_now = true;
        self.following = true;
    }

    /// Bring turn `turn` (from 0) into view at the next frame: a search hit.
    pub fn reveal(&mut self, turn: usize) {
        self.reveal = Some(turn);
    }

    /// A new conversation: back on the chat, nothing chosen, nothing read.
    pub fn reset(&mut self) {
        *self = Self {
            placing: self.placing.again(),
            keys: self.keys.take(),
            ..Self::new()
        };
    }

    /// Choose `id`, or nothing.
    pub fn choose(&mut self, id: Option<NodeId>) {
        let turn = id.and_then(|id| self.turn_of(id));
        self.choice.choose(id, turn);
    }

    /// Choose `stop`: its card is the node chosen, and it comes into the
    /// safe part of the view at the next frame; with `caption`, the caption
    /// names the stop itself beside its card (at Far, its turn's).
    /// [`SessionView::choose_stop`] is the one caller.
    pub(in crate::views) fn choose_stop(&mut self, stop: &WalkStop, caption: bool) {
        self.choice.choose_stop(stop);
        if caption {
            let target = if self.zoom.draws_nodes() {
                CaptionTarget::Node(stop.node)
            } else {
                CaptionTarget::Turn(stop.turn)
            };
            self.hover.put(target, false);
        } else {
            self.hover.hide();
        }
    }

    /// Choose turn `turn` (from 0) by its frame, or nothing.
    pub fn choose_turn(&mut self, turn: Option<usize>) {
        self.choice.choose_turn(turn);
    }

    /// Move the plane by `dx` across and `dy` down, as far as it may go:
    /// the reader moved it, so it no longer follows.
    pub fn pan_by(&mut self, dx: f32, dy: f32) {
        self.hover.hide();
        let pan = self.pan.unwrap_or_default();
        self.place(Pan {
            x: pan.x + dx,
            y: pan.y + dy,
        });
        self.following = false;
        self.placing.set_placed(Placed::Moved);
    }

    /// The plane moved on by the part of a wheel's notch due at a frame
    /// drawn `now`: whether some is left, for a frame after this one. A
    /// notch the plane cannot follow, held at its edge, stops.
    pub(super) fn glide_on(&mut self, now: std::time::Instant) -> bool {
        let ((dx, dy), moving) = self.gestures.glide_step(now);
        if (dx, dy) == (0., 0.) {
            return moving;
        }
        let before = self.pan;
        self.pan_by(dx, dy);
        if self.pan == before {
            self.gestures.stop_glide();
            return false;
        }
        moving
    }

    /// The plane at `pan`, held in view.
    fn place(&mut self, pan: Pan) {
        let (bounds, view) = (
            self.placing.drawn().map(|drawn| drawn.plane.bounds),
            self.placing.seen(),
        );
        self.pan = Some(match (bounds, view) {
            (Some(bounds), Some(view)) => geometry::clamp(pan, bounds, view),
            _ => pan,
        });
    }

    /// A press at `at` (window pixels), on a node or on the ground.
    fn press(&mut self, at: (f32, f32), on_node: bool) {
        self.hover.hide();
        self.gestures
            .press(at, self.pan.unwrap_or_default(), on_node);
    }

    /// Whether a press on the plane is held (a pan, or a click on its way).
    #[must_use]
    pub(in crate::views) const fn is_held(&self) -> bool {
        self.gestures.is_held()
    }

    /// Whether the press held has moved the plane: its release is no click.
    #[must_use]
    pub fn is_panning(&self) -> bool {
        self.gestures.is_panning()
    }

    /// The pointer moved to `at` with the press held: past the slop, the
    /// plane goes with it. Whether anything moved.
    fn drag(&mut self, at: (f32, f32)) -> bool {
        let Some(pan) = self.gestures.drag(at) else {
            return false;
        };
        self.hover.hide();
        self.place(pan);
        self.following = false;
        self.placing.set_placed(Placed::Moved);
        true
    }

    /// The press is let go: a press on the ground that did not move was a
    /// click there, which chooses nothing. Whether it was that click.
    fn release(&mut self) -> bool {
        if !self.gestures.release() {
            return false;
        }
        self.choice.clear();
        true
    }

    /// Whether the `Follow` chip shows: a turn runs, the plane does not
    /// follow it, and its newest is out of view.
    fn wants_follow(&self, running: bool, pan: Pan, view: geometry::Viewport) -> bool {
        running
            && !self.following
            && self
                .placing
                .drawn()
                .is_some_and(|drawn| !geometry::newest_in_view(pan, &drawn.plane, view))
    }
}

impl SessionView {
    /// The view the centre column shows.
    #[must_use]
    pub fn view(&self) -> CentreColumn {
        self.trace.view()
    }

    /// The session's Trace view, as it stands.
    #[must_use]
    pub fn trace_state(&self) -> &TraceState {
        &self.trace
    }

    /// Put `view` on in the centre column.
    pub fn set_view(&mut self, view: CentreColumn, cx: &mut Context<Self>) {
        if self.trace.view() != view {
            self.trace.set_view(view);
            cx.notify();
        }
    }

    /// `⇧⌘T`: the other view.
    pub(super) fn toggle_view(&mut self, cx: &mut Context<Self>) {
        self.trace.toggle();
        cx.notify();
    }

    /// Move the plane, as a drag or the wheel does; for a scripted window
    /// too.
    pub fn pan_trace(&mut self, dx: f32, dy: f32, cx: &mut Context<Self>) {
        self.trace.pan_by(dx, dy);
        cx.notify();
    }

    /// One step of zoom `toward`, about `at_y` down the plane (its middle
    /// when `None`), as the zoom control, a key, a pinch or `⌘` with the
    /// wheel asks.
    pub fn zoom_trace(&mut self, toward: Toward, at_y: Option<f32>, cx: &mut Context<Self>) {
        if self.trace.step_zoom(toward, at_y) {
            cx.notify();
        }
    }

    /// Fit turn `turn` (from 0), or the one marked or in the middle.
    pub fn fit_trace(&mut self, turn: Option<usize>, cx: &mut Context<Self>) {
        let size = tokens(cx).size;
        self.trace.fit(turn, size);
        cx.notify();
    }

    /// The `Follow` chip: the newest into view, and following again.
    pub fn follow_trace_now(&mut self, cx: &mut Context<Self>) {
        self.trace.follow_now();
        cx.notify();
    }

    /// Let the plane follow the turn again, as sending a message does; for
    /// a scripted window.
    pub fn follow_trace_again(&mut self) {
        self.trace.follow_again();
    }

    /// Bring turn `at` (from 0) into view, on either view: a search hit
    /// opens its session at the turn that holds it.
    pub fn reveal_turn(&mut self, at: usize) {
        self.transcript.reveal_turn(at);
        self.trace.reveal(at);
    }

    /// Whether the pane takes the centre column's place: it is expanded.
    fn pane_replaces_plane(&self) -> bool {
        self.pane_expanded()
    }

    /// `enter`: open the stop chosen in the pane; beside the plane the
    /// keyboard stays on the plane, where the pane takes its place, the pane
    /// has it.
    fn open_chosen_stop(&mut self, replaces: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(stop) = self
            .trace
            .stop()
            .and_then(|id| self.trace.stop_of(id))
            .or_else(|| self.trace.chosen().and_then(|id| self.trace.stop_of(id)))
        else {
            return;
        };
        let choosing = Choosing {
            pane: if replaces {
                Showing::Open
            } else {
                Showing::Show
            },
            caption: false,
            rail: false,
        };
        self.choose_stop(&stop, choosing, Some(window), cx);
    }

    /// Whether the plane may take the keyboard: it is drawn, and no
    /// question waits (its card keeps the keys).
    pub(super) fn trace_has_keys_to_take(&self) -> bool {
        self.conversation.question.is_none() && self.trace.keys.is_some()
    }

    /// A press on the plane (on its ground, a node, a block or a control)
    /// gives it the keyboard, unless a question waits: the question
    /// card keeps it, so its keys still answer.
    pub(super) fn trace_takes_keys(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.conversation.question.is_some() {
            return;
        }
        if let Some(keys) = &self.trace.keys {
            window.focus(keys, cx);
        }
    }

    /// Show the caption of `target` now, as the keyboard arriving on it
    /// does; for a scripted window too.
    pub fn show_trace_caption(&mut self, target: CaptionTarget, cx: &mut Context<Self>) {
        self.trace.hover.put(target, false);
        cx.notify();
    }

    /// What a choice made on the plane by a key or a search hit does with
    /// the pane: shows the stop when the pane is open beside the plane on
    /// its Steps tab, and leaves it as it is otherwise (closed, in the
    /// plane's place, or on Changes or Files, where the stop is what Steps
    /// shows when the reader goes back to it).
    fn beside_or_keep(&self) -> Showing {
        if self.pane_shows_steps() && !self.pane_replaces_plane() {
            Showing::Show
        } else {
            Showing::Keep
        }
    }

    /// The size the plane will be drawn at before it has been: the window
    /// less the sidebar, a pane beside it, the strip and room for the
    /// composer. The first frame measures it.
    fn plane_guess(&self, window: &Window) -> geometry::Viewport {
        let size = window.viewport_size();
        let width = size.width.as_f32();
        let pane = if self.pane_beside() {
            self.pane_shown_width(width)
        } else {
            0.
        };
        geometry::Viewport {
            width: (width - self.sidebar_width() - pane).max(1.),
            height: (size.height.as_f32() - 200.).max(1.),
        }
    }
}

#[cfg(test)]
mod tests;
