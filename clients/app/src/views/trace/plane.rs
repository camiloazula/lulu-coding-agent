//! The Trace view drawn: [`render`] puts the timeline, the plane and the
//! live area in the centre column, and the plane is drawn from what one
//! draw of it is given ([`PlaneDraw`]): the frames and the nodes over the
//! ground ([`cards`]), in a box that hears the pointer and the keys
//! ([`listening`]).

use std::rc::Rc;

use gpui_kit::component::v_flex;
use gpui_kit::{
    div, relative, Context, Div, FocusHandle, InteractiveElement as _, IntoElement, KeyDownEvent,
    ModifiersChangedEvent, MouseButton, ParentElement as _, PinchEvent, ScrollWheelEvent,
    Styled as _, TestSupportExt as _, Window,
};

use super::geometry::{self, Pan, VisibleNodes};
use super::{caption, ground, lanes, node, timeline, zoom, LaidOutTrace, BUILT_PAST};
use crate::keymap;
use crate::theme::{tokens, Tokens};
use crate::views::SessionView;

/// What one draw of the plane is given: the trace as last laid out, where
/// the plane is and the view it is drawn in, whether a turn runs, the
/// plane's keyboard, and where the search is among its hits.
struct PlaneDraw<'a> {
    drawn: &'a LaidOutTrace,
    pan: Pan,
    view: geometry::Viewport,
    running: bool,
    keys: FocusHandle,
    place: Option<String>,
}

/// The Trace view in the centre column: the plane, and under it the live
/// area the transcript has, so a question is answered from here too.
pub(in crate::views) fn render(
    ws: &mut SessionView,
    window: &mut Window,
    cx: &mut Context<SessionView>,
) -> impl IntoElement {
    // The pane, beside, reads the steps from the transcript's frame.
    crate::views::transcript::keep_current(ws, cx);
    let theme = *tokens(cx);
    let running = ws.conversation.running();
    ws.trace.sync(&ws.conversation, running, theme.size);
    let view = ws
        .trace
        .placing
        .seen()
        .unwrap_or_else(|| ws.plane_guess(window));
    let pan = ws.trace.settle(view);
    let keys = ws
        .trace
        .keys
        .get_or_insert_with(|| cx.focus_handle())
        .clone();
    ws.ensure_trace_find(window, cx);
    let place = ws.trace_find_place();
    let live = crate::views::transcript::live_area(ws, cx);
    let plane = match ws.trace.placing.drawn() {
        Some(drawn) => {
            let draw = PlaneDraw {
                drawn,
                pan,
                view,
                running,
                keys,
                place,
            };
            plane(ws, draw, cx).into_any_element()
        }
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
fn plane(
    ws: &SessionView,
    draw: PlaneDraw<'_>,
    cx: &mut Context<SessionView>,
) -> impl IntoElement + gpui_kit::ParentElement {
    let PlaneDraw {
        drawn,
        pan,
        view,
        running,
        keys,
        place,
    } = draw;
    let theme = *tokens(cx);
    let metrics = drawn.metrics;
    let marked = ws.trace.marked_turn();
    let look = node::PlaneLook {
        t: theme,
        m: metrics,
        pan,
        tick: ws.ticker().tick(),
        chosen: ws.trace.chosen(),
        view: cx.weak_entity(),
        workspace: ws.folder().to_path_buf(),
    };
    let plane = &drawn.plane;
    let shown = Rc::new(plane.shown(geometry::visible(pan, view), BUILT_PAST));
    let anchor = cards(&look, drawn, &shown, marked);
    let ground = ground::Ground {
        plane: plane.clone(),
        shown: shown.clone(),
        t: theme,
        m: metrics,
        pan,
        tick: ws.ticker().tick(),
        chosen: ws.trace.chosen(),
    };
    let weak = cx.weak_entity();
    let follow = ws
        .trace
        .wants_follow(running, pan, view)
        .then(|| zoom::follow_chip(&metrics, &theme, &weak));
    listening(&keys, &theme, cx)
        .child(ground::paint(
            ground,
            ws.trace.placing.seen_cell(),
            ws.trace.placing.origin_cell(),
        ))
        .child(anchor)
        .child(ground::ports(
            drawn.plane.clone(),
            shown,
            drawn.turns.clone(),
            &theme,
            metrics,
            pan,
            ws.trace.chosen(),
        ))
        .child(zoom::control(ws.trace.zoom, &metrics, &theme, &weak))
        .children(follow)
        .children(caption::find_field(ws, place, &metrics, &theme, cx))
        .children(caption::caption(ws, drawn, pan, view, &metrics, &theme))
}

/// The frames and the nodes on screen, over the ground: placed from the
/// plane's middle across, as `look` draws them, the turn `marked` marked.
fn cards(
    look: &node::PlaneLook,
    drawn: &LaidOutTrace,
    shown: &VisibleNodes,
    marked: Option<usize>,
) -> Div {
    let turns = &drawn.turns;
    let plane = &drawn.plane;
    let frames = shown.frames.iter().map(|at| {
        let frame = &plane.frames[*at];
        let turn = &turns[frame.turn];
        if look.m.zoom.draws_nodes() {
            node::frame(look, turn, frame)
        } else {
            lanes::frame(look, turn, frame, marked == Some(frame.turn))
        }
    });
    let cards = shown.nodes.iter().map(|at| {
        let placed = &plane.nodes[*at];
        let turn = &turns[placed.turn];
        node::card(look, turn, &turn.nodes[placed.node], placed)
    });
    let waits = shown.waits.iter().map(|at| {
        let placed = &plane.waits[*at];
        node::wait(look, &turns[placed.turn], placed)
    });
    let asides = shown.asides.iter().map(|at| {
        let placed = &plane.asides[*at];
        let turn = &turns[placed.turn];
        node::aside(look, turn, &turn.nodes[placed.nodes[0]], placed)
    });
    let notice = shown
        .notices
        .iter()
        .map(|at| node::saved_notice(look, plane.notices[*at]));
    // The plane's middle, across: everything is placed from it, so the spine
    // is in the middle of the column at every width without a measure.
    div()
        .absolute()
        .top_0()
        .left(relative(0.5))
        .size_0()
        .children(frames)
        .children(notice)
        .children(cards)
        .children(waits)
        .children(asides)
}

/// The plane's box, in `theme`: it takes the keyboard (`keys`) and hears
/// the pointer, a press and a drag on the ground, the wheel and a pinch,
/// and `⌘` let go.
fn listening(
    keys: &FocusHandle,
    theme: &Tokens,
    cx: &mut Context<SessionView>,
) -> impl IntoElement + gpui_kit::ParentElement {
    div()
        .id("trace-plane")
        .test_support()
        .key_context(keymap::TRACE)
        .track_focus(keys)
        .on_key_down(cx.listener(|ws, event: &KeyDownEvent, window, cx| {
            ws.trace_key(event, window, cx);
        }))
        // `⌘` let go: a throw of the wheel with it held is over.
        .on_modifiers_changed(cx.listener(|ws, event: &ModifiersChangedEvent, _, _| {
            if !event.modifiers.platform {
                ws.trace.gestures.reset_wheel();
            }
        }))
        .relative()
        .flex_1()
        .min_h_0()
        .w_full()
        .overflow_hidden()
        .bg(theme.bg)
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
                ws.trace.gestures.let_go();
            }),
        )
        .on_scroll_wheel(cx.listener(|ws, event: &ScrollWheelEvent, _, cx| {
            ws.trace_wheel(event, cx);
        }))
        .on_pinch(cx.listener(|ws, event: &PinchEvent, _, cx| {
            ws.trace_pinch(event, cx);
        }))
}
