//! The zoom's steps, the switch and its key, and a click that chooses, opens and pans.

use super::*;

/// The zoom's every way in: the control's `−` and `+` (inert at their
/// ends), the keys `=` `-` `0` on the plane (and not `⌘=`, which is the
/// text's size), `⌘` with the wheel and a pinch about the pointer, Fit; at
/// Far a click chooses a turn, a double click and `enter` fit it; a press on
/// the turn rail goes to a turn; the `Follow` chip follows again.
pub(crate) fn the_zoom_steps_fits_and_follows(mut cx: HeadlessAppContext) {
    cx.update(lulu_app::keymap::bind);
    let (handle, session_view) = shapes_session(&mut cx, 1440.);
    the_control_and_the_keys(&mut cx, handle, &session_view);
    the_wheel_and_a_pinch(&mut cx, handle, &session_view);
    far_fits_a_turn(&mut cx, handle, &session_view);
    let _long = a_long_session_follows(&mut cx);
}

fn zoom(cx: &mut HeadlessAppContext, session_view: &Entity<SessionView>) -> Zoom {
    cx.update(|cx| session_view.read(cx).trace_state().zoom())
}

/// The control, inert at its ends, then the plane's keys and Fit.
fn the_control_and_the_keys(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    session_view: &Entity<SessionView>,
) {
    // The control, inert at its ends.
    click(cx, handle, "trace-zoom-in");
    assert_eq!(zoom(cx, session_view), Zoom::Near, "inert at Near");
    click(cx, handle, "trace-zoom-out");
    click(cx, handle, "trace-zoom-out");
    assert_eq!(zoom(cx, session_view), Zoom::Far);
    click(cx, handle, "trace-zoom-out");
    assert_eq!(zoom(cx, session_view), Zoom::Far, "inert at Far");
    click(cx, handle, "trace-zoom-in");
    assert_eq!(zoom(cx, session_view), Zoom::Mid);
    // The keys, once the plane has the keyboard.
    press_ground(cx, handle);
    press_key(cx, handle, "=");
    assert_eq!(zoom(cx, session_view), Zoom::Near);
    press_key(cx, handle, "-");
    assert_eq!(zoom(cx, session_view), Zoom::Mid);
    let size = cx.update(|cx| lulu_app::theme::tokens(cx).size);
    press_key(cx, handle, "cmd-=");
    assert_eq!(zoom(cx, session_view), Zoom::Mid, "⌘= is the text's size");
    assert_ne!(cx.update(|cx| lulu_app::theme::tokens(cx).size), size);
    press_key(cx, handle, "cmd-0");
    assert_eq!(cx.update(|cx| lulu_app::theme::tokens(cx).size), size);
    press_key(cx, handle, "0");
    assert_eq!(
        zoom(cx, session_view),
        Zoom::Mid,
        "Fit: the turn does not fit at Near"
    );
}

/// `⌘` with the wheel, a step for each threshold crossed, then a pinch.
fn the_wheel_and_a_pinch(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    session_view: &Entity<SessionView>,
) {
    // ⌘ with the wheel: a step for each threshold crossed.
    let plane = bounds_of(cx, handle, "trace-plane");
    let at = plane.center();
    // A throw of the wheel begins with its first event (`began`).
    let wheel = |cx: &mut HeadlessAppContext, dy: f32, began: bool| {
        cx.update_window(handle.into(), |_, window, cx| {
            window.dispatch_event(
                gpui_kit::PlatformInput::ScrollWheel(gpui_kit::ScrollWheelEvent {
                    position: at,
                    delta: gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(dy))),
                    modifiers: gpui_kit::Modifiers {
                        platform: true,
                        ..Default::default()
                    },
                    touch_phase: if began {
                        gpui_kit::TouchPhase::Started
                    } else {
                        gpui_kit::TouchPhase::Moved
                    },
                }),
                cx,
            );
        })
        .unwrap();
        render(cx, handle);
    };
    wheel(cx, 30., true);
    assert_eq!(zoom(cx, session_view), Zoom::Mid, "not yet a step");
    wheel(cx, 40., false);
    assert_eq!(zoom(cx, session_view), Zoom::Near, "a step nearer");
    wheel(cx, -90., false);
    assert_eq!(
        zoom(cx, session_view),
        Zoom::Near,
        "the rest of the throw is no step"
    );
    wheel(cx, -70., true);
    assert_eq!(zoom(cx, session_view), Zoom::Mid, "a new throw steps");
    // A pinch, the pointer on the plane (a pinch after a key is the
    // pointer's again once it moves).
    cx.update_window(handle.into(), |_, window, cx| {
        window.hover("trace-plane", cx);
    })
    .unwrap();
    let pinch = |cx: &mut HeadlessAppContext, delta: f32| {
        cx.update_window(handle.into(), |_, window, cx| {
            window.dispatch_event(
                gpui_kit::PlatformInput::Pinch(gpui_kit::PinchEvent {
                    position: at,
                    delta,
                    modifiers: gpui_kit::Modifiers::default(),
                    phase: gpui_kit::TouchPhase::Moved,
                }),
                cx,
            );
        })
        .unwrap();
        render(cx, handle);
    };
    pinch(cx, -0.25);
    assert_eq!(zoom(cx, session_view), Zoom::Far, "a pinch in, farther");
    pinch(cx, 0.25);
    assert_eq!(zoom(cx, session_view), Zoom::Mid);
}

/// At Far a click chooses a turn; a double click and `enter` fit it.
fn far_fits_a_turn(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    session_view: &Entity<SessionView>,
) {
    // Far: a click chooses the turn, a double click fits it; enter too.
    click(cx, handle, "trace-zoom-out");
    click(cx, handle, ("trace-frame", 0usize));
    assert_eq!(selected(cx, handle, ("trace-frame", 0usize)), Some(true));
    cx.update_window(handle.into(), |_, window, cx| {
        window.double_click(("trace-frame", 0usize), cx);
    })
    .unwrap();
    render(cx, handle);
    assert_eq!(zoom(cx, session_view), Zoom::Mid, "fitted");
    click(cx, handle, "trace-zoom-out");
    click(cx, handle, ("trace-frame", 0usize));
    press_key(cx, handle, "enter");
    assert_eq!(
        zoom(cx, session_view),
        Zoom::Mid,
        "enter fits the turn chosen"
    );
}

/// A long session: the timeline goes to the first turn, Follow to the newest.
fn a_long_session_follows(
    cx: &mut HeadlessAppContext,
) -> (WindowHandle<Root>, Entity<SessionView>) {
    // A long session: the timeline goes to the first turn, and a running
    // turn's Follow chip brings the newest back.
    let (handle, session_view) = sessions_of(
        cx,
        vec![
            ("explain the turn reducer", short_turn()),
            ("run the shell card tests", calls_turn()),
            ("tidy the shell card's words", crowded_turn()),
            ("run them again", running_turn()),
        ],
    );
    click(cx, handle, ("timeline-turn", 0usize));
    let (frame, plane) = (
        bounds_of(cx, handle, ("trace-frame", 0usize)),
        bounds_of(cx, handle, "trace-plane"),
    );
    assert!(
        frame.top() >= plane.top() && frame.top() < plane.bottom(),
        "the top"
    );
    cx.update(|cx| assert!(!session_view.read(cx).trace_state().is_following()));
    assert!(has(cx, handle, "trace-follow"));
    click(cx, handle, "trace-follow");
    cx.update(|cx| assert!(session_view.read(cx).trace_state().is_following()));
    assert!(!has(cx, handle, "trace-follow"), "it follows");
    let last = bounds_of(cx, handle, ("trace-frame", 4usize));
    let plane = bounds_of(cx, handle, "trace-plane");
    assert!(
        last.bottom() <= plane.bottom() + px(1.),
        "the newest in view"
    );
    (handle, session_view)
}

/// The switch puts the trace on and the chat back, as `⇧⌘T` does; under the
/// width where the strip is tight its parts are icons alone.
pub(crate) fn the_switch_and_its_key_change_the_view(mut cx: HeadlessAppContext) {
    cx.update(lulu_app::keymap::bind);
    let (handle, session_view) = {
        let mut session_view = None;
        let handle = open(&mut cx, 1440., repo(), &mut session_view);
        (handle, session_view.unwrap())
    };
    cx.update(|cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.begin_turn("explain the turn reducer", cx);
        });
    });
    play(&mut cx, handle, &session_view, short_turn());
    render(&mut cx, handle);
    assert_eq!(
        cx.update(|cx| session_view.read(cx).view()),
        CentreColumn::Chat,
        "it starts on the chat"
    );
    let wide = bounds_of(&mut cx, handle, "view-trace").size.width.as_f32();
    cx.update_window(handle.into(), |_, window, cx| {
        window.click("view-trace", cx);
    })
    .unwrap();
    render(&mut cx, handle);
    assert_eq!(
        cx.update(|cx| session_view.read(cx).view()),
        CentreColumn::Trace
    );
    assert!(has(&mut cx, handle, "trace-plane"));
    cx.update_window(handle.into(), |_, window, cx| {
        window.press("cmd-shift-t", cx);
    })
    .unwrap();
    render(&mut cx, handle);
    assert_eq!(
        cx.update(|cx| session_view.read(cx).view()),
        CentreColumn::Chat,
        "the key toggles"
    );
    assert!(has(&mut cx, handle, "transcript"));
    cx.update_window(handle.into(), |_, window, cx| {
        window.press("cmd-shift-t", cx);
    })
    .unwrap();
    render(&mut cx, handle);
    assert_eq!(
        cx.update(|cx| session_view.read(cx).view()),
        CentreColumn::Trace
    );
    // A cleared conversation is back on the chat.
    cx.update(|cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.apply_events(vec![AgentEvent::SessionCleared], cx);
        });
    });
    assert_eq!(
        cx.update(|cx| session_view.read(cx).view()),
        CentreColumn::Chat
    );

    // A narrow window: the same icon buttons, as wide as at full width.
    let mut narrow = None;
    let small = open(&mut cx, 700., repo(), &mut narrow);
    render(&mut cx, small);
    let tight = bounds_of(&mut cx, small, "view-trace").size.width.as_f32();
    assert!(
        tight < 30. && (wide - tight).abs() < 0.5,
        "icons alone, at every width: {tight} against {wide}"
    );
    assert_eq!(
        label_of(&mut cx, small, "view-trace"),
        "Trace",
        "it still names itself"
    );
}

/// At full width a click on a node chooses it and opens its step in the
/// pane beside, at every width. A click on the ground clears the choice, and a drag pans the plane
/// and stops it following.
pub(crate) fn a_click_chooses_and_opens_and_the_ground_pans(mut cx: HeadlessAppContext) {
    let (handle, session_view) = fan_sized(&mut cx, 1440., 1080.);
    let model = a_click_chooses_and_opens(&mut cx, handle, &session_view);
    the_ground_clears_and_pans(&mut cx, handle, &session_view);
    a_press_on_a_card_pans(&mut cx, handle, &session_view, model);
    the_wheel_pans(&mut cx, handle, &session_view);
    the_plane_stays_in_view(&mut cx, handle, &session_view);
}

/// A click on the run, a double click, a click on a request, then `esc`;
/// gives the request.
fn a_click_chooses_and_opens(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    session_view: &Entity<SessionView>,
) -> NodeId {
    let run = node_of(cx, session_view, call("c"));
    cx.update_window(handle.into(), |_, window, cx| window.click(card(run), cx))
        .unwrap();
    render(cx, handle);
    cx.update(|cx| {
        let session_view = session_view.read(cx);
        assert_eq!(session_view.trace_state().chosen(), Some(run));
        assert!(session_view.pane_open(), "the pane opens on its step");
        assert_eq!(session_view.pane_step(), Some(call_key(0, "c")));
        assert_eq!(session_view.view(), CentreColumn::Trace, "beside the plane");
    });
    // The second click of a double click at full width is nothing: the
    // plane narrowed under it, and the run chosen stayed where it was.
    let at = bounds_of(cx, handle, card(run)).center();
    cx.update_window(handle.into(), |_, window, cx| {
        window.double_click(card(run), cx);
    })
    .unwrap();
    render(cx, handle);
    let after = bounds_of(cx, handle, card(run)).center();
    assert!(
        (after.x - at.x).abs() < px(1.) && (after.y - at.y).abs() < px(1.),
        "the chosen card did not move: {at:?} to {after:?}"
    );
    cx.update(|cx| assert_eq!(session_view.read(cx).trace_state().chosen(), Some(run)));
    // The request has no step: chosen, and the pane shows its page.
    let model = node_of(
        cx,
        session_view,
        |node| matches!(&node.kind, NodeKind::Request(facts) if facts.n == 2),
    );
    cx.update_window(handle.into(), |_, window, cx| window.click(card(model), cx))
        .unwrap();
    render(cx, handle);
    cx.update(|cx| assert_eq!(session_view.read(cx).trace_state().chosen(), Some(model)));
    cx.update(|cx| {
        assert_eq!(
            session_view.read(cx).pane_step(),
            Some(StepKey::Node { turn: 0, id: model })
        );
    });
    // `esc` on the plane closes the pane, which gives the plane its width
    // back.
    press_key(cx, handle, "escape");
    cx.update(|cx| assert!(!session_view.read(cx).pane_open()));
    model
}

/// A click on the ground clears the choice; a drag moves the plane.
fn the_ground_clears_and_pans(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    session_view: &Entity<SessionView>,
) {
    // The ground: a click clears the choice; a drag moves the plane.
    let plane = bounds_of(cx, handle, "trace-plane");
    let ground = gpui_kit::point(plane.left() + px(12.), plane.bottom() - px(12.));
    let before = cx
        .update(|cx| session_view.read(cx).trace_state().pan())
        .unwrap();
    cx.update_window(handle.into(), |_, window, cx| {
        window.drag(ground, ground, cx);
    })
    .unwrap();
    render(cx, handle);
    cx.update(|cx| {
        assert_eq!(
            session_view.read(cx).trace_state().chosen(),
            None,
            "cleared"
        );
    });
    cx.update_window(handle.into(), |_, window, cx| {
        window.drag(
            ground,
            gpui_kit::point(ground.x + px(40.), ground.y - px(60.)),
            cx,
        );
    })
    .unwrap();
    render(cx, handle);
    cx.update(|cx| {
        let state = session_view.read(cx).trace_state();
        let after = state.pan().unwrap();
        assert!(
            (after.x - before.x - 40.).abs() < 1. && (after.y - before.y + 60.).abs() < 1.,
            "{before:?} to {after:?}"
        );
        assert!(!state.is_following(), "the reader moved it");
    });
}

/// A press on a card that moves pans the plane, and chooses nothing.
fn a_press_on_a_card_pans(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    session_view: &Entity<SessionView>,
    model: NodeId,
) {
    // A press on a card that moves pans the plane too, and chooses nothing.
    let model_at = bounds_of(cx, handle, card(model)).center();
    let pan = cx
        .update(|cx| session_view.read(cx).trace_state().pan())
        .unwrap();
    cx.update_window(handle.into(), |_, window, cx| {
        window.drag(
            model_at,
            gpui_kit::point(model_at.x, model_at.y - px(50.)),
            cx,
        );
    })
    .unwrap();
    render(cx, handle);
    cx.update(|cx| {
        let state = session_view.read(cx).trace_state();
        let moved = state.pan().unwrap();
        assert!((moved.y - pan.y + 50.).abs() < 1., "{pan:?} to {moved:?}");
        assert_eq!(state.chosen(), None, "a pan, not a click");
    });
}

/// The wheel pans; a wheel event that moves nothing is no pan.
fn the_wheel_pans(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    session_view: &Entity<SessionView>,
) {
    // The wheel pans, a real wheel event; one that moves nothing (the end of
    // a trackpad's gesture) is no pan.
    let pan = cx
        .update(|cx| session_view.read(cx).trace_state().pan())
        .unwrap();
    cx.update_window(handle.into(), |_, window, cx| {
        window.scroll(
            "trace-plane",
            gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(-30.))),
            cx,
        );
    })
    .unwrap();
    render(cx, handle);
    let wheeled = cx
        .update(|cx| session_view.read(cx).trace_state().pan())
        .unwrap();
    assert!(
        (wheeled.y - pan.y + 30.).abs() < 1.,
        "{pan:?} to {wheeled:?}"
    );
    cx.update(|cx| session_view.update(cx, |session_view, _| session_view.follow_trace_again()));
    cx.update_window(handle.into(), |_, window, cx| {
        window.scroll(
            "trace-plane",
            gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(0.))),
            cx,
        );
    })
    .unwrap();
    render(cx, handle);
    cx.update(|cx| {
        assert!(
            session_view.read(cx).trace_state().is_following(),
            "a wheel event that moves nothing leaves it following"
        );
    });
}

/// However far it is panned, the session stays in view.
fn the_plane_stays_in_view(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    session_view: &Entity<SessionView>,
) {
    // The plane never leaves the view.
    cx.update(|cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.pan_trace(0., -100_000., cx);
        });
    });
    render(cx, handle);
    let frame = bounds_of(cx, handle, ("trace-frame", 0usize));
    let plane = bounds_of(cx, handle, "trace-plane");
    assert!(
        frame.bottom() > plane.top() + px(40.),
        "the session stays in view"
    );
}
