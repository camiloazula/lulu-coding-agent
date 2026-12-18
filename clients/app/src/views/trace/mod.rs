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
pub mod timeline;
pub mod zoom;

use std::rc::Rc;

use agent::turn::detail::Search;
use agent::turn::trace::{NodeId, TraceTurn, WalkStop};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::{
    px, AppContext as _, Context, Entity, FocusHandle, KeyDownEvent, MouseButton, PinchEvent,
    ScrollWheelEvent, Subscription, TouchPhase, Window,
};

pub(in crate::views) use self::caption::card_look;
use self::choice::Choice;
use self::geometry::{Anchor, Dir, Pan, Plane, TraceMetrics, VisibleNodes, Zoom};
use self::gestures::Gestures;
use self::hover::Hover;
pub(super) use self::node::tile;
use self::placing::{Placed, Placing};
pub(super) use self::plane::render;
use self::plane_cache::PlaneCache;
use self::zoom::Toward;
use super::pane::{Choosing, Showing, StepKey};
use super::SessionView;
use crate::conversation::Conversation;
use crate::keymap::{self, TraceKey};
use crate::theme::{tokens, TextSize};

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

/// Where the plane goes at the next frame, once it is laid out at the step
/// just taken.
#[derive(Debug, Clone, Copy, PartialEq)]
enum PendingPan {
    /// The same place of the same turn where it was in the view.
    Keep(Anchor),
    /// Turn `0` fitted: in the middle of the view.
    Fit(usize),
    /// A span of the plane at the step it was laid out at, from its top to
    /// its foot: in the middle of the view when it fits, else its top in view.
    Span(f32, f32),
}

/// What a caption is about: a node, or a turn by its block at Far.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaptionTarget {
    Node(NodeId),
    Turn(usize),
}

/// How long the pointer rests on a node before its caption shows.
pub const CAPTION_DELAY: std::time::Duration = std::time::Duration::from_millis(350);

/// The plane's `Search nodes` field: what was typed and the hit the plane
/// is on.
struct PlaneFind {
    input: Entity<InputState>,
    search: Search,
    /// The hits of the query, by the query they are of: found again only
    /// when the words change or the trace is read again.
    hits: Option<(String, Rc<Vec<NodeId>>)>,
    _events: Subscription,
}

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
    /// pane (`TraceTurn::opens`) and the card drawn for it.
    #[must_use]
    pub fn stop_of(&self, id: NodeId) -> Option<WalkStop> {
        let turn = self.turn_of(id)?;
        let read = self.placing.drawn()?.turns.get(turn)?;
        read.stop(read.node(id)?)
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

    /// One step of zoom `toward`, keeping the place `at_y` down the view
    /// (its middle when `None`): the turn there stays there, at the same
    /// share of its height. Nothing at an end of the steps. Whether it
    /// stepped.
    pub fn step_zoom(&mut self, toward: Toward, at_y: Option<f32>) -> bool {
        let Some(next) = toward.from(self.zoom) else {
            return false;
        };
        let anchor = match (self.placing.drawn(), self.pan, self.placing.seen()) {
            (Some(drawn), Some(pan), Some(view)) => {
                geometry::anchor_at(&drawn.plane, pan, at_y.unwrap_or(view.height / 2.))
            }
            _ => None,
        };
        self.zoom = next;
        self.pending = anchor.map(PendingPan::Keep);
        self.gestures.let_go();
        self.hover.hide();
        true
    }

    /// Fit turn `turn` (from 0), else the turn marked, else the one in the
    /// middle of the view: at Near when it fits there, else at Mid, in the
    /// middle of the view. The text is `size`.
    pub fn fit(&mut self, turn: Option<usize>, size: TextSize) {
        let (Some(drawn), Some(view)) = (self.placing.drawn(), self.placing.seen()) else {
            return;
        };
        let middle = self
            .pan
            .and_then(|pan| drawn.plane.frame_at(view.height / 2. - pan.y));
        let Some(turn) = turn.or_else(|| self.marked_turn()).or(middle) else {
            return;
        };
        let Some(read) = drawn.turns.get(turn) else {
            return;
        };
        let near = TraceMetrics::at(Zoom::Near, size);
        let frame = geometry::lay_out_turn(turn, read, &near).frame;
        self.zoom = geometry::fit_step(frame, geometry::fit_room(view, &near));
        self.pending = Some(PendingPan::Fit(turn));
        self.following = false;
        self.placing.set_placed(Placed::Moved);
        self.gestures.let_go();
        self.hover.hide();
    }

    /// The plane as it would be laid out at `metrics`: the turns read, from
    /// the layouts kept at that size (the turns that ended), the others laid
    /// out now.
    fn plane_at(&mut self, metrics: TraceMetrics) -> Rc<Plane> {
        let Some(drawn) = self.placing.drawn() else {
            return Rc::default();
        };
        if drawn.metrics == metrics {
            return drawn.plane.clone();
        }
        let turns = drawn.turns.clone();
        let ended = self.cache.kept().len();
        let cache = self.cache.layouts_at(metrics);
        let mut plane = Plane::default();
        for (at, turn) in turns.iter().enumerate() {
            let layout = match cache.get(at) {
                Some(layout) if at < ended => layout.clone(),
                _ => {
                    let layout = Rc::new(geometry::lay_out_turn(at, turn, &metrics));
                    if at < ended && cache.len() == at {
                        cache.push(layout.clone());
                    }
                    layout
                }
            };
            plane.push_turn(&layout, turn.saved, &metrics);
        }
        Rc::new(plane)
    }

    /// Bring a span of the session into view: at the nearest step of zoom
    /// it fits at (Near, Mid, then Far, which takes it whatever its size),
    /// in the middle of the view, or its top under the controls where it is
    /// taller. The text is `size`; `span` reads where it is down a plane,
    /// from its top to its foot.
    fn show_span(&mut self, size: TextSize, span: impl Fn(&Plane) -> (f32, f32)) {
        let Some(view) = self.placing.seen() else {
            return;
        };
        let mut chosen = None;
        for zoom in Zoom::ALL {
            let metrics = TraceMetrics::at(zoom, size);
            let plane = self.plane_at(metrics);
            let (top, foot) = span(&plane);
            let room = geometry::fit_room(view, &metrics).height;
            chosen = Some((zoom, top, foot));
            if foot - top <= room {
                break;
            }
        }
        let Some((zoom, top, foot)) = chosen else {
            return;
        };
        self.zoom = zoom;
        self.pending = Some(PendingPan::Span(top, foot));
        self.following = false;
        self.placing.set_placed(Placed::Moved);
        self.gestures.let_go();
        self.hover.hide();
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

    /// Read the trace again when it changed, or while a turn runs (its
    /// times move), and lay it out at the zoom step for text of `size`. A
    /// turn that ended is read once and kept, and laid out once at each step
    /// and kept; only the others are read and laid out again.
    fn sync(&mut self, conversation: &Conversation, running: bool, size: TextSize) {
        let metrics = TraceMetrics::at(self.zoom, size);
        let current = self
            .placing
            .drawn()
            .is_some_and(|drawn| drawn.metrics == metrics);
        if current && !self.cache.is_stale() && !running {
            return;
        }
        let (turns, plane) = self.cache.lay_out(conversation, metrics);
        // A node chosen that is no longer drawn is no longer chosen: the
        // stop goes with it when it is taken back, and is chosen by the card
        // it now rides in when that is drawn (a call folded when a sixth
        // came). At Far no node is drawn, and the choice stays with its turn
        // marked.
        if self.zoom.draws_nodes() {
            self.choice.keep_drawn(&plane, &turns);
        }
        // So is a caption on it: the node, or its turn's block, is gone.
        let gone = match self.hover.caption() {
            Some(CaptionTarget::Node(id)) => {
                !self.zoom.draws_nodes() || self.choice.anchor(&plane, id).is_none()
            }
            Some(CaptionTarget::Turn(turn)) => {
                self.zoom.draws_nodes() || turn >= plane.frames.len()
            }
            None => false,
        };
        if gone {
            self.hover.hide();
        }
        self.placing.set_drawn(LaidOutTrace {
            turns,
            plane,
            metrics,
        });
        // The search finds its hits again in what was read.
        if let Some(find) = self.find.as_mut() {
            find.hits = None;
        }
        self.cache.caught_up();
    }

    /// Where the plane is drawn this frame, in a view of `view`. It opens on
    /// the last turn; at a new size it is placed again as it was placed,
    /// keeping a chosen node where it was on screen; after a step of zoom it
    /// keeps the reader's place (or shows the whole session, when it all
    /// fits), or shows the turn fitted; it shows a turn
    /// asked for; and while it follows it moves only when a node came out of
    /// view, just far enough to show it. It always stays in view.
    fn settle(&mut self, view: geometry::Viewport) -> Pan {
        let Some(drawn) = self.placing.drawn() else {
            return Pan::default();
        };
        let (plane, metrics) = (drawn.plane.clone(), drawn.metrics);
        // Content is placed clear of the controls at the top.
        let safe = geometry::Safe::of(&metrics, false);
        let before = self.placing.place_in(view);
        let resized = before.is_some_and(|before| before != view);
        let foot = plane.foot();
        let mut pan = match self.pan {
            None => {
                self.placing.set_placed(Placed::Opened);
                self.placing.see_foot(foot);
                geometry::opening(&plane, &metrics, view)
            }
            Some(pan) if resized => {
                let chosen = self.choice.chosen().and_then(|id| plane.rect_of(id));
                match (before, chosen) {
                    // The column narrowed or widened (the pane opened or
                    // closed): the spine moved, the node chosen does not,
                    // unless where it was is not whole in the safe part of
                    // the column now (past its edge, under the rail); then
                    // it comes just inside.
                    (Some(before), Some(rect)) => geometry::keep_rect_in_view(
                        Pan {
                            x: pan.x + (before.width - view.width) / 2.,
                            y: pan.y,
                        },
                        rect,
                        view,
                        safe,
                    ),
                    _ if self.placing.placed() == Placed::Opened => {
                        geometry::opening(&plane, &metrics, view)
                    }
                    _ => pan,
                }
            }
            Some(pan) => pan,
        };
        // A step of zoom moved every foot: no node came by it.
        if let Some(pending) = self.pending.take() {
            let placed = match pending {
                // The whole session in view: all of it, from its top.
                PendingPan::Keep(_) if geometry::fits(&plane, &metrics, view) => {
                    Some(geometry::opening(&plane, &metrics, view))
                }
                PendingPan::Keep(anchor) => {
                    let chosen = self.choice.chosen().and_then(|id| plane.rect_of(id));
                    geometry::anchored(&plane, anchor).map(|kept| match chosen {
                        Some(rect) => geometry::keep_rect_in_view(kept, rect, view, safe),
                        None => kept,
                    })
                }
                PendingPan::Fit(turn) => geometry::centring(&plane, &metrics, turn, view),
                PendingPan::Span(top, foot) => Some(geometry::spanning(&metrics, top, foot, view)),
            };
            if let Some(placed) = placed {
                pan = placed;
                if self.placing.placed() == Placed::Opened {
                    self.placing.set_placed(Placed::Moved);
                }
                // Kept where the newest is out of view: the reader is
                // looking elsewhere, and a node that comes must not take
                // them away (the `Follow` chip brings them back).
                if !geometry::newest_in_view(geometry::clamp(pan, plane.bounds, view), &plane, view)
                {
                    self.following = false;
                    self.placing.set_placed(Placed::Moved);
                }
            }
            self.placing.see_foot(foot);
        }
        if let Some(turn) = self.reveal.take() {
            if let Some(shown) = geometry::revealing(&plane, &metrics, turn) {
                pan = shown;
                self.following = false;
                self.placing.set_placed(Placed::Moved);
            }
        }
        // A key or a search hit chose a node (or a turn at Far): it comes
        // just inside the view.
        if self.choice.take_show() {
            let rect = self.choice.rect_on(&plane);
            if let Some(rect) = rect {
                let kept = geometry::keep_rect_in_view(pan, rect, view, safe);
                if kept != pan {
                    pan = kept;
                    self.following = false;
                    self.placing.set_placed(Placed::Moved);
                }
            }
        }
        if std::mem::take(&mut self.follow_now) {
            pan = geometry::follow_now(pan, &plane, &metrics, view);
            self.following = true;
            self.placing.set_placed(Placed::Followed);
        }
        let came = self.placing.came(foot);
        let replace = resized && self.placing.placed() == Placed::Followed;
        if self.following && !self.gestures.is_held() && (came || replace) {
            let moved = geometry::follow(pan, &plane, &metrics, view);
            if moved != pan {
                pan = moved;
                self.placing.set_placed(Placed::Followed);
            }
        }
        self.placing.see_foot(foot);
        let pan = geometry::clamp(pan, plane.bounds, view);
        self.pan = Some(pan);
        pan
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

    /// A press on a node at `at` (window pixels): held, so that a move pans
    /// the plane and a release where it began chooses the node.
    pub(super) fn press_on_node(&mut self, at: (f32, f32)) {
        self.trace.press(at, true);
    }

    /// The pointer moved with a press on the plane held: past the slop the
    /// plane goes with it.
    pub(super) fn trace_mouse_move(
        &mut self,
        event: &gpui_kit::MouseMoveEvent,
        cx: &mut Context<Self>,
    ) {
        if !self.trace.gestures.is_held() {
            return;
        }
        if event.pressed_button != Some(MouseButton::Left) {
            self.trace.gestures.let_go();
            return;
        }
        if self
            .trace
            .drag((event.position.x.as_f32(), event.position.y.as_f32()))
        {
            cx.notify();
        }
    }

    /// The press held is let go: a click on the ground clears the choice.
    pub(super) fn trace_mouse_up(&mut self, cx: &mut Context<Self>) {
        if self.trace.release() {
            cx.notify();
        }
    }

    /// Whether the pane takes the centre column's place: it is expanded.
    fn pane_replaces_plane(&self) -> bool {
        self.pane_expanded()
    }

    /// A node was clicked (`clicks` times in a row): it is chosen, and the
    /// pane opens on what it opens (its step, or its page), the keyboard
    /// left on the plane. Where the pane would take the centre column's
    /// place (the pane expanded), a click only chooses (and
    /// the caption shows), and a double click opens the pane, which then has
    /// the keyboard; beside it, the first click opens and the second of a
    /// double click does nothing (the plane narrowed under it). A press that
    /// panned the plane is no click.
    pub fn press_node(
        &mut self,
        id: NodeId,
        clicks: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.trace.is_panning() {
            return;
        }
        let replaces = self.pane_replaces_plane();
        if !replaces && clicks >= 2 {
            return;
        }
        let Some(stop) = self.trace.stop_of(id) else {
            return;
        };
        // Whole in view, clear of the controls and the turn rail (and
        // again when the pane opening beside it narrows the plane).
        let only = replaces && clicks < 2;
        let pane = match (only, replaces) {
            (true, _) => Showing::Keep,
            (false, true) => Showing::Open,
            (false, false) => Showing::Show,
        };
        let choosing = Choosing {
            pane,
            caption: only,
            rail: false,
        };
        self.choose_stop(&stop, choosing, Some(window), cx);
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

    /// A turn's block at Far was clicked (`clicks` times in a row): the
    /// first click chooses the turn and, beside the plane, opens the turn's
    /// facts in the pane (the turn's end is the stop chosen, when it has
    /// ended); a double click fits it. A press that panned the plane is no
    /// click.
    pub fn press_frame(&mut self, turn: usize, clicks: usize, cx: &mut Context<Self>) {
        if self.trace.is_panning() {
            return;
        }
        if clicks >= 2 {
            self.fit_trace(Some(turn), cx);
            return;
        }
        let replaces = self.pane_replaces_plane();
        if let Some(end) = self.stop_of(&StepKey::Turn(turn)) {
            let choosing = Choosing {
                pane: if replaces {
                    Showing::Keep
                } else {
                    Showing::Show
                },
                caption: replaces,
                rail: false,
            };
            self.choose_stop(&end, choosing, None, cx);
            return;
        }
        // A turn that runs has no end yet: the turn alone is chosen.
        self.trace.choose_turn(Some(turn));
        self.trace.hover.hide();
        if replaces {
            self.trace.hover.put(CaptionTarget::Turn(turn), false);
            self.hold_turn_page(turn);
        } else {
            self.show_turn_page(turn, cx);
        }
        cx.notify();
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

    /// The pointer came onto `target` (`on`), or left it: resting there for
    /// [`CAPTION_DELAY`] shows its caption, and leaving puts it away. A press
    /// held (a pan) shows none.
    pub(super) fn trace_hover(&mut self, target: CaptionTarget, on: bool, cx: &mut Context<Self>) {
        if on {
            if !self.trace.hover.point_at(target) {
                return;
            }
            if self.trace.gestures.is_held() || self.trace.hover.caption() == Some(target) {
                return;
            }
            self.trace.hover.wait(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(CAPTION_DELAY).await;
                let _ = this.update(cx, |session_view, cx| {
                    if session_view.trace.hover.is_on(target)
                        && !session_view.trace.gestures.is_held()
                    {
                        session_view.trace.hover.put(target, true);
                        cx.notify();
                    }
                });
            }));
        } else if self.trace.hover.leave(target) {
            cx.notify();
        }
    }

    /// Show the caption of `target` now, as the keyboard arriving on it
    /// does; for a scripted window too.
    pub fn show_trace_caption(&mut self, target: CaptionTarget, cx: &mut Context<Self>) {
        self.trace.hover.put(target, false);
        cx.notify();
    }

    /// An arrow key on the plane: the choice moves `dir` (at Far, `↑↓`
    /// between turns), its caption shows, and it comes into view; with the
    /// pane open beside the plane, the pane shows the new stop at once
    /// (where it would take the plane's place, `enter` opens it). With
    /// nothing chosen, the card nearest the view's middle is chosen (at
    /// Far, the turn there).
    fn trace_move(&mut self, dir: Dir, cx: &mut Context<Self>) {
        let (Some(drawn), Some(view)) = (self.trace.placing.drawn(), self.trace.placing.seen())
        else {
            return;
        };
        let pan = self.trace.pan.unwrap_or_default();
        let shown = geometry::visible(pan, view);
        let middle = geometry::Pt {
            x: shown.centre_x(),
            y: shown.y + shown.height / 2.,
        };
        if self.trace.zoom == Zoom::Far {
            if matches!(dir, Dir::Left | Dir::Right) {
                return;
            }
            let last = drawn.turns.len().checked_sub(1);
            let to = match self.trace.marked_turn() {
                Some(at) if dir == Dir::Down => last.map(|last| (at + 1).min(last)),
                Some(at) => Some(at.saturating_sub(1)),
                None => drawn.plane.frame_at(middle.y).or(last),
            };
            if let Some(turn) = to {
                self.choose_turn_by_key(turn, cx);
            }
            return;
        }
        let from = self
            .trace
            .chosen()
            .filter(|id| drawn.plane.rect_of(*id).is_some());
        let to = match from {
            Some(from) => geometry::step_to(&drawn.plane, &drawn.turns, from, dir),
            None => geometry::nearest_card(&drawn.plane, middle),
        };
        if let Some(stop) = to.and_then(|id| self.trace.stop_of(id)) {
            let choosing = Choosing {
                pane: self.beside_or_keep(),
                caption: true,
                rail: true,
            };
            self.choose_stop(&stop, choosing, None, cx);
        }
    }

    /// `↑↓` at Far onto turn `turn`: as a press on its block, the turn's end
    /// is the stop chosen (shown in the pane beside the plane on its Steps
    /// tab) when it has ended; a turn that runs is chosen alone, its page
    /// shown the same way. Its caption shows.
    fn choose_turn_by_key(&mut self, turn: usize, cx: &mut Context<Self>) {
        let pane = self.beside_or_keep();
        if let Some(end) = self.stop_of(&StepKey::Turn(turn)) {
            let choosing = Choosing {
                pane,
                caption: true,
                rail: true,
            };
            self.choose_stop(&end, choosing, None, cx);
            return;
        }
        self.trace.choose_turn(Some(turn));
        self.trace.hover.put(CaptionTarget::Turn(turn), false);
        self.trace.choice.show();
        if pane == Showing::Show {
            self.show_turn_page(turn, cx);
        } else {
            self.hold_turn_page(turn);
        }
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

    /// `esc` on the plane (`agent::ladder::canvas`): the pane closes (the
    /// keyboard stays on the plane), else the choice is cleared, else the
    /// conversation's ladder answers (a question with its safe choice, a
    /// turn that runs stops), else the chat comes back. Whether it did
    /// anything.
    fn trace_escape(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        use agent::ladder::{canvas, Canvas, CanvasRung};
        let rung = canvas(Canvas {
            marked: self.trace.strip.range().is_some(),
            detail: self.pane_open() && !self.pane_run_waits(),
            chosen: self.trace.choice.any(),
            conversation: self.ladder_escape(false, cx),
        });
        match rung {
            // The span marked on the timeline; the plane stays where it is.
            CanvasRung::Unmark => self.trace.strip.unmark(),
            // One level of the pane, as the composer's `esc` closes it (a
            // dialog, a question or a menu in it, its search, then the pane),
            // and the plane keeps the keyboard.
            CanvasRung::Detail => {
                self.close_pane_top(window, cx);
                self.trace_takes_keys(window, cx);
            }
            // The choice alone: the pane, closed by the rung before, keeps
            // the stop it shows.
            CanvasRung::Unchoose => {
                self.trace.choose(None);
                self.trace.choose_turn(None);
                self.trace.hover.hide();
            }
            // A confirmation waiting is answered by its own card: the key
            // is spent on the plane and leaves nothing, as in the composer.
            CanvasRung::Conversation(agent::ladder::Rung::Keep) => {}
            CanvasRung::Conversation(_) => {
                self.escape(window, cx);
            }
            CanvasRung::Leave => {
                self.set_view(CentreColumn::Chat, cx);
                self.composer_takes_keyboard(window, cx);
            }
        }
        cx.notify();
        true
    }

    /// A key on the plane while it has the keyboard: `=` (or `+`) a step
    /// nearer, `-` a step farther, `0` Fit; the arrows move the choice;
    /// `enter` opens the node chosen in the pane (at Far it fits the turn
    /// chosen); `/` is the `Search nodes` field; `esc` walks the plane's
    /// ladder. A key with `⌘`, `⌃` or `⌥` is the window's (`⌘=` is the
    /// text's size), never the plane's; while the search field has the
    /// keyboard, every key is its.
    pub(super) fn trace_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let keystroke = &event.keystroke;
        let modifiers = keystroke.modifiers;
        if modifiers.control
            || modifiers.alt
            || modifiers.platform
            || self.trace_find_focused(window, cx)
        {
            return;
        }
        let Some(key) = keymap::trace_key(keystroke) else {
            return;
        };
        match key {
            TraceKey::Nearer => self.zoom_trace(Toward::Nearer, None, cx),
            TraceKey::Farther => self.zoom_trace(Toward::Farther, None, cx),
            TraceKey::Fit => self.fit_trace(None, cx),
            TraceKey::Up => self.trace_move(Dir::Up, cx),
            TraceKey::Down => self.trace_move(Dir::Down, cx),
            TraceKey::Left => self.trace_move(Dir::Left, cx),
            TraceKey::Right => self.trace_move(Dir::Right, cx),
            TraceKey::Enter
                if self.trace.zoom == Zoom::Far && self.trace.marked_turn().is_some() =>
            {
                let turn = self.trace.marked_turn();
                self.fit_trace(turn, cx);
            }
            TraceKey::Enter => {
                // Nothing chosen: nothing to open, and the key is still the
                // plane's.
                let replaces = self.pane_replaces_plane();
                self.open_chosen_stop(replaces, window, cx);
            }
            TraceKey::Find => self.focus_trace_find(window, cx),
            TraceKey::Escape => {
                if !self.trace_escape(window, cx) {
                    return;
                }
            }
        }
        cx.stop_propagation();
    }

    /// The `Search nodes` field, made the first time the plane draws it.
    fn ensure_trace_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.trace.find.is_some() {
            return;
        }
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Search nodes"));
        let events = cx.subscribe_in(
            &input,
            window,
            |session_view, input, event: &InputEvent, _, cx| match event {
                InputEvent::Change => {
                    let query = input.read(cx).value().to_string();
                    session_view.search_trace(query, cx);
                }
                InputEvent::PressEnter { .. } => session_view.next_hit(cx),
                _ => {}
            },
        );
        self.trace.find = Some(PlaneFind {
            input,
            search: Search::default(),
            hits: None,
            _events: events,
        });
    }

    /// `/` on the plane: the keyboard in its search field.
    fn focus_trace_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ensure_trace_find(window, cx);
        if let Some(find) = &self.trace.find {
            find.input.update(cx, |state, cx| state.focus(window, cx));
        }
        cx.notify();
    }

    /// Whether the plane's search field has the keyboard.
    fn trace_find_focused(&self, window: &Window, cx: &gpui_kit::App) -> bool {
        use gpui_kit::Focusable as _;
        self.trace
            .find
            .as_ref()
            .is_some_and(|find| find.input.read(cx).focus_handle(cx).is_focused(window))
    }

    /// `esc` in the search field: it is cleared and the plane has the
    /// keyboard again.
    fn close_trace_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(find) = self.trace.find.as_mut() {
            find.search = Search::default();
            find.input
                .update(cx, |state, cx| state.set_value("", window, cx));
        }
        self.trace_takes_keys(window, cx);
        cx.notify();
    }

    /// The nodes the search finds, in every turn, in reading order.
    fn trace_hits(&mut self) -> Rc<Vec<NodeId>> {
        let Some(find) = self.trace.find.as_ref() else {
            return Rc::default();
        };
        let query = find.search.query.to_string();
        if let Some((of, hits)) = &find.hits {
            if *of == query {
                return hits.clone();
            }
        }
        let hits: Rc<Vec<NodeId>> = Rc::new(
            self.trace
                .placing
                .drawn()
                .map(|drawn| {
                    drawn
                        .turns
                        .iter()
                        .flat_map(|turn| turn.find(&query))
                        .collect()
                })
                .unwrap_or_default(),
        );
        if let Some(find) = self.trace.find.as_mut() {
            find.hits = Some((query, hits.clone()));
        }
        hits
    }

    /// The words typed changed: the plane goes to the first hit.
    fn search_trace(&mut self, query: String, cx: &mut Context<Self>) {
        if let Some(find) = self.trace.find.as_mut() {
            find.search.query = agent::field::TextField::new(query);
            find.search.current = 0;
        }
        self.go_to_trace_hit(cx);
    }

    /// `enter` in the search field: the next hit, the last round to the
    /// first; for a scripted window too.
    pub fn next_trace_hit(&mut self, cx: &mut Context<Self>) {
        self.next_hit(cx);
    }

    fn next_hit(&mut self, cx: &mut Context<Self>) {
        let found = self.trace_hits().len();
        if let Some(find) = self.trace.find.as_mut() {
            find.search.advance(found);
        }
        self.go_to_trace_hit(cx);
    }

    /// The hit the search is on is chosen, its caption shows (at Far its
    /// turn's, whose block comes into view) and it comes into view; with the
    /// pane open beside the plane, the pane shows it.
    fn go_to_trace_hit(&mut self, cx: &mut Context<Self>) {
        let hits = self.trace_hits();
        let current = self
            .trace
            .find
            .as_ref()
            .map_or(0, |find| find.search.current);
        if let Some(stop) = hits
            .get(current)
            .copied()
            .and_then(|id| self.trace.stop_of(id))
        {
            let choosing = Choosing {
                pane: self.beside_or_keep(),
                caption: true,
                rail: true,
            };
            self.choose_stop(&stop, choosing, None, cx);
        }
        cx.notify();
    }

    /// Where the search is among its hits: nothing while empty, `no
    /// matches`, `2 of 5`.
    fn trace_find_place(&mut self) -> Option<String> {
        let holds = self
            .trace
            .find
            .as_ref()?
            .search
            .query
            .chars()
            .next()
            .is_some();
        if !holds {
            return None;
        }
        let found = self.trace_hits().len();
        self.trace
            .find
            .as_ref()
            .map(|find| find.search.place(found))
    }

    /// Type `query` into the plane's search field, for a scripted window.
    pub fn search_trace_for(&mut self, query: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.ensure_trace_find(window, cx);
        if let Some(find) = &self.trace.find {
            find.input.update(cx, |state, cx| {
                state.set_value(query.to_string(), window, cx);
            });
        }
        self.search_trace(query.to_string(), cx);
    }

    /// The wheel on the plane: with `⌘` held, a step of zoom for a throw that
    /// goes far enough, about the pointer's turn; without, a pan.
    fn trace_wheel(&mut self, event: &ScrollWheelEvent, cx: &mut Context<Self>) {
        let delta = event.delta.pixel_delta(px(16.));
        let (dx, dy) = (delta.x.as_f32(), delta.y.as_f32());
        // A trackpad ends its gesture with an event that moves nothing: it
        // is no pan, and the plane keeps following.
        if event.touch_phase == TouchPhase::Started {
            self.trace.gestures.reset_wheel();
        }
        if dx == 0. && dy == 0. {
            return;
        }
        if event.modifiers.platform {
            let now = std::time::Instant::now();
            if let Some(toward) = self.trace.gestures.wheel(dy, zoom::WHEEL_STEP, now) {
                let at_y = event.position.y.as_f32() - self.trace.placing.origin().1;
                self.zoom_trace(toward, Some(at_y), cx);
            }
            return;
        }
        self.trace.gestures.reset_wheel();
        self.trace.pan_by(dx, dy);
        cx.notify();
    }

    /// A pinch on the plane: a step of zoom for each threshold crossed,
    /// about the pointer's turn.
    fn trace_pinch(&mut self, event: &PinchEvent, cx: &mut Context<Self>) {
        if event.phase == TouchPhase::Started {
            self.trace.gestures.reset_pinch();
        }
        if let Some(toward) = self.trace.gestures.pinch(event.delta, zoom::PINCH_STEP) {
            let at_y = event.position.y.as_f32() - self.trace.placing.origin().1;
            self.zoom_trace(toward, Some(at_y), cx);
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
