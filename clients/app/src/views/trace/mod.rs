//! The Trace view (`app.md` §16): the session as a plane of what ran, in the
//! centre column's place while it is on. Every turn is a frame, every
//! request, call and wait a typed node, joined by edges, time running top to
//! bottom, drawn from the turn reducer's trace (`agent::turn::trace`), which
//! holds every rule of it; this module only places and draws.
//!
//! - [`geometry`] turns the trace's cells into rectangles, one set of sizes
//!   per zoom step, and holds the pan's rules (where the plane opens, how it
//!   follows a turn, how far it may go);
//! - [`node`] draws the cards, the frames and the small nodes;
//! - [`ground`] paints the dot grid, the edges and the ports.
//!
//! The state is the session's own ([`TraceState`], one per `Workspace`): which
//! view is on, where the plane is, whether it follows the turn, the node
//! chosen. Only this view reads the trace, so the transcript pays nothing for
//! it.
//!
//! Left for the next steps, each with its place here: the Mid and Far zoom
//! steps are arms of [`geometry::Metrics::at`] and of [`node::card`]; building
//! only what is on screen filters [`geometry::Plane`]'s lists against the
//! view before [`render`] makes elements of them; the hover caption and the
//! facts block read [`TraceState::chosen`].

pub mod geometry;
mod ground;
mod node;

use std::cell::Cell;
use std::rc::Rc;

use agent::turn::trace::{NodeId, StepRef, Trace};
use gpui_kit::component::v_flex;
use gpui_kit::{
    div, px, relative, Context, InteractiveElement as _, IntoElement, MouseButton,
    ParentElement as _, ScrollWheelEvent, Styled as _, TestSupportExt as _, Window,
};

use self::geometry::{Metrics, Pan, Plane, Zoom};
use super::pane::{self, StepKey};
use super::Workspace;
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

/// How far a press may move and still be a click on the ground, not a pan.
const CLICK_SLOP: f32 = 4.;

/// A press on the ground, held: where it was and where the plane was.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Hold {
    from: (f32, f32),
    pan: Pan,
    moved: bool,
}

/// How the plane was last placed: what a new size places it by again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Placed {
    /// Where it opens.
    Opened,
    /// Following the turn.
    Followed,
    /// Where the reader moved it: it stays, held in view.
    Moved,
}

/// The trace as last read, laid out.
struct Drawn {
    trace: Rc<Trace>,
    plane: Rc<Plane>,
    metrics: Metrics,
}

/// The session's Trace view: which view is on, where the plane is, the node
/// chosen. Everything here goes with the session ([`Self::reset`]).
pub struct TraceState {
    view: View,
    zoom: Zoom,
    /// Where the plane is; `None` until it is first drawn, when it opens on
    /// the last turn ([`geometry::opening`]).
    pan: Option<Pan>,
    /// The plane keeps the newest of the turn in view, until the reader
    /// moves it; sending a message follows again.
    following: bool,
    /// Something new arrived since the plane last followed.
    follow_due: bool,
    chosen: Option<NodeId>,
    hold: Option<Hold>,
    /// The size the plane was last drawn at: what a pan keeps the session
    /// in, and what following measures against.
    seen: Rc<Cell<Option<geometry::View>>>,
    /// The size the plane was last placed in: a new one is followed again.
    placed_in: Option<geometry::View>,
    /// How the plane was last placed.
    placed: Placed,
    drawn: Option<Drawn>,
    /// The conversation moved on: read the trace again.
    stale: bool,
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
            follow_due: false,
            chosen: None,
            hold: None,
            seen: Rc::new(Cell::new(None)),
            placed_in: None,
            placed: Placed::Opened,
            drawn: None,
            stale: true,
        }
    }

    /// The view that is on.
    #[must_use]
    pub const fn view(&self) -> View {
        self.view
    }

    /// Put `view` on. Coming to the trace, the plane opens again on the last
    /// turn and follows it.
    pub fn set_view(&mut self, view: View) {
        if view == View::Trace && self.view != View::Trace {
            self.pan = None;
            self.following = true;
            self.follow_due = false;
            self.hold = None;
            self.stale = true;
        }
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

    /// The node chosen, if any.
    #[must_use]
    pub const fn chosen(&self) -> Option<NodeId> {
        self.chosen
    }

    /// The plane as last laid out, for a test to find a node on it.
    #[must_use]
    pub fn plane(&self) -> Option<Rc<Plane>> {
        self.drawn.as_ref().map(|drawn| drawn.plane.clone())
    }

    /// The trace as last read.
    #[must_use]
    pub fn trace(&self) -> Option<Rc<Trace>> {
        self.drawn.as_ref().map(|drawn| drawn.trace.clone())
    }

    /// The conversation moved on: read it again, and follow what came.
    pub fn touch(&mut self) {
        self.stale = true;
        self.follow_due = true;
    }

    /// A message was sent: the plane follows its turn again.
    pub fn follow_again(&mut self) {
        self.following = true;
        self.touch();
    }

    /// A new conversation: back on the chat, nothing chosen, nothing read.
    pub fn reset(&mut self) {
        *self = Self {
            seen: self.seen.clone(),
            ..Self::new()
        };
    }

    /// Choose `id`, or nothing.
    pub fn choose(&mut self, id: Option<NodeId>) {
        self.chosen = id;
    }

    /// Move the plane by `dx` across and `dy` down, as far as it may go:
    /// the reader moved it, so it no longer follows.
    pub fn pan_by(&mut self, dx: f32, dy: f32) {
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

    /// A press on the ground at `at` (window pixels).
    fn press(&mut self, at: (f32, f32)) {
        self.hold = Some(Hold {
            from: at,
            pan: self.pan.unwrap_or_default(),
            moved: false,
        });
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
        self.place(Pan {
            x: hold.pan.x + dx,
            y: hold.pan.y + dy,
        });
        self.following = false;
        self.placed = Placed::Moved;
        true
    }

    /// The press is let go: a press that did not move was a click on the
    /// ground, which chooses nothing. Whether it was that click.
    fn release(&mut self) -> bool {
        match self.hold.take() {
            Some(hold) if !hold.moved => {
                self.chosen = None;
                true
            }
            _ => false,
        }
    }

    /// Read the trace again when it changed, or while a turn runs (its
    /// times move), and lay it out at `size`.
    fn sync(&mut self, read: impl FnOnce() -> Trace, running: bool, size: TextSize) {
        let metrics = Metrics::at(self.zoom, size);
        let current = self
            .drawn
            .as_ref()
            .is_some_and(|drawn| drawn.metrics == metrics);
        if current && !self.stale && !running {
            return;
        }
        let trace = read();
        let plane = geometry::lay_out(&trace, &metrics);
        self.drawn = Some(Drawn {
            trace: Rc::new(trace),
            plane: Rc::new(plane),
            metrics,
        });
        self.stale = false;
    }

    /// Where the plane is drawn this frame, in a view of `view`: it opens on
    /// the last turn, follows the turn while it is to, and stays in view.
    fn settle(&mut self, view: geometry::View, running: bool) -> Pan {
        let Some(drawn) = &self.drawn else {
            return Pan::default();
        };
        let (plane, metrics) = (drawn.plane.clone(), drawn.metrics);
        // At a new size (the first measure among them) the plane is placed
        // again as it last was: opened, or following.
        let resized = self.placed_in != Some(view);
        self.placed_in = Some(view);
        let mut pan = match self.pan {
            Some(pan) if !(resized && self.placed == Placed::Opened) => pan,
            _ => {
                self.placed = Placed::Opened;
                geometry::opening(&plane, &metrics, view)
            }
        };
        let due = running || self.follow_due || (resized && self.placed == Placed::Followed);
        if self.following && due && self.hold.is_none() {
            pan = geometry::following(&plane, &metrics, view);
            self.placed = Placed::Followed;
        }
        self.follow_due = false;
        let pan = geometry::clamp(pan, plane.bounds, view);
        self.pan = Some(pan);
        pan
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

    /// A node was clicked (`clicks` times in a row): it is chosen, and the
    /// pane opens on its step when it has one. Where the pane would take the
    /// centre column's place (a narrow window, the pane expanded), a click
    /// only chooses and a double click opens.
    pub fn press_node(
        &mut self,
        id: NodeId,
        step: Option<StepRef>,
        clicks: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.trace.choose(Some(id));
        let replaces =
            window.viewport_size().width.as_f32() < pane::REPLACES_BELOW || self.pane_expanded();
        if let Some(step) = step.filter(|_| !replaces || clicks >= 2) {
            let key = match step {
                StepRef::Call(id) => StepKey::Call(id),
                StepRef::Block { turn, at } => StepKey::Block(turn, at),
            };
            self.open_step(key, window, cx);
        }
        cx.notify();
    }

    /// The size the plane will be drawn at before it has been: the window
    /// less the sidebar, a pane beside it, the strip and room for the
    /// composer. The first frame measures it.
    fn plane_guess(&self, window: &Window) -> geometry::View {
        let size = window.viewport_size();
        let width = size.width.as_f32();
        let pane = if self.pane_open() && width >= pane::REPLACES_BELOW {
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
pub(super) fn render(
    ws: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> impl IntoElement {
    // The pane, beside, reads the steps from the transcript's frame.
    super::transcript::keep_current(ws, cx);
    let t = *tokens(cx);
    let running = ws.conversation.running();
    let conversation = &ws.conversation;
    ws.trace.sync(|| conversation.trace(), running, t.size);
    let view = ws
        .trace
        .seen
        .get()
        .unwrap_or_else(|| ws.plane_guess(window));
    let pan = ws.trace.settle(view, running);
    let live = super::transcript::live_area(ws, cx);
    let plane = match &ws.trace.drawn {
        Some(drawn) => plane(ws, drawn, pan, cx).into_any_element(),
        None => div().flex_1().into_any_element(),
    };
    v_flex()
        .id("trace")
        .test_support()
        .flex_1()
        .min_h_0()
        .child(plane)
        .children(live)
}

/// The plane: the ground and the edges painted, the frames and the nodes
/// over them, the ports over those; a drag on the ground or the wheel moves
/// it.
fn plane(ws: &Workspace, drawn: &Drawn, pan: Pan, cx: &mut Context<Workspace>) -> impl IntoElement {
    let t = *tokens(cx);
    let look = node::Look {
        t,
        m: drawn.metrics,
        pan,
        tick: ws.tick(),
        chosen: ws.trace.chosen,
        view: cx.weak_entity(),
    };
    let trace = &drawn.trace;
    let plane = &drawn.plane;
    let frames = plane
        .frames
        .iter()
        .map(|frame| node::frame(&look, &trace.turns[frame.turn], frame));
    let cards = plane.nodes.iter().map(|placed| {
        let turn = &trace.turns[placed.turn];
        node::card(&look, turn, &turn.nodes[placed.node], placed)
    });
    let waits = plane.waits.iter().map(|placed| {
        let turn = &trace.turns[placed.turn];
        node::wait(&look, turn, &turn.nodes[placed.node], placed)
    });
    let asides = plane.asides.iter().map(|placed| {
        let turn = &trace.turns[placed.turn];
        node::aside(&look, turn, &turn.nodes[placed.node], placed)
    });
    let notice = plane.notice.map(|rect| node::saved_notice(&look, rect));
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
        t,
        m: drawn.metrics,
        pan,
        tick: ws.tick(),
        chosen: ws.trace.chosen,
    };
    div()
        .id("trace-plane")
        .test_support()
        .relative()
        .flex_1()
        .min_h_0()
        .w_full()
        .overflow_hidden()
        .bg(t.bg)
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|ws, event: &gpui_kit::MouseDownEvent, _, cx| {
                ws.trace
                    .press((event.position.x.as_f32(), event.position.y.as_f32()));
                cx.notify();
            }),
        )
        .on_mouse_move(cx.listener(|ws, event: &gpui_kit::MouseMoveEvent, _, cx| {
            if ws.trace.hold.is_none() {
                return;
            }
            if event.pressed_button != Some(MouseButton::Left) {
                ws.trace.hold = None;
                return;
            }
            if ws
                .trace
                .drag((event.position.x.as_f32(), event.position.y.as_f32()))
            {
                cx.notify();
            }
        }))
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(|ws, _, _, cx| {
                if ws.trace.release() {
                    cx.notify();
                }
            }),
        )
        .on_mouse_up_out(
            MouseButton::Left,
            cx.listener(|ws, _, _, _| {
                ws.trace.hold = None;
            }),
        )
        .on_scroll_wheel(cx.listener(|ws, event: &ScrollWheelEvent, _, cx| {
            let delta = event.delta.pixel_delta(px(16.));
            ws.trace.pan_by(delta.x.as_f32(), delta.y.as_f32());
            cx.notify();
        }))
        .child(ground::paint(ground, ws.trace.seen.clone()))
        .child(anchor)
        .child(ground::ports(
            drawn.plane.clone(),
            drawn.trace.clone(),
            &t,
            drawn.metrics,
            pan,
            ws.trace.chosen,
        ))
}

#[cfg(test)]
mod tests {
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
        state.press((100., 100.));
        assert!(!state.drag((102., 101.)), "within the slop");
        assert!(state.release(), "a click");
        assert_eq!(state.chosen(), None);

        state.choose(Some(NodeId(7)));
        state.press((100., 100.));
        assert!(state.drag((130., 60.)));
        assert_eq!(state.pan(), Some(Pan { x: 30., y: -40. }));
        assert!(!state.is_following());
        assert!(!state.release(), "a pan, not a click");
        assert_eq!(state.chosen(), Some(NodeId(7)), "the choice stays");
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
}
