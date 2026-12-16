//! The Trace plane's elements (`app.md` §16): a turn's frame, a node's card
//! (a chip at Mid), a wait on its edge, a hook or a cut aside its row, and
//! the quiet row over the saved turns. Each is placed where
//! [`super::geometry`] put it, moved by the pan, under the plane's middle.

use agent::turn::trace::{NodeId, NodeKind, NodeStatus, TraceNode, TraceTurn};
use gpui_kit::component::h_flex;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, AnyElement, ClickEvent, InteractiveElement as _, IntoElement as _, MouseButton,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _,
    TestSupportExt as _, WeakEntity,
};

use super::geometry::{ChipPlace, FramePlace, NodePlace, Pan, Rect, TraceMetrics, Zoom};
use super::CaptionTarget;
use crate::icons::{self, Glyph, TraceNodeKind};
use crate::theme::{space, Colour, TextRole, Tokens, Type as _};
use crate::views::SessionView;

/// A card's corners: the transcript's cards'.
const RADIUS: f32 = 10.;
/// A frame's corners.
pub(super) const FRAME_RADIUS: f32 = 14.;
/// A chip's corners, at Mid.
const CHIP_RADIUS: f32 = 8.;
/// The status edge down a card's left side.
const EDGE: f32 = 2.;

/// What every element of the plane is drawn with, taken once per frame.
pub(super) struct PlaneLook {
    pub tokens: Tokens,
    pub metrics: TraceMetrics,
    pub pan: Pan,
    /// The window's 80 ms tick: what turns the ring of a running node.
    pub tick: u32,
    pub chosen: Option<NodeId>,
    pub view: WeakEntity<SessionView>,
    /// The session's folder: a path in a title is shown from it.
    pub workspace: std::path::PathBuf,
}

impl PlaneLook {
    /// `rect` moved by the pan: where it is drawn under the plane's middle.
    pub(super) fn placed<E: gpui_kit::Styled>(&self, element: E, rect: Rect) -> E {
        element
            .absolute()
            .left(px(rect.x + self.pan.x))
            .top(px(rect.y + self.pan.y))
            .w(px(rect.width))
            .h(px(rect.height))
    }

    /// A press that begins on a node (or a block at Far): held by the plane,
    /// so that a move pans it, and the plane takes the keyboard; never a
    /// drag of anything else.
    pub(super) fn hold(
        &self,
    ) -> impl Fn(&gpui_kit::MouseDownEvent, &mut gpui_kit::Window, &mut gpui_kit::App) {
        let view = self.view.clone();
        move |event, window, cx| {
            cx.stop_propagation();
            let at = (event.position.x.as_f32(), event.position.y.as_f32());
            let _ = view.update(cx, |session_view, cx| {
                session_view.press_on_node(at);
                session_view.trace_takes_keys(window, cx);
            });
        }
    }

    /// A click on the node `node`: chosen, and opened in the pane.
    fn press(
        &self,
        node: &TraceNode,
    ) -> impl Fn(&ClickEvent, &mut gpui_kit::Window, &mut gpui_kit::App) {
        let (view, id) = (self.view.clone(), node.id);
        move |event, window, cx| {
            let _ = view.update(cx, |session_view, cx| {
                session_view.press_node(id, event.click_count(), window, cx);
            });
        }
    }

    /// The pointer comes onto `target`, or leaves it: its caption shows
    /// after a rest, and goes.
    pub(super) fn hover(
        &self,
        target: CaptionTarget,
    ) -> impl Fn(&bool, &mut gpui_kit::Window, &mut gpui_kit::App) {
        let view = self.view.clone();
        move |on, _, cx| {
            let _ = view.update(cx, |session_view, cx| {
                session_view.trace_hover(target, *on, cx);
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
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn status_edge(status: NodeStatus, t: &Tokens) -> Option<Colour> {
    match status {
        NodeStatus::Done => None,
        NodeStatus::Running => Some(t.accent),
        NodeStatus::Waiting => Some(t.warn),
        NodeStatus::Failed | NodeStatus::Denied | NodeStatus::Stopped => Some(t.err),
        // Held by lulu is a notice, not a failure: no edge.
        NodeStatus::Held => None,
    }
}

/// A turn's frame: rounded, a dashed border in the frames' colour, its title
/// inside it at its top left, clear of the border (a div paints its border
/// over its children, so nothing of the frame crosses the words).
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(super) fn frame(look: &PlaneLook, turn: &TraceTurn, placed: &FramePlace) -> AnyElement {
    let t = &look.tokens;
    let title = turn.title();
    look.placed(div(), placed.rect)
        .id(("trace-frame", placed.turn))
        .test_support()
        .aria_label(SharedString::from(title.clone()))
        .border_1()
        .border_dashed()
        .border_color(t.trace_frame())
        .rounded(px(FRAME_RADIUS))
        .child(
            div()
                .absolute()
                .top(px(space::S))
                .left(px(space::M))
                .max_w(px((placed.rect.width - 2. * space::M).max(0.)))
                .slot(TextRole::Meta, t)
                .text_color(t.muted)
                .truncate()
                .child(SharedString::from(title)),
        )
        .into_any_element()
}

/// A path as a card's title: from the session's folder when it is in it.
fn path_words(path: &str, workspace: &std::path::Path) -> String {
    std::path::Path::new(path)
        .strip_prefix(workspace)
        .ok()
        .map(|rest| rest.to_string_lossy().into_owned())
        .filter(|rest| !rest.is_empty())
        .unwrap_or_else(|| path.to_string())
}

/// What stands at a card's right end: the status glyph when there is one to
/// show (the turning ring, the question, the cross, the pause), else its
/// time. The end has neither: its tile says how the turn ended.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn right_end(look: &PlaneLook, node: &TraceNode, took: Option<String>) -> Option<AnyElement> {
    let t = &look.tokens;
    if matches!(node.kind, NodeKind::End(_)) {
        return None;
    }
    // The glyph in a box of its own, so a reader (a test) can find it.
    let glyph = |icon: AnyElement| {
        Some(
            div()
                .id(("trace-status", key(node.id)))
                .test_support()
                .flex_none()
                .child(icon)
                .into_any_element(),
        )
    };
    match node.status {
        NodeStatus::Running => glyph(icons::ring(t, look.tick)),
        NodeStatus::Waiting => glyph(Glyph::Waiting.element(t)),
        NodeStatus::Failed | NodeStatus::Denied => glyph(Glyph::Failed.element(t)),
        NodeStatus::Held => glyph(Glyph::Notice.element(t)),
        NodeStatus::Stopped => glyph(Glyph::StoppedByYou.element(t)),
        NodeStatus::Done => took.map(|took| {
            div()
                .flex_none()
                .slot(TextRole::Meta, t)
                .text_color(t.hint)
                .child(SharedString::from(took))
                .into_any_element()
        }),
    }
}

/// The mark of a request that thought (`app.md` §16): the `sparkles` glyph
/// in `ahead`, and how long it thought in `hint` when `time` is given (a
/// card; a chip has the glyph alone). Its words are read on the request's
/// Thinking tab.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn thought_mark(t: &Tokens, time: Option<&str>) -> AnyElement {
    h_flex()
        .id("trace-thought")
        .test_support()
        .flex_none()
        .gap(px(space::XS))
        .items_center()
        .child(TraceNodeKind::Thinking.icon(t))
        .children(time.map(|time| {
            div()
                .slot(TextRole::Meta, t)
                .text_color(t.hint)
                .child(SharedString::from(time.to_string()))
        }))
        .into_any_element()
}

/// What a reader hears for a card's status or time: `16.5s`, with how long
/// it thought when it did (`16.5s · thought 508ms`).
fn heard(value: String, thought: Option<&str>) -> SharedString {
    SharedString::from(match thought {
        Some(thought) => format!("{value}{}thought {thought}", agent::present::FACT_SEPARATOR),
        None => value,
    })
}

/// The tile that names a kind: its colour at a tile's tint, its icon in it.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(in crate::views) fn tile(kind: TraceNodeKind, size: f32, t: &Tokens) -> AnyElement {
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

/// A node at Mid: a chip of its kind's tile and its type's word, with its
/// ports and its status edge, and no title or time; its reader still hears
/// its title and status. Chosen, its border is its kind's colour.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn chip(look: &PlaneLook, turn: &TraceTurn, node: &TraceNode, placed: &NodePlace) -> AnyElement {
    let (t, m) = (&look.tokens, &look.metrics);
    let kind = TraceNodeKind::of(&node.kind);
    let paint = kind.paint(t);
    let words = turn.words(node);
    let chosen = look.chosen == Some(node.id);
    let hint = t.hint;
    let value = match node.status {
        NodeStatus::Done => words.took.clone().unwrap_or_default(),
        status => status.words().to_string(),
    };
    let edge = status_edge(node.status, t).map(|colour| {
        div()
            .absolute()
            .left(px(-1.))
            .top(px(CHIP_RADIUS))
            .bottom(px(CHIP_RADIUS))
            .w(px(EDGE))
            .rounded(px(EDGE / 2.))
            .bg(colour)
    });
    look.placed(h_flex(), placed.rect)
        .id(("trace-node", key(node.id)))
        .test_support()
        .aria_label(SharedString::from(format!(
            "{}: {}",
            words.word, words.title
        )))
        .aria_value(heard(value, words.thought.as_deref()))
        .aria_selected(chosen)
        .items_center()
        .gap(px(space::XS + 2.))
        .pl(px(m.pad_x))
        .pr(px(space::S))
        .bg(t.surface)
        .rounded(px(CHIP_RADIUS))
        .border_1()
        .border_color(if chosen { paint } else { t.line })
        .when(!chosen, |chip| {
            chip.hover(move |chip| chip.border_color(hint))
        })
        .cursor_pointer()
        .on_mouse_down(MouseButton::Left, look.hold())
        .on_click(look.press(node))
        .on_hover(look.hover(CaptionTarget::Node(node.id)))
        .children(edge)
        .child(tile(kind, m.tile, t))
        .child(
            div()
                .min_w_0()
                .slot(TextRole::Meta, t)
                .strong()
                .text_color(paint)
                .truncate()
                .child(SharedString::from(words.word)),
        )
        .children(words.thought.is_some().then(|| thought_mark(t, None)))
        .into_any_element()
}

/// A node's card (the proposal's "The nodes"): on `surface` in a 1 px `line`
/// border, the tile and the type's word with the status or the time at the
/// right end, the title on the second row with what qualifies it after it in
/// `muted`, and the status edge down its left side. The pointer raises its
/// border; chosen, its border is its kind's colour.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(super) fn card(
    look: &PlaneLook,
    turn: &TraceTurn,
    node: &TraceNode,
    placed: &NodePlace,
) -> AnyElement {
    if look.metrics.zoom == Zoom::Mid {
        return chip(look, turn, node, placed);
    }
    let (t, m) = (&look.tokens, &look.metrics);
    let kind = TraceNodeKind::of(&node.kind);
    let paint = kind.paint(t);
    let words = turn.words(node);
    let chosen = look.chosen == Some(node.id);
    let hint = t.hint;
    let value = match node.status {
        NodeStatus::Done => words.took.clone().unwrap_or_default(),
        status => status.words().to_string(),
    };
    // A path keeps its file's name: it is cut from the left.
    let path = match &node.kind {
        NodeKind::Tool(facts) => match &facts.label.target {
            agent::model::LabelTarget::Path(path) => Some(path_words(path, &look.workspace)),
            _ => None,
        },
        _ => None,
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
                .slot(TextRole::Meta, t)
                .strong()
                .text_color(paint)
                .child(SharedString::from(words.word.clone())),
        )
        .child(div().flex_1())
        .children(
            words
                .thought
                .as_deref()
                .map(|thought| thought_mark(t, Some(thought))),
        )
        .children(right_end(look, node, words.took.clone()));
    let line = h_flex()
        .min_w_0()
        .slot(TextRole::Ui, t)
        .child(match path {
            Some(path) => div()
                .min_w_0()
                .flex_shrink(1.)
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis_start()
                .text_color(t.text)
                .child(SharedString::from(path)),
            None => div()
                .min_w_0()
                .flex_shrink(1.)
                .truncate()
                .text_color(t.text)
                .child(SharedString::from(words.title.clone())),
        })
        // What qualifies it takes the width it needs: the title the rest.
        .children(words.meta.as_ref().map(|meta| {
            div()
                .flex_none()
                .whitespace_nowrap()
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
        .aria_value(heard(value, words.thought.as_deref()))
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
        // A press here that moves pans the plane; one that does not chooses.
        .on_mouse_down(MouseButton::Left, look.hold())
        .on_click(look.press(node))
        .on_hover(look.hover(CaptionTarget::Node(node.id)))
        .children(edge)
        .child(head)
        .child(line)
        .into_any_element()
}

/// The waits on one edge: a small `warn` node on the edge into the call
/// they held (into its fold when it is folded), the question's glyph and how
/// long the turn stood waiting on you; several are one chip that counts them
/// (`6 waits · 12.4s`). A click chooses the first and opens the call it held.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(super) fn wait(look: &PlaneLook, turn: &TraceTurn, placed: &ChipPlace) -> AnyElement {
    let t = &look.tokens;
    let first = &turn.nodes[placed.nodes[0]];
    let words = turn.words(first);
    let total: u64 = placed
        .nodes
        .iter()
        .map(|at| turn.nodes[*at].elapsed_ms)
        .sum();
    let said = agent::present::waited(placed.nodes.len(), total);
    let chosen = look.chosen.is_some_and(|id| placed.ids.contains(&id));
    let warn = t.warn;
    // At Mid the glyph alone: a wait is a stop on the way, not words.
    let words_shown = look.metrics.zoom != Zoom::Mid;
    let chip = h_flex()
        .id(("trace-wait", key(first.id)))
        .test_support()
        .aria_label(SharedString::from(format!(
            "{}: {}",
            words.word, words.title
        )))
        .aria_value(SharedString::from(said.clone()))
        .aria_selected(chosen)
        .h(px(look.metrics.chip_h))
        .when(words_shown, |chip| chip.px(px(space::S)))
        .when(!words_shown, |chip| {
            chip.w(px(look.metrics.chip_h)).justify_center()
        })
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
        .on_mouse_down(MouseButton::Left, look.hold())
        .on_click(look.press(first))
        .on_hover(look.hover(CaptionTarget::Node(first.id)))
        .child(Glyph::Waiting.element(t))
        .when(words_shown, |chip| {
            chip.child(
                div()
                    .slot(TextRole::Meta, t)
                    .text_color(warn)
                    .whitespace_nowrap()
                    .child(SharedString::from(said)),
            )
        });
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
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(super) fn aside(
    look: &PlaneLook,
    turn: &TraceTurn,
    node: &TraceNode,
    placed: &ChipPlace,
) -> AnyElement {
    let t = &look.tokens;
    let words = turn.words(node);
    // At Mid the icon alone.
    let chosen = look.chosen == Some(node.id);
    let hint = t.hint;
    let words_shown = look.metrics.zoom != Zoom::Mid;
    look.placed(h_flex(), placed.rect)
        .id(("trace-aside", key(node.id)))
        .test_support()
        .aria_label(SharedString::from(format!(
            "{}: {}",
            words.word, words.title
        )))
        .aria_selected(chosen)
        .cursor_pointer()
        .on_mouse_down(MouseButton::Left, look.hold())
        .on_click(look.press(node))
        .on_hover(look.hover(CaptionTarget::Node(node.id)))
        .when(!chosen, |chip| {
            chip.hover(move |chip| chip.border_color(hint))
        })
        .gap(px(space::XS))
        .when(words_shown, |chip| chip.px(px(space::S)))
        .justify_center()
        .items_center()
        .rounded(px(6.))
        .bg(t.bg)
        .border_1()
        .border_color(if chosen {
            TraceNodeKind::of(&node.kind).paint(t)
        } else {
            t.line
        })
        .child(TraceNodeKind::of(&node.kind).icon(t))
        .when(words_shown, |chip| {
            chip.child(
                div()
                    .min_w_0()
                    .flex_1()
                    .truncate()
                    .slot(TextRole::Meta, t)
                    .text_color(t.muted)
                    .child(SharedString::from(words.title)),
            )
        })
        .into_any_element()
}

/// The quiet row over the first saved turn: a saved session keeps your
/// messages and the answers, and says so as the transcript does.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(super) fn saved_notice(look: &PlaneLook, rect: Rect) -> AnyElement {
    let t = &look.tokens;
    look.placed(h_flex(), rect)
        .id("trace-saved")
        .test_support()
        .gap(px(space::S))
        .items_center()
        .justify_center()
        .slot(TextRole::Ui, t)
        .text_color(t.muted)
        .child(Glyph::Notice.element(t))
        .child(
            div()
                .truncate()
                .child(SharedString::from(agent::present::UNRECORDED)),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    #![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    use super::*;

    /// A call lulu held back is a notice: no edge down its card, where a
    /// failed or denied one has the `err` edge.
    #[test]
    fn a_held_card_has_no_edge_and_a_failed_one_has_the_errors() {
        for t in [Tokens::dark(), Tokens::light()] {
            assert_eq!(status_edge(NodeStatus::Held, &t), None);
            assert_eq!(status_edge(NodeStatus::Failed, &t), Some(t.err));
            assert_eq!(status_edge(NodeStatus::Denied, &t), Some(t.err));
        }
    }
}
