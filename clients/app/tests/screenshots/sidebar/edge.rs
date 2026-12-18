//! The sidebar's edge: dragged, and put back by a double click.

use super::*;

/// The pointer presses the element `id` at its middle, moves to `to_x` with
/// the button held, and lets go there; `clicks` is the press's count (2 for a
/// double click, which moves nowhere).
pub(crate) fn drag_edge(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    id: &'static str,
    to_x: f32,
    clicks: usize,
) {
    use gpui_kit::{
        point, InputEvent as _, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent,
        MouseUpEvent,
    };
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        let from = window.find(id).bounds().center();
        let to = point(px(to_x), from.y);
        window.dispatch_event(
            MouseMoveEvent {
                position: from,
                pressed_button: None,
                modifiers: Modifiers::none(),
            }
            .to_platform_input(),
            cx,
        );
        window.render_frame(cx);
        for count in 1..=clicks {
            window.dispatch_event(
                MouseDownEvent {
                    button: MouseButton::Left,
                    position: from,
                    modifiers: Modifiers::none(),
                    click_count: count,
                    first_mouse: false,
                }
                .to_platform_input(),
                cx,
            );
            let at = if clicks == 1 { to } else { from };
            if clicks == 1 {
                window.dispatch_event(
                    MouseMoveEvent {
                        position: to,
                        pressed_button: Some(MouseButton::Left),
                        modifiers: Modifiers::none(),
                    }
                    .to_platform_input(),
                    cx,
                );
                window.render_frame(cx);
            }
            window.dispatch_event(
                MouseUpEvent {
                    button: MouseButton::Left,
                    position: at,
                    modifiers: Modifiers::none(),
                    click_count: count,
                }
                .to_platform_input(),
                cx,
            );
            window.render_frame(cx);
        }
    })
    .unwrap();
    render(cx, handle);
}

/// The sidebar's right edge is dragged (§7): the sidebar follows the pointer
/// between 200 and 420 px, the session in front is told the width, an open
/// pane keeps its own width and the transcript its least beside it, and a
/// double click puts it back to 260 px, or as near as that room allows. A
/// pane opened beside a sidebar widened while it was closed gives way, and
/// hiding the sidebar mid-drag ends the hold.
pub(crate) fn the_sidebar_edge_drags(mut cx: HeadlessAppContext) {
    let lulu = crate::boards::repo();
    let rig = rig(&mut cx, 1300., 0, true, None, |window, cx| {
        vec![session(window, cx, &lulu, Some("s-1"), None)]
    });

    the_edge_follows_the_pointer(&mut cx, &rig);
    the_transcript_keeps_its_least(&mut cx, &rig);
    a_pane_opened_later_gives_way(&mut cx, &rig);
    hiding_ends_the_hold(&mut cx, &rig);
    a_floating_sidebar_has_no_edge(&mut cx, &lulu);
}

/// The sidebar's width, and the width the session in front was told.
fn widths(cx: &mut HeadlessAppContext, rig: &Rig) -> (u32, u32) {
    cx.update(|cx| {
        (
            rig.shell.read(cx).dock().width().round() as u32,
            rig.sessions[0].read(cx).sidebar_width().round() as u32,
        )
    })
}

/// The sidebar follows the pointer between 200 and 420 px, and a double
/// click puts it back to 260.
fn the_edge_follows_the_pointer(cx: &mut HeadlessAppContext, rig: &Rig) {
    let handle = rig.handle;
    assert_eq!(widths(cx, rig), (260, 260));
    drag_edge(cx, handle, "sidebar-edge", 330., 1);
    assert_eq!(
        widths(cx, rig),
        (330, 330),
        "the sidebar follows the pointer"
    );
    drag_edge(cx, handle, "sidebar-edge", 40., 1);
    assert_eq!(widths(cx, rig), (200, 200), "never under 200 px");
    drag_edge(cx, handle, "sidebar-edge", 1000., 1);
    assert_eq!(widths(cx, rig), (420, 420), "never over 420 px");
    drag_edge(cx, handle, "sidebar-edge", 0., 2);
    assert_eq!(widths(cx, rig), (260, 260), "a double click puts it back");
}

/// With the pane open the transcript keeps its least; the pane's edge puts
/// its width back the same way.
fn the_transcript_keeps_its_least(cx: &mut HeadlessAppContext, rig: &Rig) {
    let handle = rig.handle;
    // With the pane open at 600 px the transcript keeps its 360 px: the
    // sidebar stops at 1300 − 600 − 360, and the pane does not move.
    cx.update_window(handle.into(), |_, window, cx| {
        rig.sessions[0].update(cx, |session_view, cx| {
            session_view.set_pane_width(600., cx);
            session_view.open_pane(lulu_app::views::Tab::Changes, window, cx);
        });
    })
    .unwrap();
    render(cx, handle);
    drag_edge(cx, handle, "sidebar-edge", 420., 1);
    assert_eq!(
        widths(cx, rig),
        (340, 340),
        "the transcript keeps its least"
    );
    let pane = cx.update(|cx| rig.sessions[0].read(cx).pane_width().round() as u32);
    assert_eq!(pane, 600, "the pane keeps its width");

    // The pane's edge puts its width back the same way.
    drag_edge(cx, handle, "pane-edge", 0., 2);
    let pane = cx.update(|cx| rig.sessions[0].read(cx).pane_width().round() as u32);
    assert_eq!(pane, 480, "a double click on the pane's edge puts it back");
}

/// A pane opened beside a sidebar widened while it was closed gives way, and
/// a double click goes back only as far as the room allows.
fn a_pane_opened_later_gives_way(cx: &mut HeadlessAppContext, rig: &Rig) {
    let handle = rig.handle;
    // A pane opened beside a sidebar widened while it was closed gives way:
    // it keeps its 600 px for later, and is drawn 1300 − 420 − 360 wide.
    cx.update_window(handle.into(), |_, window, cx| {
        rig.sessions[0].update(cx, |session_view, cx| session_view.close_pane(window, cx));
    })
    .unwrap();
    render(cx, handle);
    drag_edge(cx, handle, "sidebar-edge", 420., 1);
    assert_eq!(widths(cx, rig), (420, 420));
    cx.update_window(handle.into(), |_, window, cx| {
        rig.sessions[0].update(cx, |session_view, cx| {
            session_view.set_pane_width(600., cx);
            session_view.open_pane(lulu_app::views::Tab::Changes, window, cx);
        });
    })
    .unwrap();
    render(cx, handle);
    let drawn = bounds_of(cx, handle, "pane").size.width.as_f32().round() as u32;
    assert_eq!(drawn, 520, "the pane gives the transcript its least");
    let pane = cx.update(|cx| rig.sessions[0].read(cx).pane_width().round() as u32);
    assert_eq!(pane, 600, "and keeps the width it was dragged to");

    // A double click goes back only as far as the room allows: with the
    // pane at 760 px and the sidebar at 200, 1300 − 740 − 360 is 200.
    drag_edge(cx, handle, "sidebar-edge", 0., 1);
    cx.update(|cx| {
        rig.sessions[0].update(cx, |session_view, cx| session_view.set_pane_width(760., cx));
    });
    render(cx, handle);
    drag_edge(cx, handle, "sidebar-edge", 0., 2);
    assert_eq!(
        widths(cx, rig),
        (200, 200),
        "the double click keeps the room"
    );
}

/// Hiding the sidebar mid-drag ends the hold.
fn hiding_ends_the_hold(cx: &mut HeadlessAppContext, rig: &Rig) {
    let handle = rig.handle;
    // Hiding the sidebar mid-drag ends the hold: a move after it changes
    // nothing, and the sidebar comes back at the width it had.
    cx.update(|cx| {
        rig.sessions[0].update(cx, |session_view, cx| session_view.set_pane_width(480., cx));
    });
    let toggle = |cx: &mut HeadlessAppContext| {
        cx.update_window(handle.into(), |_, window, cx| {
            window.dispatch_action(
                Box::new(lulu_app::keymap::Do(lulu_app::keymap::Act::ToggleSidebar)),
                cx,
            );
        })
        .unwrap();
        render(cx, handle);
    };
    let from = bounds_of(cx, handle, "sidebar-edge").center();
    cx.update_window(handle.into(), |_, window, cx| {
        use gpui_kit::{InputEvent as _, Modifiers, MouseButton, MouseDownEvent};
        window.dispatch_event(
            MouseDownEvent {
                button: MouseButton::Left,
                position: from,
                modifiers: Modifiers::none(),
                click_count: 1,
                first_mouse: false,
            }
            .to_platform_input(),
            cx,
        );
    })
    .unwrap();
    toggle(cx);
    cx.update_window(handle.into(), |_, window, cx| {
        use gpui_kit::{InputEvent as _, Modifiers, MouseButton, MouseMoveEvent};
        window.dispatch_event(
            MouseMoveEvent {
                position: gpui_kit::point(px(380.), from.y),
                pressed_button: Some(MouseButton::Left),
                modifiers: Modifiers::none(),
            }
            .to_platform_input(),
            cx,
        );
    })
    .unwrap();
    toggle(cx);
    assert_eq!(
        widths(cx, rig),
        (200, 200),
        "a hidden sidebar does not drag"
    );
}

/// A floating sidebar does not drag: it has no edge.
fn a_floating_sidebar_has_no_edge(cx: &mut HeadlessAppContext, lulu: &Path) {
    // A floating sidebar does not drag: it has no edge.
    let narrow = rig(cx, 900., 0, true, None, |window, cx| {
        vec![session(window, cx, lulu, Some("s-2"), None)]
    });
    assert!(!has(cx, narrow.handle, "sidebar-edge"));
}
