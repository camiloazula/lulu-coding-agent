//! The strip over the centre column (`app.md` §7): 36 px, the height of the
//! sidebar's title row, so the two read as one bar across the window. It
//! holds the review pane's toggle at the right and, while the sidebar is
//! hidden, the sidebar's toggle after the window controls with the current
//! session's title and workspace in muted, so the folder is never out of sight.
//! Apart from its buttons it is the window's handle: a press and a move drag
//! the window and a double click zooms it, as the sidebar's row does.

use gpui_kit::base::InteractiveElementExt as _;
use gpui_kit::component::{h_flex, TITLE_BAR_HEIGHT};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, ClickEvent, Context, InteractiveElement as _, IntoElement, MouseButton,
    MouseDownEvent, ParentElement as _, SharedString, Styled as _, TestSupportExt as _,
    WindowControlArea,
};

use super::shell::Shell;
use super::sidebar::{panel_toggle, toggle_sidebar};
use crate::icons::Chrome;
use crate::keymap::Act;
use crate::theme::tokens;

/// The room after the window's own controls (the traffic lights) when the
/// sidebar that holds them is hidden.
const AFTER_CONTROLS: f32 = 80.;

/// The strip.
pub(super) fn render(shell: &Shell, cx: &mut Context<Shell>) -> impl IntoElement {
    let t = *tokens(cx);
    let hidden = shell.sidebar_hidden();
    let front = shell.front().cloned();
    let (title, folder) = front
        .as_ref()
        .map(|ws| {
            let folder = ws
                .read(cx)
                .folder()
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default();
            (shell.title_of_slot(shell.front_index(), cx), folder)
        })
        .unwrap_or_default();
    let pane_open = front.as_ref().is_some_and(|ws| ws.read(cx).pane_open());
    let pane_label = if pane_open {
        "Hide review pane"
    } else {
        "Show review pane"
    };
    h_flex()
        .id("strip")
        .flex_none()
        .w_full()
        .h(TITLE_BAR_HEIGHT)
        .items_center()
        .justify_between()
        .pl(px(if hidden { AFTER_CONTROLS } else { 12. }))
        .pr(px(12.))
        .window_control_area(WindowControlArea::Drag)
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|shell, _: &MouseDownEvent, _, _| shell.press_strip(true)),
        )
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(|shell, _, _, _| shell.press_strip(false)),
        )
        .on_mouse_down_out(cx.listener(|shell, _, _, _| shell.press_strip(false)))
        .on_mouse_move(cx.listener(|shell, _, window, _| shell.drag_strip(window)))
        .on_double_click(cx.listener(|shell, _: &ClickEvent, window, _| shell.zoom(window)))
        // After `on_double_click`, which is implemented for `Stateful` only.
        .test_support()
        .child(
            h_flex()
                .id("gutter")
                .gap(px(8.))
                .items_center()
                .min_w_0()
                .when(hidden, |left| {
                    left.child(toggle_sidebar("show-sidebar", true, &t)).child(
                        div()
                            .id("gutter-title")
                            .test_support()
                            .truncate()
                            .text_size(px(12.))
                            .text_color(t.muted)
                            .child(SharedString::from(format!("{title} · {folder}"))),
                    )
                })
                .test_support(),
        )
        .children(front.map(|_| {
            panel_toggle(
                "pane-toggle",
                Chrome::PaneToggle,
                pane_label,
                Act::ReviewPane,
                &t,
            )
        }))
}
