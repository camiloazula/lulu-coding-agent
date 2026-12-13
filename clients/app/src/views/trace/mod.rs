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
//!   pinch or `⌘` with the wheel into steps.
//!
//! - [`timeline`] draws the strip across the plane's top, the session by
//!   time: a window on it marks what of the plane is in view, and a drag of
//!   it, or a press on a bar, moves the plane. It takes the place the turn
//!   rail has in the conversation.
//!
//! The state is the session's own ([`TraceState`], one per `Workspace`): which
//! view is on, the zoom step, where the plane is, whether it follows the
//! turn, the node or the turn chosen. Only this view reads the trace, so the
//! transcript pays nothing for it, and only what is on screen is built.
//!
//! - [`caption`] draws the caption a node shows when the pointer rests on
//!   it or the keyboard arrives on it, and the plane's `Search nodes` field.
//!
//! Reading a node is the pane's Steps tab (`pane::page`): a node chosen opens
//! there, its step or its page, with the SDK's facts over it. The node
//! chosen here and the stop the pane shows are one selection, set in one
//! place (`pane::walk`, `Workspace::choose_stop`), whatever chose it.

mod caption;
pub mod geometry;
mod ground;
pub mod lanes;
mod node;
pub mod timeline;
pub mod zoom;

use std::cell::Cell;
use std::rc::Rc;

use agent::turn::detail::Search;
use agent::turn::trace::{NodeId, Outcome, Stop, TraceTurn};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::v_flex;
use gpui_kit::{
    div, px, relative, AppContext as _, Context, Entity, FocusHandle, InteractiveElement as _,
    IntoElement, KeyDownEvent, ModifiersChangedEvent, MouseButton, ParentElement as _, PinchEvent,
    ScrollWheelEvent, Styled as _, Subscription, Task, TestSupportExt as _, TouchPhase, Window,
};

pub(in crate::views) use self::caption::card_look;
use self::geometry::{Anchor, Dir, Metrics, Pan, Plane, Shown, TurnLayout, Zoom};
pub(super) use self::node::tile;
use self::zoom::{Gesture, Toward};
use super::pane::{Choosing, Showing, StepKey};
use super::Workspace;
use crate::conversation::Conversation;
use crate::keymap;
use crate::theme::{tokens, TextSize};

/// What the centre column shows: the conversation, or its trace.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum View {
    #[default]
    Chat,
    Trace,
}

impl View {
    /// Its name, in the strip's switch and its tooltip.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Chat => "Chat",
            Self::Trace => "Trace",
        }
    }
}

/// How far a press may move and still be a click, not a pan.
const CLICK_SLOP: f32 = 4.;

/// How far past the view what is built reaches, each way: a pan of a few
/// pixels shows nothing that was not built.
const BUILT_PAST: f32 = 64.;

/// A press on the plane, held: where it was, where the plane was, and
/// whether it began on a node (a press there that does not move chooses the
/// node; one that moves pans, as on the ground).
#[derive(Debug, Clone, Copy, PartialEq)]
struct Hold {
    from: (f32, f32),
    pan: Pan,
    moved: bool,
    on_node: bool,
}

/// How the plane was last placed: what a new size places it by again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Placed {
    /// Where it opens.
    Opened,
    /// Following the turn.
    Followed,
    /// Where the reader moved it, or a turn it was asked to show: it stays,
    /// held in view.
    Moved,
}

/// Where the plane goes at the next frame, once it is laid out at the step
/// just taken.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Pending {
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
pub enum Target {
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
struct Drawn {
    turns: Vec<Rc<TraceTurn>>,
    plane: Rc<Plane>,
    metrics: Metrics,
}

/// How many steps' layouts of the turns that ended are kept: every step,
/// at one text size.
const KEPT_STEPS: usize = 3;

/// The session's Trace view: which view is on, where the plane is, the node
/// chosen. Everything here goes with the session ([`Self::reset`]).
pub struct TraceState {
    view: View,
    zoom: Zoom,
    /// Where the plane is; `None` until it is first drawn, when it opens on
    /// the last turn ([`geometry::opening`]).
    pan: Option<Pan>,
    /// The plane brings the newest of the turn into view when it leaves it,
    /// until the reader moves it; sending a message follows again.
    following: bool,
    chosen: Option<NodeId>,
    /// The stop chosen: the node chosen, or one that rides in it (a call in
    /// its fold, a thought's piece carried on in a request), which its caption names.
    stop: Option<NodeId>,
    /// The turn of the node chosen, kept as it is chosen.
    chosen_in: Option<usize>,
    /// A turn chosen by its frame at Far.
    chosen_turn: Option<usize>,
    hold: Option<Hold>,
    /// A turn to bring into view at the next frame (a search hit).
    reveal: Option<usize>,
    /// Where to place the plane at the next frame, after a step of zoom.
    pending: Option<Pending>,
    /// The `Follow` chip was pressed: the newest comes into view at the
    /// next frame.
    follow_now: bool,
    /// A `⌘` and wheel, and a pinch, on their way to a step.
    wheel: Gesture,
    pinch: Gesture,
    /// The size the plane was last drawn at: what a pan keeps the session
    /// in, and what following measures against.
    seen: Rc<Cell<Option<geometry::View>>>,
    /// Where the plane's top left was in the window when it was last drawn:
    /// what a pointer's place is read from.
    origin: Rc<Cell<(f32, f32)>>,
    /// The size the plane was last placed in.
    placed_in: Option<geometry::View>,
    /// How the plane was last placed.
    placed: Placed,
    /// Where the newest turn's foot was when the plane was last placed: a
    /// foot that moved down is a node that came.
    foot_seen: Option<f32>,
    drawn: Option<Drawn>,
    /// The turns that ended, from the first: read once.
    kept: Vec<Rc<TraceTurn>>,
    /// Their layouts at each of the last few sizes, the latest first.
    layouts: Vec<(Metrics, Vec<Rc<TurnLayout>>)>,
    /// The turns that ended stacked down the plane, at a size and for how
    /// many turns: the plane is these and the turns that run under them.
    prefix: Option<(Metrics, usize, Rc<Plane>)>,
    /// The conversation moved on: read the trace again.
    stale: bool,
    /// The plane's keyboard: its zoom, Fit, arrow, `enter`, `/` and `esc`
    /// keys while it has it.
    keys: Option<FocusHandle>,
    /// The caption shown, on a node or a turn's block.
    caption: Option<Target>,
    /// What the pointer rests on, and the wait before its caption shows.
    hovered: Option<Target>,
    hover_wait: Option<Task<()>>,
    /// The caption was put up by the pointer resting on its node: only the
    /// pointer leaving puts that one away (a key, or a search hit, put up
    /// the others).
    caption_by_pointer: bool,
    /// How tall the caption was drawn, and for what: what it is held in
    /// the plane by.
    caption_h: Rc<Cell<Option<(Target, f32)>>>,
    /// Bring the node (or the turn) chosen into view at the next frame: a
    /// key or a search hit chose it.
    show_chosen: bool,
    /// The plane's `Search nodes` field, made the first time it is drawn.
    find: Option<PlaneFind>,
    /// The timeline over the plane: its lanes and a drag of its window.
    strip: timeline::Strip,
}

impl Default for TraceState {
    fn default() -> Self {
        Self::new()
    }
}

impl TraceState {
    /// On the chat, nothing read.
    #[must_use]
    pub fn new() -> Self {
        Self {
            view: View::Chat,
            zoom: Zoom::Near,
            pan: None,
            following: true,
            chosen: None,
            stop: None,
            chosen_in: None,
            chosen_turn: None,
            hold: None,
            reveal: None,
            pending: None,
            follow_now: false,
            wheel: Gesture::default(),
            pinch: Gesture::default(),
            seen: Rc::new(Cell::new(None)),
            origin: Rc::new(Cell::new((0., 0.))),
            placed_in: None,
            placed: Placed::Opened,
            foot_seen: None,
            drawn: None,
            kept: Vec::new(),
            layouts: Vec::new(),
            prefix: None,
            stale: true,
            keys: None,
            caption: None,
            hovered: None,
            hover_wait: None,
            caption_by_pointer: false,
            caption_h: Rc::new(Cell::new(None)),
            show_chosen: false,
            find: None,
            strip: timeline::Strip::default(),
        }
    }

    /// The view that is on.
    #[must_use]
    pub const fn view(&self) -> View {
        self.view
    }

    /// Put `view` on. Coming to the trace, the plane opens again on the last
    /// turn and follows it, or, with a stop chosen (a step opened from the
    /// conversation), brings that stop into view.
    pub fn set_view(&mut self, view: View) {
        if view == View::Trace && self.view != View::Trace {
            self.pan = None;
            self.following = true;
            self.hold = None;
            self.pending = None;
            self.stale = true;
            self.show_chosen = self.chosen.is_some() || self.chosen_turn.is_some();
        }
        self.hide_caption();
        self.view = view;
    }

    /// The other view.
    pub fn toggle(&mut self) {
        self.set_view(match self.view {
            View::Chat => View::Trace,
            View::Trace => View::Chat,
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
        self.chosen
    }

    /// The stop chosen, if any: the node chosen, or one that rides in it.
    #[must_use]
    pub const fn stop(&self) -> Option<NodeId> {
        self.stop
    }

    /// The turn marked (from 0): the one of the node chosen, else the turn
    /// chosen by its frame at Far.
    #[must_use]
    pub const fn marked_turn(&self) -> Option<usize> {
        match (self.chosen, self.chosen_in) {
            (Some(_), Some(turn)) => Some(turn),
            _ => self.chosen_turn,
        }
    }

    /// The turn that holds node `id`: where the plane draws it, else (at
    /// Far, where it draws no node) the turn that has it.
    fn turn_of(&self, id: NodeId) -> Option<usize> {
        let drawn = self.drawn.as_ref()?;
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
        self.drawn.as_ref()?.turns.get(at).cloned()
    }

    /// The caption shown, if any.
    #[must_use]
    pub const fn caption(&self) -> Option<Target> {
        self.caption
    }

    /// The caption goes (a press, a pan, a zoom), and the wait for one.
    fn hide_caption(&mut self) {
        self.caption = None;
        self.hover_wait = None;
        // What the pointer rests on is heard again from its next move: a
        // node unmounted (culled, the view changed) never says it was left.
        self.hovered = None;
    }

    /// Put up the caption of `target` now, by the pointer or not.
    fn put_caption(&mut self, target: Target, by_pointer: bool) {
        self.hover_wait = None;
        self.caption = Some(target);
        self.caption_by_pointer = by_pointer;
    }

    /// The stop of node `id` as last read: what a choice of it opens in the
    /// pane (`TraceTurn::opens`) and the card drawn for it.
    #[must_use]
    pub fn stop_of(&self, id: NodeId) -> Option<Stop> {
        let turn = self.turn_of(id)?;
        let read = self.drawn.as_ref()?.turns.get(turn)?;
        read.stop(read.node(id)?)
    }

    /// The card a caption of `id` stands beside on `plane`: its own, or for
    /// the stop chosen that rides in a card (a folded call), the
    /// node chosen.
    fn anchor(&self, plane: &Plane, id: NodeId) -> Option<NodeId> {
        if plane.rect_of(id).is_some() {
            return Some(id);
        }
        self.chosen
            .filter(|chosen| self.stop == Some(id) && plane.rect_of(*chosen).is_some())
    }

    /// The plane as last laid out, for a test to find a node on it.
    #[must_use]
    pub fn plane(&self) -> Option<Rc<Plane>> {
        self.drawn.as_ref().map(|drawn| drawn.plane.clone())
    }

    /// The trace's turns as last read.
    #[must_use]
    pub fn turns(&self) -> Vec<Rc<TraceTurn>> {
        self.drawn
            .as_ref()
            .map(|drawn| drawn.turns.clone())
            .unwrap_or_default()
    }

    /// What of the plane was on screen when it was last drawn: what is built.
    #[must_use]
    pub fn shown(&self) -> Option<Shown> {
        let (drawn, pan, view) = (self.drawn.as_ref()?, self.pan?, self.seen.get()?);
        Some(drawn.plane.shown(geometry::visible(pan, view), BUILT_PAST))
    }

    /// The trace as last read is the conversation's as it is now: nothing
    /// came since.
    #[must_use]
    pub(in crate::views) const fn is_current(&self) -> bool {
        !self.stale
    }

    /// The conversation moved on: read it again. The plane moves only if
    /// what came is a node out of view.
    pub fn touch(&mut self) {
        self.stale = true;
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
            seen: self.seen.clone(),
            origin: self.origin.clone(),
            keys: self.keys.take(),
            ..Self::new()
        };
    }

    /// Choose `id`, or nothing.
    pub fn choose(&mut self, id: Option<NodeId>) {
        self.chosen = id;
        self.stop = id;
        self.chosen_in = id.and_then(|id| self.turn_of(id));
        self.chosen_turn = None;
    }

    /// Choose `stop`: its card is the node chosen, and it comes into the
    /// safe part of the view at the next frame; with `caption`, the caption
    /// names the stop itself beside its card (at Far, its turn's).
    /// [`Workspace::choose_stop`] is the one caller.
    pub(in crate::views) fn choose_stop(&mut self, stop: &Stop, caption: bool) {
        self.chosen = Some(stop.drawn_as);
        self.stop = Some(stop.node);
        self.chosen_in = Some(stop.turn);
        self.chosen_turn = None;
        self.show_chosen = true;
        if caption {
            let target = if self.zoom.draws_nodes() {
                Target::Node(stop.node)
            } else {
                Target::Turn(stop.turn)
            };
            self.put_caption(target, false);
        } else {
            self.hide_caption();
        }
    }

    /// Choose turn `turn` (from 0) by its frame, or nothing.
    pub fn choose_turn(&mut self, turn: Option<usize>) {
        self.chosen_turn = turn;
        self.chosen = None;
        self.stop = None;
    }

    /// One step of zoom `toward`, keeping the place `at_y` down the view
    /// (its middle when `None`): the turn there stays there, at the same
    /// share of its height. Nothing at an end of the steps. Whether it
    /// stepped.
    pub fn step_zoom(&mut self, toward: Toward, at_y: Option<f32>) -> bool {
        let Some(next) = toward.from(self.zoom) else {
            return false;
        };
        let anchor = match (&self.drawn, self.pan, self.seen.get()) {
            (Some(drawn), Some(pan), Some(view)) => {
                geometry::anchor_at(&drawn.plane, pan, at_y.unwrap_or(view.h / 2.))
            }
            _ => None,
        };
        self.zoom = next;
        self.pending = anchor.map(Pending::Keep);
        self.hold = None;
        self.hide_caption();
        true
    }

    /// Fit turn `turn` (from 0), else the turn marked, else the one in the
    /// middle of the view: at Near when it fits there, else at Mid, in the
    /// middle of the view. The text is `size`.
    pub fn fit(&mut self, turn: Option<usize>, size: TextSize) {
        let (Some(drawn), Some(view)) = (&self.drawn, self.seen.get()) else {
            return;
        };
        let middle = self
            .pan
            .and_then(|pan| drawn.plane.frame_at(view.h / 2. - pan.y));
        let Some(turn) = turn.or_else(|| self.marked_turn()).or(middle) else {
            return;
        };
        let Some(read) = drawn.turns.get(turn) else {
            return;
        };
        let near = Metrics::at(Zoom::Near, size);
        let frame = geometry::lay_out_turn(turn, read, &near).frame;
        self.zoom = geometry::fit_step(frame, geometry::fit_room(view, &near));
        self.pending = Some(Pending::Fit(turn));
        self.following = false;
        self.placed = Placed::Moved;
        self.hold = None;
        self.hide_caption();
    }

    /// The plane as it would be laid out at `metrics`: the turns read, from
    /// the layouts kept at that size (the turns that ended), the others laid
    /// out now.
    fn plane_at(&mut self, metrics: Metrics) -> Rc<Plane> {
        let Some(drawn) = &self.drawn else {
            return Rc::default();
        };
        if drawn.metrics == metrics {
            return drawn.plane.clone();
        }
        let turns = drawn.turns.clone();
        let ended = self.kept.len();
        let cache = self.layouts_at(metrics);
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
        let Some(view) = self.seen.get() else {
            return;
        };
        let mut chosen = None;
        for zoom in Zoom::ALL {
            let metrics = Metrics::at(zoom, size);
            let plane = self.plane_at(metrics);
            let (top, foot) = span(&plane);
            let room = geometry::fit_room(view, &metrics).h;
            chosen = Some((zoom, top, foot));
            if foot - top <= room {
                break;
            }
        }
        let Some((zoom, top, foot)) = chosen else {
            return;
        };
        self.zoom = zoom;
        self.pending = Some(Pending::Span(top, foot));
        self.following = false;
        self.placed = Placed::Moved;
        self.hold = None;
        self.hide_caption();
    }

    /// Move the plane by `dx` across and `dy` down, as far as it may go:
    /// the reader moved it, so it no longer follows.
    pub fn pan_by(&mut self, dx: f32, dy: f32) {
        self.hide_caption();
        let pan = self.pan.unwrap_or_default();
        self.place(Pan {
            x: pan.x + dx,
            y: pan.y + dy,
        });
        self.following = false;
        self.placed = Placed::Moved;
    }

    /// The plane at `pan`, held in view.
    fn place(&mut self, pan: Pan) {
        let (bounds, view) = (
            self.drawn.as_ref().map(|drawn| drawn.plane.bounds),
            self.seen.get(),
        );
        self.pan = Some(match (bounds, view) {
            (Some(bounds), Some(view)) => geometry::clamp(pan, bounds, view),
            _ => pan,
        });
    }

    /// A press at `at` (window pixels), on a node or on the ground.
    fn press(&mut self, at: (f32, f32), on_node: bool) {
        self.hide_caption();
        self.hold = Some(Hold {
            from: at,
            pan: self.pan.unwrap_or_default(),
            moved: false,
            on_node,
        });
    }

    /// Whether a press on the plane is held (a pan, or a click on its way).
    #[must_use]
    pub(in crate::views) const fn is_held(&self) -> bool {
        self.hold.is_some()
    }

    /// Whether the press held has moved the plane: its release is no click.
    #[must_use]
    pub fn is_panning(&self) -> bool {
        self.hold.is_some_and(|hold| hold.moved)
    }

    /// The pointer moved to `at` with the press held: past the slop, the
    /// plane goes with it. Whether anything moved.
    fn drag(&mut self, at: (f32, f32)) -> bool {
        let Some(mut hold) = self.hold else {
            return false;
        };
        let (dx, dy) = (at.0 - hold.from.0, at.1 - hold.from.1);
        if !hold.moved && dx.abs() + dy.abs() <= CLICK_SLOP {
            return false;
        }
        hold.moved = true;
        self.hold = Some(hold);
        self.hide_caption();
        self.place(Pan {
            x: hold.pan.x + dx,
            y: hold.pan.y + dy,
        });
        self.following = false;
        self.placed = Placed::Moved;
        true
    }

    /// The press is let go: a press on the ground that did not move was a
    /// click there, which chooses nothing. Whether it was that click.
    fn release(&mut self) -> bool {
        match self.hold.take() {
            Some(hold) if !hold.moved && !hold.on_node => {
                self.chosen = None;
                self.stop = None;
                self.chosen_turn = None;
                self.chosen_in = None;
                true
            }
            _ => false,
        }
    }

    /// The layouts kept at `metrics`, made the latest.
    fn layouts_at(&mut self, metrics: Metrics) -> &mut Vec<Rc<TurnLayout>> {
        match self.layouts.iter().position(|(at, _)| *at == metrics) {
            Some(0) => {}
            Some(found) => {
                let entry = self.layouts.remove(found);
                self.layouts.insert(0, entry);
            }
            None => {
                self.layouts.insert(0, (metrics, Vec::new()));
                self.layouts.truncate(KEPT_STEPS);
            }
        }
        &mut self.layouts[0].1
    }

    /// Read the trace again when it changed, or while a turn runs (its
    /// times move), and lay it out at the zoom step for text of `size`. A
    /// turn that ended is read once and kept, and laid out once at each step
    /// and kept; only the others are read and laid out again.
    fn sync(&mut self, conversation: &Conversation, running: bool, size: TextSize) {
        let metrics = Metrics::at(self.zoom, size);
        let current = self
            .drawn
            .as_ref()
            .is_some_and(|drawn| drawn.metrics == metrics);
        if current && !self.stale && !running {
            return;
        }
        let count = conversation.turn_count();
        if self.kept.len() > count {
            self.kept.clear();
            self.layouts.clear();
            self.prefix = None;
        }
        let mut turns = Vec::with_capacity(count);
        let mut layouts = Vec::with_capacity(count);
        for at in 0..count {
            let turn = if let Some(kept) = self.kept.get(at) {
                kept.clone()
            } else {
                let Some(turn) = conversation.trace_turn(at) else {
                    break;
                };
                let turn = Rc::new(turn);
                if turn.outcome != Outcome::Running && self.kept.len() == at {
                    self.kept.push(turn.clone());
                }
                turn
            };
            let ended = at < self.kept.len();
            let cache = self.layouts_at(metrics);
            let layout = match cache.get(at) {
                Some(layout) if ended => layout.clone(),
                _ => {
                    let layout = Rc::new(geometry::lay_out_turn(at, &turn, &metrics));
                    if ended && cache.len() == at {
                        cache.push(layout.clone());
                    }
                    layout
                }
            };
            turns.push(turn);
            layouts.push(layout);
        }
        // The turns that ended stacked once and kept; the others under them.
        let ended = self.kept.len().min(layouts.len());
        let prefix = match &self.prefix {
            Some((at, count, plane)) if *at == metrics && *count == ended => plane.clone(),
            _ => {
                let plane = Rc::new(geometry::assemble(
                    layouts[..ended]
                        .iter()
                        .zip(&turns)
                        .map(|(layout, turn)| (layout.as_ref(), turn.saved)),
                    &metrics,
                ));
                self.prefix = Some((metrics, ended, plane.clone()));
                plane
            }
        };
        let plane = if ended == layouts.len() {
            prefix
        } else {
            let mut plane = (*prefix).clone();
            for (layout, turn) in layouts[ended..].iter().zip(&turns[ended..]) {
                plane.push_turn(layout, turn.saved, &metrics);
            }
            Rc::new(plane)
        };
        // A node chosen that is no longer drawn is no longer chosen: the
        // stop goes with it when it is taken back, and is chosen by the card
        // it now rides in when that is drawn (a call folded when a sixth
        // came). At Far no node is drawn, and the choice stays with its turn
        // marked.
        if self.zoom.draws_nodes() && self.chosen.is_some_and(|id| plane.rect_of(id).is_none()) {
            let again = self.stop.zip(self.chosen_in).and_then(|(id, turn)| {
                let read = turns.get(turn)?;
                let drawn = read.drawn_as(read.node(id)?);
                plane.rect_of(drawn).map(|_| drawn)
            });
            self.chosen = again;
            if again.is_none() {
                self.stop = None;
                self.chosen_in = None;
            }
        }
        // So is a caption on it: the node, or its turn's block, is gone.
        let gone = match self.caption {
            Some(Target::Node(id)) => !self.zoom.draws_nodes() || self.anchor(&plane, id).is_none(),
            Some(Target::Turn(turn)) => self.zoom.draws_nodes() || turn >= plane.frames.len(),
            None => false,
        };
        if gone {
            self.hide_caption();
        }
        self.drawn = Some(Drawn {
            turns,
            plane,
            metrics,
        });
        // The search finds its hits again in what was read.
        if let Some(find) = self.find.as_mut() {
            find.hits = None;
        }
        self.stale = false;
    }

    /// Where the plane is drawn this frame, in a view of `view`. It opens on
    /// the last turn; at a new size it is placed again as it was placed,
    /// keeping a chosen node where it was on screen; after a step of zoom it
    /// keeps the reader's place (or shows the whole session, when it all
    /// fits), or shows the turn fitted; it shows a turn
    /// asked for; and while it follows it moves only when a node came out of
    /// view, just far enough to show it. It always stays in view.
    fn settle(&mut self, view: geometry::View) -> Pan {
        let Some(drawn) = &self.drawn else {
            return Pan::default();
        };
        let (plane, metrics) = (drawn.plane.clone(), drawn.metrics);
        // Content is placed clear of the controls at the top.
        let safe = geometry::Safe::of(&metrics, false);
        let before = self.placed_in.replace(view);
        let resized = before.is_some_and(|before| before != view);
        let foot = plane.foot();
        let mut pan = match self.pan {
            None => {
                self.placed = Placed::Opened;
                self.foot_seen = foot;
                geometry::opening(&plane, &metrics, view)
            }
            Some(pan) if resized => {
                let chosen = self.chosen.and_then(|id| plane.rect_of(id));
                match (before, chosen) {
                    // The column narrowed or widened (the pane opened or
                    // closed): the spine moved, the node chosen does not,
                    // unless where it was is not whole in the safe part of
                    // the column now (past its edge, under the rail); then
                    // it comes just inside.
                    (Some(before), Some(rect)) => geometry::keep_rect_in_view(
                        Pan {
                            x: pan.x + (before.w - view.w) / 2.,
                            y: pan.y,
                        },
                        rect,
                        view,
                        safe,
                    ),
                    _ if self.placed == Placed::Opened => geometry::opening(&plane, &metrics, view),
                    _ => pan,
                }
            }
            Some(pan) => pan,
        };
        // A step of zoom moved every foot: no node came by it.
        if let Some(pending) = self.pending.take() {
            let placed = match pending {
                // The whole session in view: all of it, from its top.
                Pending::Keep(_) if geometry::fits(&plane, &metrics, view) => {
                    Some(geometry::opening(&plane, &metrics, view))
                }
                Pending::Keep(anchor) => {
                    let chosen = self.chosen.and_then(|id| plane.rect_of(id));
                    geometry::anchored(&plane, anchor).map(|kept| match chosen {
                        Some(rect) => geometry::keep_rect_in_view(kept, rect, view, safe),
                        None => kept,
                    })
                }
                Pending::Fit(turn) => geometry::centring(&plane, &metrics, turn, view),
                Pending::Span(top, foot) => Some(geometry::spanning(&metrics, top, foot, view)),
            };
            if let Some(placed) = placed {
                pan = placed;
                if self.placed == Placed::Opened {
                    self.placed = Placed::Moved;
                }
                // Kept where the newest is out of view: the reader is
                // looking elsewhere, and a node that comes must not take
                // them away (the `Follow` chip brings them back).
                if !geometry::newest_in_view(geometry::clamp(pan, plane.bounds, view), &plane, view)
                {
                    self.following = false;
                    self.placed = Placed::Moved;
                }
            }
            self.foot_seen = foot;
        }
        if let Some(turn) = self.reveal.take() {
            if let Some(shown) = geometry::revealing(&plane, &metrics, turn) {
                pan = shown;
                self.following = false;
                self.placed = Placed::Moved;
            }
        }
        // A key or a search hit chose a node (or a turn at Far): it comes
        // just inside the view.
        if std::mem::take(&mut self.show_chosen) {
            let rect = match (self.chosen, self.chosen_turn) {
                // At Far a node chosen is shown by its turn's block.
                (Some(id), _) => plane.rect_of(id).or_else(|| {
                    let turn = self.chosen_in?;
                    plane
                        .frames
                        .iter()
                        .find(|frame| frame.turn == turn)
                        .map(|frame| frame.rect)
                }),
                (None, Some(turn)) => plane
                    .frames
                    .iter()
                    .find(|frame| frame.turn == turn)
                    .map(|frame| frame.rect),
                (None, None) => None,
            };
            if let Some(rect) = rect {
                let kept = geometry::keep_rect_in_view(pan, rect, view, safe);
                if kept != pan {
                    pan = kept;
                    self.following = false;
                    self.placed = Placed::Moved;
                }
            }
        }
        if std::mem::take(&mut self.follow_now) {
            pan = geometry::follow_now(pan, &plane, &metrics, view);
            self.following = true;
            self.placed = Placed::Followed;
        }
        let came = match (foot, self.foot_seen) {
            (Some(foot), Some(seen)) => foot > seen + 0.5,
            (Some(_), None) => true,
            _ => false,
        };
        let replace = resized && self.placed == Placed::Followed;
        if self.following && self.hold.is_none() && (came || replace) {
            let moved = geometry::follow(pan, &plane, &metrics, view);
            if moved != pan {
                pan = moved;
                self.placed = Placed::Followed;
            }
        }
        self.foot_seen = foot;
        let pan = geometry::clamp(pan, plane.bounds, view);
        self.pan = Some(pan);
        pan
    }

    /// Whether the `Follow` chip shows: a turn runs, the plane does not
    /// follow it, and its newest is out of view.
    fn wants_follow(&self, running: bool, pan: Pan, view: geometry::View) -> bool {
        running
            && !self.following
            && self
                .drawn
                .as_ref()
                .is_some_and(|drawn| !geometry::newest_in_view(pan, &drawn.plane, view))
    }
}

impl Workspace {
    /// The view the centre column shows.
    #[must_use]
    pub fn view(&self) -> View {
        self.trace.view()
    }

    /// The session's Trace view, as it stands.
    #[must_use]
    pub fn trace_state(&self) -> &TraceState {
        &self.trace
    }

    /// Put `view` on in the centre column.
    pub fn set_view(&mut self, view: View, cx: &mut Context<Self>) {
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
        if self.trace.hold.is_none() {
            return;
        }
        if event.pressed_button != Some(MouseButton::Left) {
            self.trace.hold = None;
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
            .stop
            .and_then(|id| self.trace.stop_of(id))
            .or_else(|| self.trace.chosen.and_then(|id| self.trace.stop_of(id)))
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
        self.trace.hide_caption();
        if replaces {
            self.trace.put_caption(Target::Turn(turn), false);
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
    pub(super) fn trace_hover(&mut self, target: Target, on: bool, cx: &mut Context<Self>) {
        if on {
            if self.trace.hovered == Some(target) {
                return;
            }
            self.trace.hovered = Some(target);
            if self.trace.hold.is_some() || self.trace.caption == Some(target) {
                return;
            }
            self.trace.hover_wait = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(CAPTION_DELAY).await;
                let _ = this.update(cx, |ws, cx| {
                    if ws.trace.hovered == Some(target) && ws.trace.hold.is_none() {
                        ws.trace.put_caption(target, true);
                        cx.notify();
                    }
                });
            }));
        } else if self.trace.hovered == Some(target) {
            self.trace.hovered = None;
            self.trace.hover_wait = None;
            // Only a caption the pointer put up goes with it: gpui says a
            // resting pointer left after any key, and a caption a key or a
            // search hit put up must stay.
            if self.trace.caption == Some(target) && self.trace.caption_by_pointer {
                self.trace.caption = None;
                cx.notify();
            }
        }
    }

    /// Show the caption of `target` now, as the keyboard arriving on it
    /// does; for a scripted window too.
    pub fn show_trace_caption(&mut self, target: Target, cx: &mut Context<Self>) {
        self.trace.put_caption(target, false);
        cx.notify();
    }

    /// An arrow key on the plane: the choice moves `dir` (at Far, `↑↓`
    /// between turns), its caption shows, and it comes into view; with the
    /// pane open beside the plane, the pane shows the new stop at once
    /// (where it would take the plane's place, `enter` opens it). With
    /// nothing chosen, the card nearest the view's middle is chosen (at
    /// Far, the turn there).
    fn trace_move(&mut self, dir: Dir, cx: &mut Context<Self>) {
        let (Some(drawn), Some(view)) = (&self.trace.drawn, self.trace.seen.get()) else {
            return;
        };
        let pan = self.trace.pan.unwrap_or_default();
        let shown = geometry::visible(pan, view);
        let middle = geometry::Pt {
            x: shown.centre_x(),
            y: shown.y + shown.h / 2.,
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
            .chosen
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
        self.trace.put_caption(Target::Turn(turn), false);
        self.trace.show_chosen = true;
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
            chosen: self.trace.chosen.is_some() || self.trace.chosen_turn.is_some(),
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
                self.trace.hide_caption();
            }
            // A confirmation waiting is answered by its own card: the key
            // is spent on the plane and leaves nothing, as in the composer.
            CanvasRung::Conversation(agent::ladder::Rung::Keep) => {}
            CanvasRung::Conversation(_) => {
                self.escape(window, cx);
            }
            CanvasRung::Leave => {
                self.set_view(View::Chat, cx);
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
        match keystroke.key.as_str() {
            "=" | "+" => self.zoom_trace(Toward::Nearer, None, cx),
            "-" => self.zoom_trace(Toward::Farther, None, cx),
            "0" => self.fit_trace(None, cx),
            "up" => self.trace_move(Dir::Up, cx),
            "down" => self.trace_move(Dir::Down, cx),
            "left" => self.trace_move(Dir::Left, cx),
            "right" => self.trace_move(Dir::Right, cx),
            "enter" if self.trace.zoom == Zoom::Far && self.trace.marked_turn().is_some() => {
                let turn = self.trace.marked_turn();
                self.fit_trace(turn, cx);
            }
            "enter" => {
                // Nothing chosen: nothing to open, and the key is still the
                // plane's.
                let replaces = self.pane_replaces_plane();
                self.open_chosen_stop(replaces, window, cx);
            }
            "/" => self.focus_trace_find(window, cx),
            "escape" => {
                if !self.trace_escape(window, cx) {
                    return;
                }
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    /// The `Search nodes` field, made the first time the plane draws it.
    fn ensure_trace_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.trace.find.is_some() {
            return;
        }
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Search nodes"));
        let events =
            cx.subscribe_in(
                &input,
                window,
                |ws, input, event: &InputEvent, _, cx| match event {
                    InputEvent::Change => {
                        let query = input.read(cx).value().to_string();
                        ws.search_trace(query, cx);
                    }
                    InputEvent::PressEnter { .. } => ws.next_hit(cx),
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
                .drawn
                .as_ref()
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
            find.search.query = agent::field::Field::new(query);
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
            self.trace.wheel.reset();
        }
        if dx == 0. && dy == 0. {
            return;
        }
        if event.modifiers.platform {
            let now = std::time::Instant::now();
            if let Some(toward) = self.trace.wheel.add_once(dy, zoom::WHEEL_STEP, now) {
                let at_y = event.position.y.as_f32() - self.trace.origin.get().1;
                self.zoom_trace(toward, Some(at_y), cx);
            }
            return;
        }
        self.trace.wheel.reset();
        self.trace.pan_by(dx, dy);
        cx.notify();
    }

    /// A pinch on the plane: a step of zoom for each threshold crossed,
    /// about the pointer's turn.
    fn trace_pinch(&mut self, event: &PinchEvent, cx: &mut Context<Self>) {
        if event.phase == TouchPhase::Started {
            self.trace.pinch.reset();
        }
        if let Some(toward) = self.trace.pinch.add(event.delta, zoom::PINCH_STEP) {
            let at_y = event.position.y.as_f32() - self.trace.origin.get().1;
            self.zoom_trace(toward, Some(at_y), cx);
        }
    }

    /// The size the plane will be drawn at before it has been: the window
    /// less the sidebar, a pane beside it, the strip and room for the
    /// composer. The first frame measures it.
    fn plane_guess(&self, window: &Window) -> geometry::View {
        let size = window.viewport_size();
        let width = size.width.as_f32();
        let pane = if self.pane_beside() {
            self.pane_shown_width(width)
        } else {
            0.
        };
        geometry::View {
            w: (width - self.sidebar_width() - pane).max(1.),
            h: (size.height.as_f32() - 200.).max(1.),
        }
    }
}

/// The Trace view in the centre column: the plane, and under it the live
/// area the transcript has, so a question is answered from here too.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(super) fn render(
    ws: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> impl IntoElement {
    // The pane, beside, reads the steps from the transcript's frame.
    super::transcript::keep_current(ws, cx);
    let t = *tokens(cx);
    let running = ws.conversation.running();
    ws.trace.sync(&ws.conversation, running, t.size);
    let view = ws
        .trace
        .seen
        .get()
        .unwrap_or_else(|| ws.plane_guess(window));
    let pan = ws.trace.settle(view);
    let keys = ws
        .trace
        .keys
        .get_or_insert_with(|| cx.focus_handle())
        .clone();
    ws.ensure_trace_find(window, cx);
    let place = ws.trace_find_place();
    let live = super::transcript::live_area(ws, cx);
    let plane = match &ws.trace.drawn {
        Some(drawn) => plane(ws, drawn, (pan, view), running, keys, place, cx).into_any_element(),
        None => div().flex_1().into_any_element(),
    };
    // The timeline over the plane, in the place the conversation's turn
    // rail has.
    let strip = timeline::render(ws, cx);
    v_flex()
        .id("trace")
        .test_support()
        .flex_1()
        .min_h_0()
        // A drag on the timeline (its window, or a span being marked) goes
        // on over the plane.
        .on_mouse_move(
            cx.listener(|ws, event: &gpui_kit::MouseMoveEvent, window, cx| {
                if !ws.trace.strip.is_held() {
                    return;
                }
                if event.pressed_button == Some(MouseButton::Left) {
                    ws.drag_strip(event.position.x.as_f32(), cx);
                } else {
                    ws.release_strip(window, cx);
                }
            }),
        )
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(|ws, _, window, cx| ws.release_strip(window, cx)),
        )
        .children(strip)
        .child(plane)
        .children(live)
}

/// The plane: the ground and the edges painted, the frames and the nodes
/// over them, the ports over those, then the controls and the `Follow`
/// chip; a drag on the ground or the wheel moves it, a pinch or
/// `⌘` with the wheel zooms it. Only what meets the view is built.
#[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
#[expect(clippy::too_many_arguments, reason = "over the 6-parameter limit")]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn plane(
    ws: &Workspace,
    drawn: &Drawn,
    (pan, view): (Pan, geometry::View),
    running: bool,
    keys: FocusHandle,
    place: Option<String>,
    cx: &mut Context<Workspace>,
) -> impl IntoElement + gpui_kit::ParentElement {
    let t = *tokens(cx);
    let m = drawn.metrics;
    let marked = ws.trace.marked_turn();
    let look = node::Look {
        t,
        m,
        pan,
        tick: ws.ticker().tick(),
        chosen: ws.trace.chosen,
        view: cx.weak_entity(),
        workspace: ws.folder().to_path_buf(),
    };
    let turns = &drawn.turns;
    let plane = &drawn.plane;
    let shown = Rc::new(plane.shown(geometry::visible(pan, view), BUILT_PAST));
    let frames = shown.frames.iter().map(|at| {
        let frame = &plane.frames[*at];
        let turn = &turns[frame.turn];
        if m.zoom.draws_nodes() {
            node::frame(&look, turn, frame)
        } else {
            lanes::frame(&look, turn, frame, marked == Some(frame.turn))
        }
    });
    let cards = shown.nodes.iter().map(|at| {
        let placed = &plane.nodes[*at];
        let turn = &turns[placed.turn];
        node::card(&look, turn, &turn.nodes[placed.node], placed)
    });
    let waits = shown.waits.iter().map(|at| {
        let placed = &plane.waits[*at];
        node::wait(&look, &turns[placed.turn], placed)
    });
    let asides = shown.asides.iter().map(|at| {
        let placed = &plane.asides[*at];
        let turn = &turns[placed.turn];
        node::aside(&look, turn, &turn.nodes[placed.nodes[0]], placed)
    });
    let notice = shown
        .notices
        .iter()
        .map(|at| node::saved_notice(&look, plane.notices[*at]));
    // The plane's middle, across: everything is placed from it, so the spine
    // is in the middle of the column at every width without a measure.
    let anchor = div()
        .absolute()
        .top_0()
        .left(relative(0.5))
        .size_0()
        .children(frames)
        .children(notice)
        .children(cards)
        .children(waits)
        .children(asides);
    let ground = ground::Ground {
        plane: plane.clone(),
        shown: shown.clone(),
        t,
        m,
        pan,
        tick: ws.ticker().tick(),
        chosen: ws.trace.chosen,
    };
    let weak = cx.weak_entity();
    let follow = ws
        .trace
        .wants_follow(running, pan, view)
        .then(|| zoom::follow_chip(&m, &t, &weak));
    div()
        .id("trace-plane")
        .test_support()
        .key_context(keymap::TRACE)
        .track_focus(&keys)
        .on_key_down(cx.listener(|ws, event: &KeyDownEvent, window, cx| {
            ws.trace_key(event, window, cx);
        }))
        // `⌘` let go: a throw of the wheel with it held is over.
        .on_modifiers_changed(cx.listener(|ws, event: &ModifiersChangedEvent, _, _| {
            if !event.modifiers.platform {
                ws.trace.wheel.reset();
            }
        }))
        .relative()
        .flex_1()
        .min_h_0()
        .w_full()
        .overflow_hidden()
        .bg(t.bg)
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |ws, event: &gpui_kit::MouseDownEvent, window, cx| {
                ws.trace_takes_keys(window, cx);
                ws.trace.press(
                    (event.position.x.as_f32(), event.position.y.as_f32()),
                    false,
                );
                cx.notify();
            }),
        )
        .on_mouse_move(cx.listener(|ws, event: &gpui_kit::MouseMoveEvent, _, cx| {
            ws.trace_mouse_move(event, cx);
        }))
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(|ws, _, _, cx| ws.trace_mouse_up(cx)),
        )
        .on_mouse_up_out(
            MouseButton::Left,
            cx.listener(|ws, _, _, _| {
                ws.trace.hold = None;
            }),
        )
        .on_scroll_wheel(cx.listener(|ws, event: &ScrollWheelEvent, _, cx| {
            ws.trace_wheel(event, cx);
        }))
        .on_pinch(cx.listener(|ws, event: &PinchEvent, _, cx| {
            ws.trace_pinch(event, cx);
        }))
        .child(ground::paint(
            ground,
            ws.trace.seen.clone(),
            ws.trace.origin.clone(),
        ))
        .child(anchor)
        .child(ground::ports(
            drawn.plane.clone(),
            shown,
            drawn.turns.clone(),
            &t,
            m,
            pan,
            ws.trace.chosen,
        ))
        .child(zoom::control(ws.trace.zoom, &m, &t, &weak))
        .children(follow)
        .children(caption::find_field(ws, place, &m, &t, cx))
        .children(caption::caption(ws, drawn, pan, view, &m, &t))
}

#[cfg(test)]
mod tests {
    #![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    use super::*;

    /// The view starts on the chat; the switch puts the trace on and back,
    /// and the trace opens following its turn until the reader moves it.
    #[test]
    fn the_view_switches_and_the_plane_follows_until_it_is_moved() {
        let mut state = TraceState::new();
        assert_eq!(state.view(), View::Chat);
        state.toggle();
        assert_eq!(state.view(), View::Trace);
        assert!(state.is_following());
        assert_eq!(state.pan(), None, "it opens where the last turn is");
        state.pan_by(0., -120.);
        assert!(!state.is_following(), "the reader moved it");
        assert_eq!(state.pan(), Some(Pan { x: 0., y: -120. }));
        state.follow_again();
        assert!(state.is_following(), "a message sent follows again");
        state.toggle();
        assert_eq!(state.view(), View::Chat);
        // Back to the trace: it opens again, following.
        state.pan_by(10., 10.);
        state.set_view(View::Trace);
        assert!(state.is_following());
        assert_eq!(state.pan(), None);
    }

    /// A press that does not move is a click on the ground: the choice is
    /// cleared. A press that moves pans, and chooses nothing.
    #[test]
    fn a_press_on_the_ground_pans_or_clears_the_choice() {
        let mut state = TraceState::new();
        state.set_view(View::Trace);
        state.choose(Some(NodeId(7)));
        state.press((100., 100.), false);
        assert!(!state.drag((102., 101.)), "within the slop");
        assert!(state.release(), "a click");
        assert_eq!(state.chosen(), None);

        state.choose(Some(NodeId(7)));
        state.press((100., 100.), false);
        assert!(state.drag((130., 60.)));
        assert_eq!(state.pan(), Some(Pan { x: 30., y: -40. }));
        assert!(!state.is_following());
        assert!(!state.release(), "a pan, not a click");
        assert_eq!(state.chosen(), Some(NodeId(7)), "the choice stays");
    }

    /// A press on a node that moves pans the plane, and its release is no
    /// click; one that does not move leaves the choice to the node's click.
    #[test]
    fn a_press_on_a_node_pans_when_it_moves() {
        let mut state = TraceState::new();
        state.set_view(View::Trace);
        state.press((10., 10.), true);
        assert!(!state.is_panning());
        assert!(state.drag((10., 60.)));
        assert!(state.is_panning(), "its click is no choice");
        assert_eq!(state.pan(), Some(Pan { x: 0., y: 50. }));
        assert!(!state.release());
        state.choose(Some(NodeId(3)));
        state.press((10., 10.), true);
        assert!(!state.release(), "a click on the node, not the ground");
        assert_eq!(state.chosen(), Some(NodeId(3)), "the node's click chose");
    }

    fn view(w: f32, h: f32) -> geometry::View {
        geometry::View { w, h }
    }

    /// A plane of one frame from the top of the plane to `foot`.
    fn plane_to(foot: f32) -> Plane {
        let rect = geometry::Rect {
            x: -150.,
            y: 0.,
            w: 300.,
            h: foot,
        };
        let mut plane = Plane {
            frames: vec![geometry::FramePlace {
                nodes: 0..1,
                ..geometry::FramePlace::bare(0, rect)
            }],
            nodes: vec![geometry::NodePlace {
                turn: 0,
                node: 0,
                id: NodeId(1),
                rect: geometry::Rect {
                    x: -100.,
                    y: 40.,
                    w: 200.,
                    h: 60.,
                },
                has_in: false,
                has_out: false,
            }],
            bounds: rect,
            ..Plane::default()
        };
        plane.reindex();
        plane
    }

    fn show(state: &mut TraceState, plane: Plane) {
        state.drawn = Some(Drawn {
            turns: Vec::new(),
            plane: Rc::new(plane),
            metrics: Metrics::at(Zoom::Near, TextSize::DEFAULT),
        });
    }

    /// The plane opens where `opening` puts it and stays there while what
    /// comes changes nothing; a node that comes out of view brings it along
    /// just far enough; once the reader has moved it, it stays where they
    /// left it; at a new size it is placed as it was placed.
    #[test]
    fn the_plane_moves_by_itself_only_for_a_node_out_of_view() {
        let m = Metrics::at(Zoom::Near, TextSize::DEFAULT);
        let mut state = TraceState::new();
        state.set_view(View::Trace);
        show(&mut state, plane_to(300.));
        let size = view(800., 600.);
        let opened = state.settle(size);
        assert_eq!(opened, geometry::opening(&plane_to(300.), &m, size));
        // An event that adds no node: nothing moves.
        state.touch();
        assert_eq!(state.settle(size), opened);
        // The turn grows, still in view: nothing moves.
        show(&mut state, plane_to(400.));
        assert_eq!(state.settle(size), opened);
        // It grows out of view: the plane comes up just so far.
        show(&mut state, plane_to(900.));
        let followed = state.settle(size);
        assert_eq!(900. + followed.y, size.h - m.frame_pad);
        // The reader moves it; the turn grows again: it stays where it was put.
        state.pan_by(0., 100.);
        let moved = state.pan().unwrap();
        show(&mut state, plane_to(1_200.));
        assert_eq!(state.settle(size), moved);
        // A message sent follows again.
        state.follow_again();
        show(&mut state, plane_to(1_500.));
        let again = state.settle(size);
        assert_eq!(1_500. + again.y, size.h - m.frame_pad);
    }

    /// At a new size a plane that only opened opens again; one with a node
    /// chosen keeps that node where it was on screen as the column narrows.
    #[test]
    fn a_new_size_places_the_plane_again() {
        let m = Metrics::at(Zoom::Near, TextSize::DEFAULT);
        let mut state = TraceState::new();
        state.set_view(View::Trace);
        show(&mut state, plane_to(300.));
        state.settle(view(800., 600.));
        let small = view(800., 200.);
        assert_eq!(
            state.settle(small),
            geometry::clamp(
                geometry::opening(&plane_to(300.), &m, small),
                plane_to(300.).bounds,
                small
            ),
            "opened again at the new size"
        );
        // A node chosen: the column narrows by 240 px; the spine moves
        // 120 px left, the plane 120 px right, and the node stays.
        state.settle(view(1_200., 600.));
        state.choose(Some(NodeId(1)));
        let before = state.pan().unwrap();
        let after = state.settle(view(960., 600.));
        assert_eq!(after.x, before.x + 120.);
        let screen = |width: f32, pan: Pan| width / 2. + pan.x;
        assert_eq!(
            screen(1_200., before),
            screen(960., after),
            "it did not move"
        );
        // Narrower still, where it was is past the column's edge: it comes
        // just inside, 80 px from it.
        let narrow = state.settle(view(600., 600.));
        assert_eq!(screen(600., narrow) + 100., 600. - 80.);
    }

    /// A turn asked for (a search hit) comes into view, and the plane stops
    /// following.
    #[test]
    fn a_turn_asked_for_comes_into_view() {
        let mut state = TraceState::new();
        state.set_view(View::Trace);
        let mut plane = plane_to(300.);
        plane.frames.push(geometry::FramePlace::bare(
            1,
            geometry::Rect {
                x: -150.,
                y: 2_000.,
                w: 300.,
                h: 300.,
            },
        ));
        plane.bounds.h = 2_300.;
        show(&mut state, plane);
        state.settle(view(800., 600.));
        state.reveal(0);
        let shown = state.settle(view(800., 600.));
        assert!(
            shown.y > 0. && shown.y < 100.,
            "turn 1's top in view: {shown:?}"
        );
        assert!(!state.is_following());
    }

    /// A node chosen that is no longer drawn (a call folded when the sixth
    /// of its reply came) gives way to the card it rides in, and a node that
    /// is gone is no longer chosen.
    #[test]
    fn a_choice_goes_with_its_node() {
        use agent::AgentEvent;
        let mut conversation = Conversation::default();
        conversation.set_clock(crate::clock::Clock::Still);
        conversation.begin("read them".to_string());
        let read = |id: &str| AgentEvent::ToolStart {
            name: "read".to_string(),
            label: agent::ToolLabel {
                verb: "Read".to_string(),
                target: agent::model::LabelTarget::Path(format!("{id}.rs")),
            },
            args: serde_json::json!({}),
            call_id: id.to_string(),
        };
        conversation.apply(&AgentEvent::RequestStart {
            n: 1,
            model: "m".to_string(),
            sent: std::sync::Arc::new(agent::sent::RequestSent::of_system("sys")),
        });
        for id in ["a", "b", "c", "d", "e"] {
            conversation.apply(&read(id));
        }
        let mut state = TraceState::new();
        state.set_view(View::Trace);
        state.sync(&conversation, true, TextSize::DEFAULT);
        let call = state.turns()[0]
            .nodes
            .iter()
            .find(|node| node.label == "Read a.rs")
            .map(|node| node.id)
            .unwrap();
        state.choose(Some(call));
        state.sync(&conversation, true, TextSize::DEFAULT);
        assert_eq!(state.chosen(), Some(call), "still drawn");
        conversation.apply(&read("f"));
        state.touch();
        state.sync(&conversation, true, TextSize::DEFAULT);
        let fold = state.turns()[0]
            .nodes
            .iter()
            .find(|node| matches!(node.kind, agent::turn::trace::NodeKind::Fold { .. }))
            .map(|node| node.id);
        assert_eq!(state.chosen(), fold, "its fold, which it rides in now");
        assert_eq!(state.stop(), Some(call), "the stop is still the call");
        // A node taken back goes, and its stop with it.
        state.choose(Some(NodeId(u64::MAX)));
        state.chosen_in = Some(0);
        state.touch();
        state.sync(&conversation, true, TextSize::DEFAULT);
        assert_eq!((state.chosen(), state.stop()), (None, None));
    }

    /// A turn that ended is read once and kept; the one that runs is read
    /// again.
    #[test]
    fn a_turn_that_ended_is_kept() {
        use agent::AgentEvent;
        let mut conversation = Conversation::default();
        conversation.set_clock(crate::clock::Clock::Still);
        conversation.begin("first".to_string());
        conversation.apply(&AgentEvent::Done {
            input_tokens: 1,
            output_tokens: 1,
        });
        conversation.apply(&AgentEvent::TurnIdle);
        conversation.begin("second".to_string());
        let mut state = TraceState::new();
        state.set_view(View::Trace);
        state.sync(&conversation, true, TextSize::DEFAULT);
        assert_eq!(state.kept.len(), 1, "the first turn ended");
        let first = state.turns()[0].clone();
        state.sync(&conversation, true, TextSize::DEFAULT);
        assert!(Rc::ptr_eq(&first, &state.turns()[0]), "not read again");
        assert_eq!(state.turns().len(), 2);
    }

    /// A conversation of `turns` turns that ended, each a request, `reads`
    /// reads and a request that answered, then one that runs when `running`.
    fn session(turns: usize, reads: usize, running: bool) -> Conversation {
        use agent::AgentEvent;
        let mut conversation = Conversation::default();
        conversation.set_clock(crate::clock::Clock::Still);
        let read = |id: String| AgentEvent::ToolStart {
            name: "read".to_string(),
            label: agent::ToolLabel {
                verb: "Read".to_string(),
                target: agent::model::LabelTarget::Path(format!("{id}.rs")),
            },
            args: serde_json::json!({}),
            call_id: id,
        };
        let sent = std::sync::Arc::new(agent::sent::RequestSent::of_system("sys"));
        let request = |n: u32| AgentEvent::RequestStart {
            n,
            model: "m".to_string(),
            sent: sent.clone(),
        };
        for turn in 0..turns + usize::from(running) {
            conversation.begin(format!("turn {turn}"));
            for at in 0..reads {
                let n = u32::try_from(at).unwrap() + 1;
                conversation.apply(&request(n));
                let id = format!("t{turn}-{at}");
                conversation.apply(&read(id.clone()));
                conversation.apply(&AgentEvent::ToolEnd {
                    call_id: id,
                    result: r#"{"code":"ok","data":{"content":"a"}}"#.to_string(),
                    held: None,
                });
            }
            if turn < turns {
                conversation.apply(&request(99));
                conversation.apply(&AgentEvent::Done {
                    input_tokens: 1,
                    output_tokens: 1,
                });
                conversation.apply(&AgentEvent::TurnIdle);
            }
        }
        conversation
    }

    /// The state on the trace of `conversation`, drawn once in `size`.
    fn drawn(conversation: &Conversation, size: geometry::View) -> TraceState {
        let mut state = TraceState::new();
        state.set_view(View::Trace);
        state.seen.set(Some(size));
        state.sync(conversation, conversation.running(), TextSize::DEFAULT);
        state.settle(size);
        state
    }

    /// Draw `state` again at `size`, as a frame does.
    fn frame(state: &mut TraceState, conversation: &Conversation, size: geometry::View) -> Pan {
        state.sync(conversation, conversation.running(), TextSize::DEFAULT);
        state.settle(size)
    }

    /// A step of zoom keeps the turn at the view's middle there, from Near
    /// to Mid to Far and back; a node chosen stays in view at Mid; the ends
    /// are inert.
    #[test]
    fn a_step_of_zoom_keeps_the_readers_place() {
        let conversation = session(6, 4, false);
        let size = view(1_000., 700.);
        let mut state = drawn(&conversation, size);
        // The middle of the view on the fourth turn.
        let fourth = state.plane().unwrap().frames[3].rect;
        state.pan_by(
            0.,
            -(fourth.y + fourth.h / 2. - size.h / 2.) - state.pan().unwrap().y,
        );
        frame(&mut state, &conversation, size);
        let at_middle = |state: &TraceState| {
            let plane = state.plane().unwrap();
            plane.frame_at(size.h / 2. - state.pan().unwrap().y)
        };
        assert_eq!(at_middle(&state), Some(3));
        assert!(
            !state.step_zoom(Toward::Nearer, None),
            "Near is the nearest"
        );
        for zoom in [Zoom::Mid, Zoom::Far] {
            assert!(state.step_zoom(Toward::Farther, None));
            frame(&mut state, &conversation, size);
            assert_eq!(state.zoom(), zoom);
            assert_eq!(at_middle(&state), Some(3), "{zoom:?}");
        }
        assert!(
            !state.step_zoom(Toward::Farther, None),
            "Far is the farthest"
        );
        // A node of the first turn chosen: back at Mid it is in view.
        let first = state.turns()[0].nodes[1].id;
        state.choose(Some(first));
        assert_eq!(state.marked_turn(), Some(0), "its turn is marked at Far");
        frame(&mut state, &conversation, size);
        assert_eq!(state.chosen(), Some(first), "kept at Far");
        state.step_zoom(Toward::Nearer, None);
        frame(&mut state, &conversation, size);
        let rect = state.plane().unwrap().rect_of(first).unwrap();
        let pan = state.pan().unwrap();
        assert!(rect.y + pan.y >= 0. && rect.bottom() + pan.y <= size.h);
    }

    /// Fit takes the turn of the node chosen (else the one at the middle) to
    /// Near when it fits, else Mid, and puts it in the middle; at Far a click
    /// chooses a turn and Fit takes that one.
    #[test]
    fn fit_takes_the_turn_to_the_nearest_step_it_fits() {
        let conversation = session(3, 2, false);
        let size = view(1_200., 900.);
        let mut state = drawn(&conversation, size);
        state.step_zoom(Toward::Farther, None);
        state.step_zoom(Toward::Farther, None);
        frame(&mut state, &conversation, size);
        state.choose_turn(Some(1));
        assert_eq!(state.marked_turn(), Some(1));
        state.fit(None, TextSize::DEFAULT);
        frame(&mut state, &conversation, size);
        assert_eq!(state.zoom(), Zoom::Near, "a short turn fits at Near");
        let frame_rect = state.plane().unwrap().frames[1].rect;
        let top = frame_rect.y + state.pan().unwrap().y;
        assert!((top - (size.h - frame_rect.h - top)).abs() <= 1.);
        // A long turn in a short view: Mid.
        let long = session(1, 30, false);
        let mut state = drawn(&long, view(1_200., 500.));
        state.fit(None, TextSize::DEFAULT);
        frame(&mut state, &long, view(1_200., 500.));
        assert_eq!(state.zoom(), Zoom::Mid);
    }

    /// The `Follow` chip shows while a turn runs and the plane, moved away,
    /// has its newest out of view; a press brings the newest in and follows.
    #[test]
    fn the_follow_chip_brings_the_newest_back() {
        let conversation = session(4, 6, true);
        let size = view(1_000., 600.);
        let mut state = drawn(&conversation, size);
        let pan = state.pan().unwrap();
        assert!(!state.wants_follow(true, pan, size), "it follows");
        state.pan_by(0., 100_000.);
        let pan = frame(&mut state, &conversation, size);
        assert!(state.wants_follow(true, pan, size));
        assert!(!state.wants_follow(false, pan, size), "no turn runs");
        state.follow_now();
        let pan = frame(&mut state, &conversation, size);
        assert!(state.is_following());
        assert!(!state.wants_follow(true, pan, size));
    }

    /// Only the frames, cards and edges on screen are built; the turns that
    /// ended are read once and laid out once a step, and kept across steps.
    #[test]
    fn only_what_is_on_screen_is_built_and_kept_turns_stay_across_steps() {
        let conversation = session(30, 6, true);
        let size = view(1_000., 700.);
        let mut state = drawn(&conversation, size);
        let shown = state.shown().unwrap();
        let plane = state.plane().unwrap();
        assert!(
            shown.nodes.len() * 5 < plane.nodes.len(),
            "{}",
            shown.nodes.len()
        );
        assert!(shown.frames.len() <= 2);
        let first = state.turns()[0].clone();
        state.step_zoom(Toward::Farther, None);
        frame(&mut state, &conversation, size);
        state.step_zoom(Toward::Nearer, None);
        frame(&mut state, &conversation, size);
        assert!(Rc::ptr_eq(&first, &state.turns()[0]), "read once");
        assert_eq!(state.layouts.len(), 2, "Near and Mid kept");
        assert_eq!(state.kept.len(), 30);
    }

    /// A step that keeps the reader on an older turn, the newest out of
    /// view, stops the plane following: at Mid a node that comes to the
    /// running turn does not take them away, and at Far (where a block
    /// never grows) the `Follow` chip shows.
    #[test]
    fn a_step_away_from_the_newest_stops_following() {
        use agent::AgentEvent;
        let mut conversation = session(8, 6, true);
        let size = view(1_000., 600.);
        let mut state = drawn(&conversation, size);
        // The reader goes to the top; a message sent would follow again,
        // and the plane stays where it is until a node comes.
        state.pan_by(0., 100_000.);
        frame(&mut state, &conversation, size);
        state.follow_again();
        frame(&mut state, &conversation, size);
        assert!(state.is_following());
        state.step_zoom(Toward::Farther, None);
        let kept = frame(&mut state, &conversation, size);
        assert_eq!(state.zoom(), Zoom::Mid);
        assert!(!state.is_following(), "the newest is out of view");
        conversation.apply(&AgentEvent::ToolStart {
            name: "read".to_string(),
            label: agent::ToolLabel {
                verb: "Read".to_string(),
                target: agent::model::LabelTarget::Path("more.rs".to_string()),
            },
            args: serde_json::json!({}),
            call_id: "more".to_string(),
        });
        state.touch();
        assert_eq!(frame(&mut state, &conversation, size), kept, "it stays");
        state.step_zoom(Toward::Farther, None);
        let pan = frame(&mut state, &conversation, size);
        assert_eq!(state.zoom(), Zoom::Far);
        assert!(state.wants_follow(true, pan, size), "the chip shows");
        // A step that keeps the newest in view goes on following.
        let mut state = drawn(&conversation, size);
        state.follow_now();
        let pan = frame(&mut state, &conversation, size);
        let plane = state.plane().unwrap();
        assert!(state.is_following() && geometry::newest_in_view(pan, &plane, size));
        state.step_zoom(Toward::Farther, None);
        frame(&mut state, &conversation, size);
        assert!(state.is_following(), "the newest stayed in view");
    }

    /// The timeline's window on a session of six turns: over the fourth
    /// turn's block when the fourth turn fills the view, moving on along the
    /// strip as the plane moves down, and read back as the pan it came from.
    #[test]
    fn the_timeline_window_is_the_part_of_the_plane_in_view() {
        let conversation = session(6, 4, false);
        let size = view(1_000., 700.);
        let state = drawn(&conversation, size);
        let plane = state.plane().unwrap();
        let m = state.drawn.as_ref().unwrap().metrics;
        let lanes: Vec<Rc<agent::turn::trace::Lanes>> = state
            .turns()
            .iter()
            .map(|turn| Rc::new(turn.lanes()))
            .collect();
        let clocks: Vec<(u64, bool)> = lanes.iter().map(|l| (l.span_ms, l.saved)).collect();
        let blocks = timeline::blocks(&clocks, 600.);
        let map = timeline::Map::of(&plane, &lanes, &blocks);
        let fourth = plane.frames[3].rect;
        let pan = Pan {
            x: 0.,
            y: (size.h / 2. - (fourth.y + fourth.h / 2.)).round(),
        };
        let window = timeline::window(&map, pan, size, &m, 600.);
        let middle = window.x + window.w / 2.;
        let block = blocks[3];
        assert!(
            (block.x..=block.x + block.w).contains(&middle),
            "{window:?} in {block:?}"
        );
        let lower = Pan {
            x: 0.,
            y: pan.y - 200.,
        };
        assert!(timeline::window(&map, lower, size, &m, 600.).x > window.x);
        let back = timeline::pan_for(&map, window.x, pan, &m);
        assert!((back.y - pan.y).abs() < 2., "{back:?} for {pan:?}");
    }

    /// A cleared conversation is back on the chat with nothing chosen.
    #[test]
    fn a_reset_goes_back_to_the_chat() {
        let mut state = TraceState::new();
        state.set_view(View::Trace);
        state.choose(Some(NodeId(1)));
        state.reset();
        assert_eq!(state.view(), View::Chat);
        assert_eq!(state.chosen(), None);
        assert!(state.is_following());
    }

    /// The caption goes on a press, a pan, a step of zoom or a Fit, and
    /// when its node is no longer drawn.
    #[test]
    fn a_caption_goes_on_a_press_a_pan_or_a_zoom() {
        let acts: [fn(&mut TraceState); 4] = [
            |state| state.press((1., 1.), false),
            |state| state.pan_by(0., 10.),
            |state| {
                state.step_zoom(Toward::Farther, None);
            },
            |state| state.set_view(View::Chat),
        ];
        for act in acts {
            let mut state = TraceState::new();
            state.set_view(View::Trace);
            state.caption = Some(Target::Node(NodeId(1)));
            act(&mut state);
            assert_eq!(state.caption(), None);
        }
        // A node folded away takes its caption with it.
        let conversation = session(1, 2, false);
        let mut state = drawn(&conversation, view(1_000., 700.));
        state.caption = Some(Target::Node(NodeId(9_999)));
        state.touch();
        frame(&mut state, &conversation, view(1_000., 700.));
        assert_eq!(state.caption(), None);
    }

    /// What each kind of node opens, as the pane knows it: a call its step,
    /// a thought its block, the end the turn's page, and your message, a
    /// request, a fold, a wait, a hook, a cut and a saved answer a page of
    /// their own; a thought with no words, and a request's text, nothing (a
    /// request's page is the screenshot suite's, with its facts).
    #[test]
    fn each_kind_opens_its_step_or_its_page() {
        use agent::turn::trace::{Cell, Lane, NodeKind, NodeStatus, StepRef, ToolFacts, TraceNode};
        let node = |kind: NodeKind, step: Option<StepRef>| TraceNode {
            id: NodeId(7),
            kind,
            label: String::new(),
            began_ms: 0,
            elapsed_ms: 0,
            status: NodeStatus::Done,
            request: None,
            cell: Cell {
                row: 0,
                lane: Lane::Spine,
            },
            inside: None,
            step,
        };
        let turn = TraceTurn {
            n: 3,
            began: std::time::SystemTime::UNIX_EPOCH,
            elapsed_ms: 0,
            tokens_in: 0,
            tokens_out: 0,
            unreported: 0,
            outcome: Outcome::Done,
            saved: false,
            nodes: Vec::new(),
            edges: Vec::new(),
        };
        let key = |node: TraceNode| turn.stop(&node).map(|stop| StepKey::of_stop(&stop));
        let call_ref = agent::turn::trace::CallRef::new(2, "c");
        let call = StepRef::Call(call_ref.clone());
        let tool = |family| {
            NodeKind::Tool(ToolFacts {
                call: call_ref.clone(),
                family,
                label: agent::ToolLabel {
                    verb: "Run".to_string(),
                    target: agent::model::LabelTarget::None,
                },
                size: String::new(),
                waited_ms: 0,
                rewrite: None,
                held: None,
                yours: true,
            })
        };
        assert_eq!(
            key(node(tool(agent::present::Step::Shell), Some(call.clone()))),
            Some(StepKey::Call(call_ref.clone()))
        );
        // Your own run whose row is not in the conversation has a page.
        assert_eq!(
            key(node(tool(agent::present::Step::Shell), None)),
            Some(StepKey::Node {
                turn: 2,
                id: NodeId(7),
            })
        );
        assert_eq!(
            key(node(
                NodeKind::Draft {
                    capability: "grounding".to_string()
                },
                Some(StepRef::Block { turn: 2, at: 4 })
            )),
            Some(StepKey::Block(2, 4))
        );
        assert_eq!(
            key(node(
                NodeKind::Thinking,
                Some(StepRef::Block { turn: 2, at: 4 })
            )),
            None,
            "a thought is read on its request's Thinking tab"
        );
        assert_eq!(
            key(node(NodeKind::End(Outcome::Done), None)),
            Some(StepKey::Turn(2))
        );
        let page = Some(StepKey::Node {
            turn: 2,
            id: NodeId(7),
        });
        assert_eq!(
            key(node(
                NodeKind::Waiting {
                    held: NodeId(3),
                    asked: agent::turn::trace::Asked::default()
                },
                Some(call)
            )),
            page,
            "a wait has a page of its own"
        );
        for kind in [
            NodeKind::You,
            NodeKind::Fold { calls: Vec::new() },
            NodeKind::Hook,
            NodeKind::Context(agent::turn::trace::ContextAside::Cut),
            NodeKind::Nudge(agent::turn::trace::NudgeFacts {
                kind: agent::NudgeKind::EmptyReply,
                text: None,
                calls: Vec::new(),
            }),
            NodeKind::Setting(agent::turn::trace::Change::Kept {
                setting: agent::turn::trace::Setting::Mode,
                value: "auto".to_string(),
            }),
            NodeKind::Unplaced(Vec::new()),
            NodeKind::Text { answer: true },
        ] {
            assert_eq!(key(node(kind, None)), page);
        }
        let mut text = node(NodeKind::Text { answer: false }, None);
        text.inside = Some(NodeId(1));
        assert_eq!(key(text), None, "a request's text is read on its page");
    }
}
