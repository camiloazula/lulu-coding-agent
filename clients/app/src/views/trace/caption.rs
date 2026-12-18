//! The caption a node of the plane shows (`app.md` §16, "Reading a node"):
//! a small card beside it when the pointer rests on it for 350 ms or the
//! keyboard arrives on it, with the type's tile and word, the title whole
//! and up to four facts, the SDK's (`Caption::of`). It holds no
//! payload, takes no click and no hover of its own (nothing under it loses
//! the pointer), and is held inside the plane: to the node's right, to its
//! left when there is no room, under it on a narrow plane
//! ([`geometry::caption_at`]).
//!
//! And the plane's `Search nodes` field, at its top left.

use agent::turn::trace::{Caption, NodeKind};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::{
    anchored, canvas, deferred, div, point, px, AnchoredPositionMode, AnyElement, BoxShadow,
    Context, InteractiveElement as _, IntoElement as _, MouseButton, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled, TestSupportExt as _,
};

use super::geometry::{self, Pan, Rect, TraceMetrics};
use super::{CaptionTarget, LaidOutTrace};
use crate::icons::TraceNodeKind;
use crate::theme::{space, TextRole, Tokens, Type as _};
use crate::views::pane::{fact_rows, kind_word};
use crate::views::SessionView;

/// The caption's corners.
const RADIUS: f32 = 8.;
/// The most lines a caption's title takes, cut with `…` past them: a
/// caption tells whether to open a node, the pane holds the rest.
const TITLE_LINES: usize = 2;

/// The look of a caption's card, the plane's and the turn rail's: on
/// `surface` in a `hint` border, 8 px round, its shadow under it, 12 px of
/// room inside and 8 px between its rows.
pub(in crate::views) fn card_look<E: Styled>(card: E, tokens: &Tokens) -> E {
    card.p(px(space::MEDIUM))
        .gap(px(space::SMALL))
        .bg(tokens.surface)
        .border_1()
        .border_color(tokens.hint)
        .rounded(px(RADIUS))
        .shadow(vec![BoxShadow {
            color: tokens.shadow(),
            offset: point(px(0.), px(4.)),
            blur_radius: px(12.),
            spread_radius: px(0.),
            inset: false,
        }])
}

/// How tall a caption of `caption` is likely to be before it is drawn and
/// measured: its head, its title wrapped and its facts.
fn estimate(caption: &Caption, metrics: &TraceMetrics, tokens: &Tokens) -> f32 {
    let size = tokens.size;
    let across = (metrics.chrome.caption_w - 2. * space::MEDIUM).max(1.);
    let letters = (across / (0.55 * TextRole::Ui.size_at(size))).max(1.);
    let title = caption.title.chars().count().max(1) as f32;
    let lines = (title / letters).ceil().min(TITLE_LINES as f32);
    2. * space::MEDIUM
        + space::compact(size)
        + 2. * space::SMALL
        + lines * TextRole::Ui.line_at(size)
        + caption.facts.len() as f32 * (TextRole::Meta.line_at(size) + space::XS)
}

/// The caption shown on the plane, if one is: placed by the node it is
/// about, at the height it was last drawn at (one frame more when that
/// height changed, as the plane does with its own size).
pub(super) fn caption(
    session_view: &SessionView,
    drawn: &LaidOutTrace,
    pan: Pan,
    view: geometry::Viewport,
    metrics: &TraceMetrics,
    tokens: &Tokens,
) -> Option<AnyElement> {
    let target = session_view.trace.caption()?;
    let plane = &drawn.plane;
    let offset = session_view.conversation.clock().offset();
    let (rect, said, kind) = match target {
        // A stop with no card of its own (a thought, a folded call) is
        // captioned beside the card it rides in.
        CaptionTarget::Node(id) => {
            let anchor = session_view.trace.choice.anchor(plane, id)?;
            let rect = plane.rect_of(anchor)?;
            let turn = drawn.turns.get(plane.turn_of(anchor)?)?;
            let node = turn.node(id)?;
            (
                rect,
                Caption::of(turn, node, offset),
                TraceNodeKind::of(&node.kind),
            )
        }
        CaptionTarget::Turn(at) => {
            let frame = plane.frames.iter().find(|frame| frame.turn == at)?;
            let turn = drawn.turns.get(at)?;
            (
                frame.rect,
                Caption::of_turn(turn),
                TraceNodeKind::of(&NodeKind::End(turn.outcome)),
            )
        }
    };
    let on_screen = Rect {
        x: view.width / 2. + rect.x + pan.x,
        y: rect.y + pan.y,
        ..rect
    };
    // A node that has left the view (the plane followed its turn on)
    // has no caption: one held at the edge would be beside nothing.
    if !on_screen.meets(&Rect {
        x: 0.,
        y: 0.,
        width: view.width,
        height: view.height,
    }) {
        return None;
    }
    let measured = session_view.trace.hover.measured();
    let height = match measured {
        Some((seen, height)) if seen == target => height,
        _ => estimate(&said, metrics, tokens),
    };
    // Clear of the controls at the top.
    let safe = geometry::Safe::of(metrics, false);
    let at = geometry::caption_at(on_screen, metrics.chrome.caption_w, height, view, safe);
    let measure = session_view.trace.hover.measure();
    let card = card_look(v_flex(), tokens)
        .id("trace-caption")
        .test_support()
        .aria_label(SharedString::from(format!("{}: {}", said.word, said.title)))
        .aria_value(SharedString::from(
            said.facts
                .iter()
                .map(|fact| format!("{}: {}", fact.name, fact.value))
                .collect::<Vec<_>>()
                .join(agent::present::FACT_SEPARATOR),
        ))
        .relative()
        .w(px(metrics.chrome.caption_w))
        .child(kind_word(kind, &said.word, tokens))
        .child(
            div()
                .slot(TextRole::Ui, tokens)
                .text_color(tokens.text)
                .line_clamp(TITLE_LINES)
                .child(SharedString::from(said.title.clone())),
        )
        .child(fact_rows(&said.facts, tokens))
        // Its height, once drawn: a caption that grew is placed again.
        .child(
            canvas(
                move |bounds, window, _| {
                    let height = bounds.size.height.as_f32();
                    let seen = measure.get();
                    if seen.is_none_or(|(was, was_h)| was != target || (was_h - height).abs() > 0.5)
                    {
                        measure.set(Some((target, height)));
                        window.request_animation_frame();
                    }
                },
                |_, (), _, _| {},
            )
            .absolute()
            .inset_0(),
        );
    Some(
        deferred(
            anchored()
                .position_mode(AnchoredPositionMode::Local)
                .position(point(px(at.x), px(at.y)))
                .child(card),
        )
        .into_any_element(),
    )
}

/// The plane's `Search nodes` field at its top left, clear of the zoom
/// control at its right: what is typed finds nodes by their
/// title and type, `enter` goes to the next and `N of M` says where. A
/// press on it is never a press on the plane.
pub(super) fn find_field(
    session_view: &SessionView,
    place: Option<String>,
    metrics: &TraceMetrics,
    tokens: &Tokens,
    cx: &mut Context<SessionView>,
) -> Option<AnyElement> {
    let find = session_view.trace.find.as_ref()?;
    let field = crate::views::pane::search_box(
        crate::views::pane::Named {
            id: "trace-find",
            place_id: "trace-find-place",
            label: "Search nodes",
        },
        &find.input,
        find.search.query.to_string(),
        place,
        tokens,
        cx.listener(
            |session_view, _: &gpui_kit::component::input::Escape, window, cx| {
                session_view.close_trace_find(window, cx);
            },
        ),
    );
    Some(
        h_flex()
            .absolute()
            .top(px(space::MEDIUM))
            .left(px(space::MEDIUM))
            // As wide as a caption, less when the plane is too narrow for it
            // and the controls in one row (it gives up width first), never
            // under its least.
            .right(px(space::MEDIUM + metrics.chrome.controls_w + space::SMALL))
            .max_w(px(metrics.chrome.caption_w))
            .min_w(px(metrics.chrome.find_least_w))
            // The cards under it neither hover nor take a press.
            .block_mouse_except_scroll()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(field)
            .into_any_element(),
    )
}
