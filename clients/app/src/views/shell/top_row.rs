//! The window's top rows, the strip and the sidebar's (`app.md` §5): a press
//! there that moves moves the window, a double click zooms it. The window's
//! own title bar never starts a move: the row takes the press first.

use gpui_kit::base::InteractiveElementExt as _;
use gpui_kit::{
    ClickEvent, Context, Div, InteractiveElement as _, MouseButton, MouseDownEvent, MouseMoveEvent,
    Stateful, Window, WindowControlArea,
};

use super::{Shell, POINTER_LOG};
use crate::platform::Platform;

/// A top row's press, and what the top rows asked of the window.
#[derive(Default)]
pub struct TopRow {
    /// A top row (the strip, or the sidebar's) is pressed: a move with the
    /// button held now drags the window.
    pressed: bool,
    /// How many double clicks on the strip asked the window to zoom.
    zoomed: u32,
    /// How many window moves a top row started.
    moved: u32,
}

impl TopRow {
    /// A top row is pressed, or let go.
    const fn press(&mut self, pressed: bool) {
        self.pressed = pressed;
    }

    /// The pointer moves over a top row. A press on it still held moves the
    /// window. A press whose release was never heard there is dropped: a move
    /// with no button down never starts a window move, which on macOS holds
    /// the pointer's events (no hover, no click) until the next release.
    fn drag(&mut self, event: &MouseMoveEvent, window: &mut Window) {
        if !std::mem::take(&mut self.pressed) {
            return;
        }
        if event.pressed_button == Some(MouseButton::Left) {
            tracing::debug!(
                target: POINTER_LOG,
                at = ?event.position,
                "a top row moves the window"
            );
            self.moved += 1;
            window.start_window_move();
        } else {
            tracing::debug!(
                target: POINTER_LOG,
                at = ?event.position,
                "a top row's press was let go elsewhere: no window move"
            );
        }
    }

    /// A top row is pressed and not yet let go.
    #[must_use]
    pub const fn pressed(&self) -> bool {
        self.pressed
    }

    /// The window's top rows, the strip and the sidebar's: a press there that
    /// moves moves the window, a double click zooms it. A press is the row's
    /// alone (what holds the row hears none, so `TitleBar`'s own move never
    /// starts), and a release anywhere ends it.
    pub(in crate::views) fn moves_window(
        row: Stateful<Div>,
        cx: &mut Context<Shell>,
    ) -> Stateful<Div> {
        row.window_control_area(WindowControlArea::Drag)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|shell, _: &MouseDownEvent, _, cx| {
                    shell.top.press(true);
                    cx.stop_propagation();
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|shell, _, _, _| shell.top.press(false)),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|shell, _, _, _| shell.top.press(false)),
            )
            .on_mouse_down_out(cx.listener(|shell, _, _, _| shell.top.press(false)))
            .on_mouse_move(cx.listener(|shell, event: &MouseMoveEvent, window, _| {
                shell.top.drag(event, window);
            }))
            .on_double_click(cx.listener(|shell, _: &ClickEvent, window, _| {
                shell.top.zoom(window);
            }))
    }

    /// A double click on the strip: the window zooms (or minimizes, as the
    /// system's setting for the title bar says).
    fn zoom(&mut self, window: &mut Window) {
        self.zoomed += 1;
        if Platform::current().follows_titlebar_setting() {
            window.titlebar_double_click();
        } else {
            window.zoom_window();
        }
    }

    /// How many double clicks on the strip asked the window to zoom.
    #[must_use]
    pub const fn zoom_requests(&self) -> u32 {
        self.zoomed
    }

    /// How many window moves a top row started.
    #[must_use]
    pub const fn move_requests(&self) -> u32 {
        self.moved
    }
}

#[cfg(test)]
mod tests {
    use super::TopRow;

    #[test]
    fn a_top_row_is_pressed_until_it_is_let_go() {
        let mut top = TopRow::default();
        assert!(!top.pressed());
        top.press(true);
        assert!(top.pressed());
        top.press(false);
        assert!(!top.pressed());
        assert_eq!((top.zoom_requests(), top.move_requests()), (0, 0));
    }
}
