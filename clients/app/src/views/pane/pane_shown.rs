//! The pane, drawn: its tab strip, the toolbar under it and the tab's body,
//! beside the transcript or in its place.

use gpui_kit::base::InteractiveElementExt as _;
use gpui_kit::component::v_flex;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, AnyElement, Context, InteractiveElement as _, IntoElement, KeyDownEvent, MouseButton,
    ParentElement as _, Styled as _, TestSupportExt as _, Window,
};

use super::file::FileShown;
use super::page::PageShown;
use super::steps::StepsShown;
use super::{changes, picture, tabs, terminal, StepKey, Tab, WIDTH};
use crate::theme::{tokens, TextRole, Type as _};
use crate::views::{transcript, SessionView};

/// The pane, drawn: `beside` the transcript at 480 px, or in its place.
pub(in crate::views) fn render(
    session_view: &mut SessionView,
    window: &mut Window,
    cx: &mut Context<SessionView>,
    beside: bool,
) -> impl IntoElement {
    transcript::keep_current(session_view, cx);
    let tokens = *tokens(cx);
    let running = session_view.conversation.running_calls();
    let tick = session_view.ticker().tick();
    let on_steps = session_view.pane.tab == Tab::Steps;
    let step_count = session_view.walk().len();
    let change_count = session_view.pane.changes.rows().len();

    let body: AnyElement = if let Some(shown) =
        session_view.pane.picture.clone().filter(|_| on_steps)
    {
        let slot = picture::show(session_view, &shown, cx);
        picture::tab(&shown, slot, &tokens)
    } else if session_view.pane.tab == Tab::Terminal {
        terminal::tab(session_view.pane.terminal.as_ref())
    } else if session_view.pane.tab == Tab::Files {
        FileShown::of(session_view, window, &tokens, cx).draw(session_view, &tokens, cx)
    } else if on_steps {
        if let Some(key) = session_view.pane.shown.clone().filter(StepKey::is_page) {
            PageShown::of(session_view, &key, &tokens, cx).draw(session_view, &tokens, window, cx)
        } else {
            StepsShown::of(session_view, running, tick, &tokens, cx).draw(
                session_view,
                &tokens,
                window,
                cx,
            )
        }
    } else {
        changes::tab(session_view, &tokens, cx)
    };
    if on_steps && !session_view.pane.opened() {
        session_view.pane.ensure_find(window, cx);
    } else if session_view.pane.tab == Tab::Changes {
        session_view.pane.ensure_filter(window, cx);
    } else if !session_view.pane.files.is_empty() {
        session_view.ensure_file_find(window, cx);
    }
    // The stops before and after the step shown, for the toolbar's previous
    // and next: the walk is read here, before the toolbar draws.
    let around = session_view
        .pane
        .shown
        .clone()
        .filter(|_| session_view.pane.tab == Tab::Steps && session_view.pane.picture.is_none())
        .map(|shown| {
            let (before, after) = session_view.neighbours(&shown);
            (before.is_some(), after.is_some())
        });
    let toolbar = tabs::toolbar(session_view, around, &tokens, cx);

    v_flex()
        .id("pane")
        .test_support()
        .key_context("Pane")
        .track_focus(&session_view.pane.focus)
        .on_key_down(
            cx.listener(|session_view, event: &KeyDownEvent, window, cx| {
                session_view.pane_key(event, window, cx);
            }),
        )
        // A press anywhere in it gives it the keyboard.
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|session_view, _, window, cx| {
                if session_view.pane.changes.commit().is_none() {
                    window.focus(&session_view.pane.focus, cx);
                }
            }),
        )
        .relative()
        .when(beside, |pane| {
            pane.w(px(
                session_view.pane_shown_width(window.viewport_size().width.as_f32())
            ))
            .flex_none()
        })
        .when(!beside, |pane| pane.flex_1().min_w_0())
        .h_full()
        .bg(tokens.sunk)
        .when(beside, |pane| pane.border_l_1().border_color(tokens.line))
        .slot(TextRole::Ui, &tokens)
        .children(beside.then(|| {
            // The edge: held and dragged, it sets the pane's width; a double
            // click puts it back to its own, as the sidebar's edge does.
            div()
                .id("pane-edge")
                .absolute()
                .top_0()
                .bottom_0()
                .left(px(-3.))
                .w(px(6.))
                .cursor_col_resize()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|session_view, _, _, cx| {
                        session_view.pane.edge.hold();
                        cx.stop_propagation();
                    }),
                )
                .on_double_click(
                    cx.listener(|session_view, _, _, cx| session_view.set_pane_width(WIDTH, cx)),
                )
                // After `on_double_click`, which is implemented for `Stateful` only.
                .test_support()
        }))
        .child(tabs::tabs(
            session_view.pane.tab,
            [step_count, change_count, session_view.pane.files.len()],
            session_view.pane_room(window) - if beside { 1. } else { 0. },
            &tokens,
            window,
            cx,
        ))
        .children(toolbar)
        .child(body)
}
