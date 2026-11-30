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

use agent::turn::trace::{NodeId, Outcome, StepRef, TraceTurn};
use gpui_kit::component::v_flex;
use gpui_kit::{
    div, px, relative, Context, InteractiveElement as _, IntoElement, MouseButton,
    ParentElement as _, ScrollWheelEvent, Styled as _, TestSupportExt as _, Window,
};

use self::geometry::{Metrics, Pan, Plane, TurnLayout, Zoom};
use super::pane::{self, StepKey};
use super::Workspace;
use crate::conversation::Conversation;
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

/// The trace as last read, laid out.
struct Drawn {
    turns: Vec<Rc<TraceTurn>>,
    plane: Rc<Plane>,
    metrics: Metrics,
}

/// A turn that ended, kept as it was read and laid out: it does not change,
/// so it is not read again while another turn runs.
struct Kept {
    turn: Rc<TraceTurn>,
    layout: Rc<TurnLayout>,
}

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
    hold: Option<Hold>,
    /// A turn to bring into view at the next frame (a search hit).
    reveal: Option<usize>,
    /// The size the plane was last drawn at: what a pan keeps the session
    /// in, and what following measures against.
    seen: Rc<Cell<Option<geometry::View>>>,
    /// The size the plane was last placed in.
    placed_in: Option<geometry::View>,
    /// How the plane was last placed.
    placed: Placed,
    /// Where the newest turn's foot was when the plane was last placed: a
    /// foot that moved down is a node that came.
    foot_seen: Option<f32>,
    drawn: Option<Drawn>,
    /// The turns that ended, from the first, at `kept_at`'s sizes.
    kept: Vec<Kept>,
    kept_at: Option<Metrics>,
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
            chosen: None,
            hold: None,
            reveal: None,
            seen: Rc::new(Cell::new(None)),
            placed_in: None,
            placed: Placed::Opened,
            foot_seen: None,
            drawn: None,
            kept: Vec::new(),
            kept_at: None,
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

    /// The trace's turns as last read.
    #[must_use]
    pub fn turns(&self) -> Vec<Rc<TraceTurn>> {
        self.drawn
            .as_ref()
            .map(|drawn| drawn.turns.clone())
            .unwrap_or_default()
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

    /// Bring turn `turn` (from 0) into view at the next frame: a search hit.
    pub fn reveal(&mut self, turn: usize) {
        self.reveal = Some(turn);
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

    /// A press at `at` (window pixels), on a node or on the ground.
    fn press(&mut self, at: (f32, f32), on_node: bool) {
        self.hold = Some(Hold {
            from: at,
            pan: self.pan.unwrap_or_default(),
            moved: false,
            on_node,
        });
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
                true
            }
            _ => false,
        }
    }

    /// Read the trace again when it changed, or while a turn runs (its
    /// times move), and lay it out at `size`. A turn that ended is read and
    /// laid out once and kept; only the others are read again.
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
        if self.kept_at != Some(metrics) || self.kept.len() > count {
            self.kept.clear();
            self.kept_at = Some(metrics);
        }
        let mut turns = Vec::with_capacity(count);
        let mut layouts = Vec::with_capacity(count);
        for at in 0..count {
            if let Some(kept) = self.kept.get(at) {
                turns.push(kept.turn.clone());
                layouts.push(kept.layout.clone());
                continue;
            }
            let Some(turn) = conversation.trace_turn(at) else {
                break;
            };
            let layout = Rc::new(geometry::lay_out_turn(at, &turn, &metrics));
            let turn = Rc::new(turn);
            if turn.outcome != Outcome::Running && self.kept.len() == at {
                self.kept.push(Kept {
                    turn: turn.clone(),
                    layout: layout.clone(),
                });
            }
            turns.push(turn);
            layouts.push(layout);
        }
        let plane = geometry::assemble(
            layouts
                .iter()
                .zip(&turns)
                .map(|(layout, turn)| (layout.as_ref(), turn.saved)),
            &metrics,
        );
        // A node chosen that is no longer drawn (folded, taken back) is no
        // longer chosen.
        if self.chosen.is_some_and(|id| plane.rect_of(id).is_none()) {
            self.chosen = None;
        }
        self.drawn = Some(Drawn {
            turns,
            plane: Rc::new(plane),
            metrics,
        });
        self.stale = false;
    }

    /// Where the plane is drawn this frame, in a view of `view`. It opens on
    /// the last turn; at a new size it is placed again as it was placed,
    /// keeping a chosen node where it was on screen; it shows a turn asked
    /// for; and while it follows it moves only when a node came out of view,
    /// just far enough to show it. It always stays in view.
    fn settle(&mut self, view: geometry::View) -> Pan {
        let Some(drawn) = &self.drawn else {
            return Pan::default();
        };
        let (plane, metrics) = (drawn.plane.clone(), drawn.metrics);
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
                    // unless where it was is out of the column now; then it
                    // comes just inside.
                    (Some(before), Some(rect)) => geometry::keep_in_view(
                        Pan {
                            x: pan.x + (before.w - view.w) / 2.,
                            y: pan.y,
                        },
                        rect,
                        view,
                    ),
                    _ if self.placed == Placed::Opened => geometry::opening(&plane, &metrics, view),
                    _ => pan,
                }
            }
            Some(pan) => pan,
        };
        if let Some(turn) = self.reveal.take() {
            if let Some(shown) = geometry::revealing(&plane, &metrics, turn) {
                pan = shown;
                self.following = false;
                self.placed = Placed::Moved;
            }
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

    /// A node was clicked (`clicks` times in a row): it is chosen, and the
    /// pane opens on its step when it has one. Where the pane would take the
    /// centre column's place (a narrow window, the pane expanded), a click
    /// only chooses and a double click opens; beside it, the first click
    /// opens and the second of a double click does nothing (the plane
    /// narrowed under it). A press that panned the plane is no click.
    pub fn press_node(
        &mut self,
        id: NodeId,
        step: Option<StepRef>,
        clicks: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.trace.is_panning() {
            return;
        }
        let replaces =
            window.viewport_size().width.as_f32() < pane::REPLACES_BELOW || self.pane_expanded();
        if !replaces && clicks >= 2 {
            return;
        }
        self.trace.choose(Some(id));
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
    ws.trace.sync(&ws.conversation, running, t.size);
    let view = ws
        .trace
        .seen
        .get()
        .unwrap_or_else(|| ws.plane_guess(window));
    let pan = ws.trace.settle(view);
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
        workspace: ws.folder().to_path_buf(),
    };
    let turns = &drawn.turns;
    let plane = &drawn.plane;
    let frames = plane
        .frames
        .iter()
        .map(|frame| node::frame(&look, &turns[frame.turn], frame));
    let cards = plane.nodes.iter().map(|placed| {
        let turn = &turns[placed.turn];
        node::card(&look, turn, &turn.nodes[placed.node], placed)
    });
    let waits = plane
        .waits
        .iter()
        .map(|placed| node::wait(&look, &turns[placed.turn], placed));
    let asides = plane.asides.iter().map(|placed| {
        let turn = &turns[placed.turn];
        node::aside(&look, turn, &turn.nodes[placed.nodes[0]], placed)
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
                ws.trace.press(
                    (event.position.x.as_f32(), event.position.y.as_f32()),
                    false,
                );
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
            // A trackpad ends its gesture with an event that moves nothing:
            // it is no pan, and the plane keeps following.
            if delta.x.as_f32() == 0. && delta.y.as_f32() == 0. {
                return;
            }
            ws.trace.pan_by(delta.x.as_f32(), delta.y.as_f32());
            cx.notify();
        }))
        .child(ground::paint(ground, ws.trace.seen.clone()))
        .child(anchor)
        .child(ground::ports(
            drawn.plane.clone(),
            drawn.turns.clone(),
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
        Plane {
            frames: vec![geometry::FramePlace { turn: 0, rect }],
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
        }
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
        plane.frames.push(geometry::FramePlace {
            turn: 1,
            rect: geometry::Rect {
                x: -150.,
                y: 2_000.,
                w: 300.,
                h: 300.,
            },
        });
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
    /// of its reply came) is no longer chosen.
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
        assert_eq!(state.chosen(), None, "folded with the others");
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
