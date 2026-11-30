//! The Trace plane's elements (`app.md` §16): a turn's frame, a node's card,
//! a wait on its edge, a hook or a cut aside its row, and the quiet row over
//! the saved turns. Each is placed where [`super::geometry`] put it, moved by
//! the pan, under the plane's middle.

use agent::turn::trace::{NodeId, NodeKind, NodeStatus, TraceNode, TraceTurn};
use gpui_kit::component::h_flex;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, relative, AnyElement, ClickEvent, InteractiveElement as _, IntoElement as _,
    MouseButton, ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _,
    TestSupportExt as _, WeakEntity,
};

use super::geometry::{ChipPlace, FramePlace, Metrics, NodePlace, Pan, Rect};
use crate::icons::{self, Glyph, Kind};
use crate::theme::{space, Colour, Slot, Tokens, Type as _};
use crate::views::Workspace;

/// A card's corners: the transcript's cards'.
const RADIUS: f32 = 10.;
/// A frame's corners.
const FRAME_RADIUS: f32 = 14.;
/// The status edge down a card's left side.
const EDGE: f32 = 2.;

/// What every element of the plane is drawn with, taken once per frame.
pub(super) struct Look {
    pub t: Tokens,
    pub m: Metrics,
    pub pan: Pan,
    /// The window's 80 ms tick: what turns the ring of a running node.
    pub tick: u32,
    pub chosen: Option<NodeId>,
    pub view: WeakEntity<Workspace>,
}

impl Look {
    /// `rect` moved by the pan: where it is drawn under the plane's middle.
    fn placed<E: gpui_kit::Styled>(&self, element: E, rect: Rect) -> E {
        element
            .absolute()
            .left(px(rect.x + self.pan.x))
            .top(px(rect.y + self.pan.y))
            .w(px(rect.w))
            .h(px(rect.h))
    }

    /// A press on the node `node`: chosen, and opened in the pane.
    fn press(
        &self,
        node: &TraceNode,
    ) -> impl Fn(&ClickEvent, &mut gpui_kit::Window, &mut gpui_kit::App) {
        let (view, id, step) = (self.view.clone(), node.id, node.step.clone());
        move |event, window, cx| {
            let _ = view.update(cx, |ws, cx| {
                ws.press_node(id, step.clone(), event.click_count(), window, cx);
            });
        }
    }
}

/// An element id's number for `id`.
fn key(id: NodeId) -> usize {
    usize::try_from(id.0).unwrap_or(usize::MAX)
}

/// The colour of the edge down a card's left side: none for done, `accent`
/// while it runs, `warn` while it waits on you, `err` once it failed, was
/// denied or was stopped.
fn status_edge(status: NodeStatus, t: &Tokens) -> Option<Colour> {
    match status {
        NodeStatus::Done => None,
        NodeStatus::Running => Some(t.accent),
        NodeStatus::Waiting => Some(t.warn),
        NodeStatus::Failed | NodeStatus::Denied | NodeStatus::Stopped => Some(t.err),
    }
}

/// The words a node's status is said in, for a reader of the plane.
fn status_words(status: NodeStatus) -> &'static str {
    match status {
        NodeStatus::Running => "running",
        NodeStatus::Waiting => "waiting on you",
        NodeStatus::Done => "done",
        NodeStatus::Failed => "failed",
        NodeStatus::Denied => "denied",
        NodeStatus::Stopped => "stopped",
    }
}

/// A turn's frame: rounded, a dashed `line` border, its title on its top
/// edge.
pub(super) fn frame(look: &Look, turn: &TraceTurn, placed: &FramePlace) -> AnyElement {
    let t = &look.t;
    let title = turn.title();
    let line = Slot::Meta.line_at(t.size);
    look.placed(div(), placed.rect)
        .id(("trace-frame", placed.turn))
        .test_support()
        .aria_label(SharedString::from(title.clone()))
        .border_1()
        .border_dashed()
        .border_color(t.line)
        .rounded(px(FRAME_RADIUS))
        .child(
            div()
                .absolute()
                .top(px(-(line / 2.).round() - 1.))
                .left(px(space::M))
                .max_w(px((placed.rect.w - 2. * space::M).max(0.)))
                .px(px(space::XS))
                .bg(t.bg)
                .slot(Slot::Meta, t)
                .text_color(t.muted)
                .truncate()
                .child(SharedString::from(title)),
        )
        .into_any_element()
}

/// What stands at a card's right end: the status glyph when there is one to
/// show (the turning ring, the question, the cross, the pause), else its
/// time. The end has neither: its tile says how the turn ended.
fn right_end(look: &Look, node: &TraceNode, took: Option<String>) -> Option<AnyElement> {
    let t = &look.t;
    if matches!(node.kind, NodeKind::End(_)) {
        return None;
    }
    match node.status {
        NodeStatus::Running => Some(icons::ring(t, look.tick)),
        NodeStatus::Waiting => Some(Glyph::Waiting.element(t)),
        NodeStatus::Failed | NodeStatus::Denied => Some(Glyph::Failed.element(t)),
        NodeStatus::Stopped => Some(Glyph::StoppedByYou.element(t)),
        NodeStatus::Done => took.map(|took| {
            div()
                .flex_none()
                .slot(Slot::Meta, t)
                .text_color(t.hint)
                .child(SharedString::from(took))
                .into_any_element()
        }),
    }
}

/// The tile that names a kind: its colour at a tile's tint, its icon in it.
fn tile(kind: Kind, size: f32, t: &Tokens) -> AnyElement {
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(size))
        .rounded(px(6.))
        .bg(kind.tile(t))
        .child(kind.icon(t))
        .into_any_element()
}

/// A node's card (the proposal's "The nodes"): on `surface` in a 1 px `line`
/// border, the tile and the type's word with the status or the time at the
/// right end, the title on the second row with what qualifies it after it in
/// `muted`, and the status edge down its left side. The pointer raises its
/// border; chosen, its border is its kind's colour.
pub(super) fn card(
    look: &Look,
    turn: &TraceTurn,
    node: &TraceNode,
    placed: &NodePlace,
) -> AnyElement {
    let (t, m) = (&look.t, &look.m);
    let kind = Kind::of(&node.kind);
    let paint = kind.paint(t);
    let words = turn.words(node);
    let chosen = look.chosen == Some(node.id);
    let hint = t.hint;
    let value = match node.status {
        NodeStatus::Done => words.took.clone().unwrap_or_default(),
        status => status_words(status).to_string(),
    };
    let edge = status_edge(node.status, t).map(|colour| {
        div()
            .absolute()
            .left(px(-1.))
            .top(px(RADIUS))
            .bottom(px(RADIUS))
            .w(px(EDGE))
            .rounded(px(EDGE / 2.))
            .bg(colour)
    });
    let head = h_flex()
        .gap(px(space::S))
        .items_center()
        .min_w_0()
        .child(tile(kind, m.tile, t))
        .child(
            div()
                .flex_none()
                .slot(Slot::Meta, t)
                .strong()
                .text_color(paint)
                .child(SharedString::from(words.word.clone())),
        )
        .child(div().flex_1())
        .children(right_end(look, node, words.took.clone()));
    let line = h_flex()
        .min_w_0()
        .slot(Slot::Ui, t)
        .child(
            div()
                .min_w_0()
                .flex_shrink(1.)
                .truncate()
                .text_color(t.text)
                .child(SharedString::from(words.title.clone())),
        )
        // What qualifies it never takes more than half the row: the title
        // keeps the rest.
        .children(words.meta.as_ref().map(|meta| {
            div()
                .flex_none()
                .max_w(relative(0.5))
                .truncate()
                .text_color(t.muted)
                .child(SharedString::from(format!(
                    "{}{meta}",
                    agent::present::FACT_SEPARATOR
                )))
        }));
    look.placed(div(), placed.rect)
        .id(("trace-node", key(node.id)))
        .test_support()
        .aria_label(SharedString::from(format!(
            "{}: {}",
            words.word, words.title
        )))
        .aria_value(SharedString::from(value))
        .aria_selected(chosen)
        .flex()
        .flex_col()
        .justify_center()
        .gap(px(m.line_gap))
        .px(px(m.pad_x))
        .py(px(m.pad_y))
        .bg(t.surface)
        .rounded(px(RADIUS))
        .border_1()
        .border_color(if chosen { paint } else { t.line })
        .when(!chosen, |card| {
            card.hover(move |card| card.border_color(hint))
        })
        .cursor_pointer()
        // A press on a node chooses it; it never starts a pan of the plane.
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(look.press(node))
        .children(edge)
        .child(head)
        .child(line)
        .into_any_element()
}

/// A wait: a small `warn` node on the edge into the call it held, the
/// question's glyph and how long the turn stood waiting on you. A click
/// chooses it and opens the call it held.
pub(super) fn wait(
    look: &Look,
    turn: &TraceTurn,
    node: &TraceNode,
    placed: &ChipPlace,
) -> AnyElement {
    let t = &look.t;
    let words = turn.words(node);
    let chosen = look.chosen == Some(node.id);
    let warn = t.warn;
    let chip = h_flex()
        .id(("trace-wait", key(node.id)))
        .test_support()
        .aria_label(SharedString::from(format!(
            "{}: {}",
            words.word, words.title
        )))
        .aria_value(SharedString::from(words.took.clone().unwrap_or_default()))
        .aria_selected(chosen)
        .h(px(look.m.chip_h))
        .px(px(space::S))
        .gap(px(space::XS))
        .items_center()
        .rounded_full()
        .bg(t.tile_fill(warn))
        .border_1()
        .border_color(if chosen { warn } else { t.rim(warn) })
        .when(!chosen, |chip| {
            chip.hover(move |chip| chip.border_color(warn))
        })
        .cursor_pointer()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(look.press(node))
        .child(Glyph::Waiting.element(t))
        .children(words.took.map(|took| {
            div()
                .slot(Slot::Meta, t)
                .text_color(warn)
                .child(SharedString::from(took))
        }));
    // On the window's ground, so the edge under it does not show through
    // its tint; as wide as its words, in the middle of its room.
    look.placed(div(), placed.rect)
        .flex()
        .items_center()
        .justify_center()
        .child(div().rounded_full().bg(t.bg).child(chip))
        .into_any_element()
}

/// A hook that ran long, or what was cut or compacted: a small quiet chip
/// aside the row it happened in, its kind's icon and its words in `muted`.
pub(super) fn aside(
    look: &Look,
    turn: &TraceTurn,
    node: &TraceNode,
    placed: &ChipPlace,
) -> AnyElement {
    let t = &look.t;
    let words = turn.words(node);
    look.placed(h_flex(), placed.rect)
        .id(("trace-aside", key(node.id)))
        .test_support()
        .aria_label(SharedString::from(format!(
            "{}: {}",
            words.word, words.title
        )))
        .gap(px(space::XS))
        .px(px(space::S))
        .items_center()
        .rounded(px(6.))
        .bg(t.bg)
        .border_1()
        .border_color(t.line)
        .child(Kind::of(&node.kind).icon(t))
        .child(
            div()
                .min_w_0()
                .truncate()
                .slot(Slot::Meta, t)
                .text_color(t.muted)
                .child(SharedString::from(words.title)),
        )
        .into_any_element()
}

/// The quiet row over the first saved turn: a saved session keeps your
/// messages and the answers, and says so as the transcript does.
pub(super) fn saved_notice(look: &Look, rect: Rect) -> AnyElement {
    let t = &look.t;
    look.placed(h_flex(), rect)
        .id("trace-saved")
        .test_support()
        .gap(px(space::S))
        .items_center()
        .justify_center()
        .slot(Slot::Ui, t)
        .text_color(t.muted)
        .child(Glyph::Notice.element(t))
        .child(
            div()
                .truncate()
                .child(SharedString::from(agent::present::SAVED_KEEPS)),
        )
        .into_any_element()
}
