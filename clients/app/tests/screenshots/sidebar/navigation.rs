//! Moving between sessions: plus on the search row, ctrl-tab, back and forward.

use super::*;

/// `+` on the search row starts a session in the workspace of the one in
/// front, whichever workspace that is; it is a stop of the keyboard before the
/// view button.
pub(crate) fn plus_on_the_search_row_starts_a_session_in_the_workspace_in_front(
    mut cx: HeadlessAppContext,
) {
    let (lulu, coco) = (crate::boards::repo(), folder("coco-mcp-inspector"));
    // An empty session in each workspace: with one there already, a new
    // session is that one, so which workspace was meant shows in which comes
    // to the front.
    let rig = rig(&mut cx, 1440., 2, true, None, |window, cx| {
        vec![
            session(window, cx, &lulu, None, None),
            session(window, cx, &coco, None, None),
            session(window, cx, &coco, Some("s-bridge"), None),
            session(window, cx, &lulu, Some("s-run"), None),
        ]
    });
    let handle = rig.handle;
    cx.update_window(handle.into(), |_, window, cx| {
        rig.shell.update(cx, |shell, cx| {
            shell.run(
                lulu_app::keymap::Act::View(lulu_app::directory::SidebarList::Time),
                window,
                cx,
            );
        });
    })
    .unwrap();
    render(&mut cx, handle);
    // The coco session is in front: its workspace is the one named.
    assert_eq!(rig.front(&mut cx), 2);
    assert_eq!(
        label_of(&mut cx, handle, "search-new"),
        "New session in coco-mcp-inspector"
    );
    click(&mut cx, handle, "search-new");
    assert_eq!(rig.front(&mut cx), 1, "coco's empty session");
    // In front now: the other workspace's session, so `+` names it.
    cx.update_window(handle.into(), |_, window, cx| {
        rig.shell
            .update(cx, |shell, cx| shell.switch_to(3, window, cx));
    })
    .unwrap();
    render(&mut cx, handle);
    assert_eq!(
        label_of(&mut cx, handle, "search-new"),
        "New session in lulu-coding-agent"
    );
    click(&mut cx, handle, "search-new");
    assert_eq!(rig.front(&mut cx), 0, "lulu's empty session");

    // The keyboard: `⇥` from the search field reaches the `+`, then the view
    // button, then the rows.
    press(&mut cx, handle, "cmd-shift-f");
    press(&mut cx, handle, "tab");
    assert!(cx
        .update_window(handle.into(), |_, window, cx| {
            rig.shell.read(cx).row_is_focused("search-new", window)
        })
        .unwrap());
    press(&mut cx, handle, "down");
    assert!(cx
        .update_window(handle.into(), |_, window, cx| {
            rig.shell.read(cx).row_is_focused("view-menu", window)
        })
        .unwrap());

    // With no session in front the label names what `⌘N` will use: the first
    // workspace, not nothing.
    let none = self::rig(&mut cx, 1440., 0, true, None, |_, _| Vec::new());
    cx.update_window(none.handle.into(), |_, window, cx| {
        none.shell.update(cx, |shell, cx| {
            shell.run(
                lulu_app::keymap::Act::View(lulu_app::directory::SidebarList::Time),
                window,
                cx,
            );
        });
    })
    .unwrap();
    render(&mut cx, none.handle);
    assert!(cx.update(|cx| none.shell.read(cx).sessions().front().is_none()));
    assert_eq!(
        label_of(&mut cx, none.handle, "search-new"),
        "New session in lulu-coding-agent"
    );
}

/// `ctrl-tab` and `ctrl-shift-tab` cycle the open sessions in the order they
/// were last in front, across workspaces, with a chooser while `ctrl` is held.
pub(crate) fn ctrl_tab_cycles_the_recent_sessions_across_workspaces(mut cx: HeadlessAppContext) {
    let (lulu, coco) = (crate::boards::repo(), folder("coco-mcp-inspector"));
    let rig = rig(&mut cx, 1440., 0, true, None, |window, cx| {
        vec![
            session(window, cx, &lulu, Some("s-run"), None),
            session(window, cx, &coco, Some("s-bridge"), None),
            session(window, cx, &lulu, Some("s-1"), None),
            session(window, cx, &coco, Some("s-3"), None),
        ]
    });

    the_chooser_lists_the_recent(&mut cx, &rig);
    letting_go_and_back_and_forth(&mut cx, &rig);
    nowhere_to_go_and_the_window_leaving(&mut cx, &rig);
    the_list_is_by_session(&mut cx, &rig);
}

/// The open sessions, most recently in front first.
fn recent(cx: &mut HeadlessAppContext, rig: &Rig) -> Vec<usize> {
    cx.update(|cx| rig.shell.read(cx).recent_open_sessions())
}

/// `ctrl` let go.
fn release(cx: &mut HeadlessAppContext, rig: &Rig) {
    use gpui_kit::{Capslock, Modifiers, ModifiersChangedEvent, PlatformInput};
    let handle = rig.handle;
    cx.update_window(handle.into(), |_, window, cx| {
        window.dispatch_event(
            PlatformInput::ModifiersChanged(ModifiersChangedEvent {
                modifiers: Modifiers::none(),
                capslock: Capslock { on: false },
            }),
            cx,
        );
    })
    .unwrap();
    render(cx, handle);
}

/// The chooser's rows that are marked.
fn marked(cx: &mut HeadlessAppContext, rig: &Rig) -> Vec<usize> {
    let handle = rig.handle;
    (0..4_usize)
        .filter(|at| {
            cx.update_window(handle.into(), |_, window, _| {
                window
                    .try_find(("recent-row", *at))
                    .and_then(|found| found.selected())
            })
            .unwrap()
                == Some(true)
        })
        .collect()
}

/// `ctrl-tab` reaches the session before this one, across workspaces, and
/// the chooser lists every session in that order, each row a sidebar row's
/// shape, with the one reached marked; `ctrl` held goes further back.
fn the_chooser_lists_the_recent(cx: &mut HeadlessAppContext, rig: &Rig) {
    let handle = rig.handle;
    // Adopted in order, each brought to the front, then the first again: the
    // list is the order they were last in front.
    assert_eq!(recent(cx, rig), [0, 3, 2, 1]);
    assert!(!has(cx, handle, "recent-overlay"));

    // `ctrl-tab`: the session before this one, across workspaces (the fourth
    // is coco's, the first lulu's); the chooser lists every session in that
    // order with the one reached marked.
    press(cx, handle, "ctrl-tab");
    assert_eq!(rig.front(cx), 3);
    assert!(cx.update(|cx| rig.shell.read(cx).history().is_cycling()));
    assert!(has(cx, handle, "recent-overlay"));
    let rows: Vec<(String, String)> = (0..4_usize)
        .map(|at| {
            (
                label_of(cx, handle, ("recent-row", at)),
                value_of(cx, handle, ("recent-row", at)),
            )
        })
        .collect();
    assert_eq!(
        rows,
        [
            (
                "Shell card says esc skip".into(),
                "lulu-coding-agent".into()
            ),
            (
                "Headless screenshot flows".into(),
                "coco-mcp-inspector".into()
            ),
            (
                "Chips take syn_* colours".into(),
                "lulu-coding-agent".into()
            ),
            ("Refactor the bridge".into(), "coco-mcp-inspector".into()),
        ],
        "one row per session, in the order they were last in front"
    );
    // Each row is a sidebar row's shape: the workspace's name in its label,
    // and its value says the state before the workspace once there is one.
    for (at, name) in [
        "lulu-coding-agent",
        "coco-mcp-inspector",
        "lulu-coding-agent",
        "coco-mcp-inspector",
    ]
    .into_iter()
    .enumerate()
    {
        assert_eq!(label_of(cx, handle, ("recent-workspace", at)), name);
    }
    rig.begin(cx, 1, "refactor the bridge");
    assert_eq!(
        value_of(cx, handle, ("recent-row", 3_usize)),
        "running · coco-mcp-inspector"
    );
    rig.play(
        cx,
        1,
        vec![
            crate::boards::text("Done."),
            AgentEvent::Done {
                input_tokens: 1,
                output_tokens: 1,
            },
            AgentEvent::TurnIdle,
        ],
    );
    assert_eq!(marked(cx, rig), [1]);
    // Another press with `ctrl` held goes one further back, and the list is
    // not rewritten on the way.
    press(cx, handle, "ctrl-tab");
    assert_eq!(rig.front(cx), 2);
    assert_eq!(marked(cx, rig), [2]);
    press(cx, handle, "ctrl-shift-tab");
    assert_eq!(rig.front(cx), 3, "shift reverses it");
    assert_eq!(marked(cx, rig), [1]);
    assert_eq!(recent(cx, rig), [0, 3, 2, 1], "nothing reordered mid-cycle");
}

/// `ctrl` let go ends the cycle; `ctrl-tab` and `ctrl-shift-tab` go back and
/// forth, and a click on a row brings its session to the front too.
fn letting_go_and_back_and_forth(cx: &mut HeadlessAppContext, rig: &Rig) {
    let handle = rig.handle;
    // `ctrl` let go: the chooser is gone and the session reached is the one
    // last in front.
    release(cx, rig);
    assert!(!has(cx, handle, "recent-overlay"));
    assert!(!cx.update(|cx| rig.shell.read(cx).history().is_cycling()));
    assert_eq!(rig.front(cx), 3);
    assert_eq!(recent(cx, rig), [3, 0, 2, 1]);

    // Back and forth: `ctrl-tab` reaches the one just left, and again.
    press(cx, handle, "ctrl-tab");
    release(cx, rig);
    assert_eq!(rig.front(cx), 0);
    assert_eq!(recent(cx, rig), [0, 3, 2, 1]);
    press(cx, handle, "ctrl-tab");
    release(cx, rig);
    assert_eq!(rig.front(cx), 3);

    // `ctrl-shift-tab` first goes to the session least recently in front.
    press(cx, handle, "ctrl-shift-tab");
    assert_eq!(rig.front(cx), 1);
    assert_eq!(marked(cx, rig), [3]);
    release(cx, rig);
    assert_eq!(recent(cx, rig), [1, 3, 0, 2]);

    // Clicking a row of the sidebar is a session coming to the front too.
    click(cx, handle, ("session", 0_usize));
    assert_eq!(recent(cx, rig)[0], rig.front(cx));
}

/// With one session there is nowhere to go; the window leaving the front
/// while `ctrl` is held ends the cycle.
fn nowhere_to_go_and_the_window_leaving(cx: &mut HeadlessAppContext, rig: &Rig) {
    let handle = rig.handle;
    // With one session open there is nowhere to go.
    let alone = rig_at_one(cx);
    press(cx, alone.handle, "ctrl-tab");
    assert!(!has(cx, alone.handle, "recent-overlay"));
    assert_eq!(alone.front(cx), 0);

    // The window leaving the front while `ctrl` is held: the release is never
    // heard, so the cycle ends as if it had been, and the session reached is
    // the one last in front (and the next click moves the list as ever).
    press(cx, handle, "ctrl-tab");
    assert!(cx.update(|cx| rig.shell.read(cx).history().is_cycling()));
    let reached = rig.front(cx);
    cx.update(|cx| {
        rig.shell
            .update(cx, |shell, cx| shell.set_active(false, cx));
    });
    render(cx, handle);
    assert!(!cx.update(|cx| rig.shell.read(cx).history().is_cycling()));
    assert!(!has(cx, handle, "recent-overlay"));
    assert_eq!(recent(cx, rig)[0], reached);
    cx.update(|cx| {
        rig.shell.update(cx, |shell, cx| shell.set_active(true, cx));
    });
    render(cx, handle);
}

/// Moving a workspace disturbs nothing, and a session closed mid-cycle
/// leaves the chooser and the cycle where they were.
fn the_list_is_by_session(cx: &mut HeadlessAppContext, rig: &Rig) {
    let handle = rig.handle;
    // Moving a workspace in the sidebar disturbs nothing: the list is by
    // session, not by place.
    let before = recent(cx, rig);
    cx.update(|cx| {
        rig.shell
            .update(cx, |shell, cx| shell.move_workspace(0, 1, cx));
    });
    render(cx, handle);
    assert_eq!(recent(cx, rig), before, "a workspace moved");
    let front_id = |cx: &mut HeadlessAppContext| {
        cx.update(|cx| {
            rig.shell
                .read(cx)
                .sessions()
                .front()
                .and_then(|front| front.read(cx).current.clone())
        })
    };

    // A session closed mid-cycle leaves the chooser and the cycle where they
    // were: the mark stays on the session it was on, and the next press goes
    // on from there. Two presses reach the third of the list; the second goes.
    press(cx, handle, "ctrl-tab");
    press(cx, handle, "ctrl-tab");
    let (standing, order) = (front_id(cx), recent(cx, rig));
    assert_eq!(marked(cx, rig), [2]);
    cx.update_window(handle.into(), |_, window, cx| {
        rig.shell
            .update(cx, |shell, cx| shell.close_session(order[1], window, cx));
    })
    .unwrap();
    render(cx, handle);
    assert!(cx.update(|cx| rig.shell.read(cx).history().is_cycling()));
    assert_eq!(front_id(cx), standing, "the same session in front");
    assert_eq!(recent(cx, rig).len(), 3, "out of the list");
    assert!(!has(cx, handle, ("recent-row", 3_usize)), "and the chooser");
    assert_eq!(marked(cx, rig).len(), 1);
    assert_eq!(marked(cx, rig), [1], "the mark follows the session");
    // The next press goes on from there, not to a session that is gone.
    press(cx, handle, "ctrl-tab");
    assert_ne!(front_id(cx), standing);
    assert!(front_id(cx).is_some());
    release(cx, rig);
    assert!(!has(cx, handle, "recent-overlay"));
    assert_eq!(recent(cx, rig)[0], rig.front(cx));
}

fn rig_at_one(cx: &mut HeadlessAppContext) -> Rig {
    let lulu = crate::boards::repo();
    rig(cx, 1440., 0, true, None, |window, cx| {
        vec![session(window, cx, &lulu, Some("s-run"), None)]
    })
}

/// Three sessions (lulu, coco, lulu), the first in front: the history is
/// `[A, B, C, A]` with the cursor on the last.
fn rig_of_three(cx: &mut HeadlessAppContext, width: f32) -> Rig {
    let (lulu, coco) = (crate::boards::repo(), folder("coco-mcp-inspector"));
    rig(cx, width, 0, true, None, |window, cx| {
        vec![
            session(window, cx, &lulu, Some("s-run"), None),
            session(window, cx, &coco, Some("s-bridge"), None),
            session(window, cx, &lulu, Some("s-1"), None),
        ]
    })
}

/// Four sessions (lulu, coco, lulu, coco), the first in front: the history is
/// `[A, B, C, D, A]` with the cursor on the last.
fn rig_of_four(cx: &mut HeadlessAppContext) -> Rig {
    let (lulu, coco) = (crate::boards::repo(), folder("coco-mcp-inspector"));
    rig(cx, 1440., 0, true, None, |window, cx| {
        vec![
            session(window, cx, &lulu, Some("s-run"), None),
            session(window, cx, &coco, Some("s-bridge"), None),
            session(window, cx, &lulu, Some("s-1"), None),
            session(window, cx, &coco, Some("s-3"), None),
        ]
    })
}

/// Back and Forward (`app.md` §7): `⌘[` and `⌘]`, the title row's buttons and
/// the mouse's buttons walk the sessions that were in front; a session opened
/// after Back drops what was ahead; a `ctrl-tab` cycle records only where it
/// ends; closing a session takes it out of the walk; the composer and a sheet
/// do not keep the keys from it or take them.
pub(crate) fn back_and_forward_walk_the_sessions_that_were_in_front(mut cx: HeadlessAppContext) {
    let rig = rig_of_three(&mut cx, 1440.);

    the_buttons_and_the_keys(&mut cx, &rig);
    the_mouse_buttons(&mut cx, &rig);
    the_composer_and_help_keep_the_keys(&mut cx, &rig);
    a_cycle_records_where_it_ends(&mut cx);
    closing_takes_a_session_out(&mut cx);
    the_buttons_in_the_strip(&mut cx);
}

/// Whether the history can go `way`.
fn can(cx: &mut HeadlessAppContext, rig: &Rig, way: lulu_app::history::Way) -> bool {
    cx.update(|cx| rig.shell.read(cx).history().can_go(way))
}

/// Two buttons in the sidebar's title row; `⌘[` and `⌘]` walk back and
/// forward, and the buttons do what the keys do.
fn the_buttons_and_the_keys(cx: &mut HeadlessAppContext, rig: &Rig) {
    use lulu_app::history::Way;
    let handle = rig.handle;
    // Two buttons after the sidebar's toggle, in the sidebar's title row,
    // with the window controls' room before them.
    assert!(can(cx, rig, Way::Back) && !can(cx, rig, Way::Forward));
    assert_eq!(label_of(cx, handle, "history-back"), "Back");
    assert_eq!(label_of(cx, handle, "history-forward"), "Forward");
    let toggle = bounds_of(cx, handle, "sidebar-toggle");
    let back = bounds_of(cx, handle, "history-back");
    let forward = bounds_of(cx, handle, "history-forward");
    let sidebar = bounds_of(cx, handle, "sidebar");
    assert!(toggle.left().as_f32() >= 80., "after the window controls");
    assert!(back.left() >= toggle.right() && forward.left() >= back.right());
    assert!(forward.right() <= sidebar.right());
    for button in [toggle, back, forward] {
        assert!(button.bottom().as_f32() <= 34., "in the title row");
    }

    // `⌘[` three times goes back along the sessions that were in front; the
    // fourth has nowhere to go.
    for want in [2, 1, 0] {
        press(cx, handle, "cmd-[");
        assert_eq!(rig.front(cx), want);
    }
    press(cx, handle, "cmd-[");
    assert_eq!(rig.front(cx), 0);
    assert!(!can(cx, rig, Way::Back) && can(cx, rig, Way::Forward));

    // `⌘]` goes forward again; another session opened from here drops what
    // was ahead, and `⌘[` returns to where it was opened from.
    press(cx, handle, "cmd-]");
    assert_eq!(rig.front(cx), 1);
    cx.update_window(handle.into(), |_, window, cx| {
        rig.shell
            .update(cx, |shell, cx| shell.switch_to(2, window, cx));
    })
    .unwrap();
    render(cx, handle);
    assert!(!can(cx, rig, Way::Forward), "what was ahead was dropped");
    press(cx, handle, "cmd-[");
    assert_eq!(rig.front(cx), 1);

    // The buttons do what the keys do; one with nowhere to go does nothing.
    click(cx, handle, "history-back");
    assert_eq!(rig.front(cx), 0);
    click(cx, handle, "history-back");
    assert_eq!(rig.front(cx), 0, "nowhere to go");
    click(cx, handle, "history-forward");
    click(cx, handle, "history-forward");
    assert_eq!(rig.front(cx), 2);
    click(cx, handle, "history-forward");
    assert_eq!(rig.front(cx), 2, "nowhere to go");
    // Dim or not, a button keeps its words.
    assert_eq!(label_of(cx, handle, "history-forward"), "Forward");
}

/// The mouse's `direction` button, pressed over the session.
fn navigate(cx: &mut HeadlessAppContext, rig: &Rig, direction: gpui_kit::NavigationDirection) {
    use gpui_kit::{InputEvent as _, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent};
    let handle = rig.handle;
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        let position = gpui_kit::point(px(700.), px(400.));
        for event in [
            MouseMoveEvent {
                position,
                pressed_button: None,
                modifiers: Modifiers::none(),
            }
            .to_platform_input(),
            MouseDownEvent {
                button: MouseButton::Navigate(direction),
                position,
                modifiers: Modifiers::none(),
                click_count: 1,
                first_mouse: false,
            }
            .to_platform_input(),
        ] {
            window.dispatch_event(event, cx);
            window.render_frame(cx);
        }
    })
    .unwrap();
    render(cx, handle);
}

/// The mouse's back and forward buttons.
fn the_mouse_buttons(cx: &mut HeadlessAppContext, rig: &Rig) {
    use gpui_kit::NavigationDirection;
    // The mouse's back and forward buttons.
    navigate(cx, rig, NavigationDirection::Back);
    assert_eq!(rig.front(cx), 1);
    navigate(cx, rig, NavigationDirection::Forward);
    assert_eq!(rig.front(cx), 2);
}

/// The composer keeps `⌘[` and `⌘]` for the window, and under Help the keys
/// are not heard.
fn the_composer_and_help_keep_the_keys(cx: &mut HeadlessAppContext, rig: &Rig) {
    use gpui_kit::NavigationDirection;
    let handle = rig.handle;
    // The composer keeps `⌘[` and `⌘]` for the window: they are the editor's
    // block outdent and indent otherwise, and the message is left as typed.
    press(cx, handle, "cmd-[");
    assert_eq!(rig.front(cx), 1);
    cx.update_window(handle.into(), |_, window, cx| {
        rig.sessions[1].update(cx, |session_view, cx| {
            session_view.set_composer_text("hello", window, cx);
            session_view.composer_takes_keyboard(window, cx);
        });
    })
    .unwrap();
    render(cx, handle);
    press(cx, handle, "cmd-]");
    assert_eq!(rig.front(cx), 2, "⌘] with the composer in focus");
    press(cx, handle, "cmd-[");
    assert_eq!(rig.front(cx), 1, "⌘[ with the composer in focus");
    assert_eq!(
        cx.update(|cx| rig.sessions[1].read(cx).composer_text(cx)),
        "hello"
    );

    // Help over the window: the keys are not heard under the sheet.
    click(cx, handle, "help-button");
    assert!(cx.update(|cx| rig.shell.read(cx).sheet_open()));
    press(cx, handle, "cmd-[");
    assert_eq!(rig.front(cx), 1, "nothing moves under a sheet");
    navigate(cx, rig, NavigationDirection::Back);
    assert_eq!(rig.front(cx), 1, "nor does the mouse's button");
    press(cx, handle, "escape");
    assert!(!cx.update(|cx| rig.shell.read(cx).sheet_open()));
}

/// A `ctrl-tab` cycle records only where it ends.
fn a_cycle_records_where_it_ends(cx: &mut HeadlessAppContext) {
    use gpui_kit::{Capslock, Modifiers, ModifiersChangedEvent, PlatformInput};
    // A `ctrl-tab` cycle records only where it ends: two presses and the
    // release add one entry, and one `⌘[` returns to where it began.
    let cycle = rig_of_three(cx, 1440.);
    let handle = cycle.handle;
    press(cx, handle, "ctrl-tab");
    press(cx, handle, "ctrl-tab");
    assert_eq!(cycle.front(cx), 1);
    cx.update_window(handle.into(), |_, window, cx| {
        window.dispatch_event(
            PlatformInput::ModifiersChanged(ModifiersChangedEvent {
                modifiers: Modifiers::none(),
                capslock: Capslock { on: false },
            }),
            cx,
        );
    })
    .unwrap();
    render(cx, handle);
    assert!(!cx.update(|cx| cycle.shell.read(cx).history().is_cycling()));
    assert_eq!(cycle.front(cx), 1);
    press(cx, handle, "cmd-[");
    assert_eq!(cycle.front(cx), 0, "back to where the cycle began");
}

/// Closing a session behind the one in front, the one in front, or the one
/// in front while the history stands elsewhere.
fn closing_takes_a_session_out(cx: &mut HeadlessAppContext) {
    use lulu_app::history::Way;
    // Closing a session behind the one in front takes it out of the walk,
    // and the sessions after it keep their places by key, not by position.
    let closing = rig_of_three(cx, 1440.);
    let handle = closing.handle;
    cx.update_window(handle.into(), |_, window, cx| {
        closing
            .shell
            .update(cx, |shell, cx| shell.close_session(1, window, cx));
    })
    .unwrap();
    render(cx, handle);
    assert_eq!(cx.update(|cx| closing.shell.read(cx).sessions().count()), 2);
    assert_eq!(closing.front(cx), 0);
    press(cx, handle, "cmd-[");
    assert_eq!(
        cx.update(|cx| closing.shell.read(cx).sessions().front().cloned()),
        Some(closing.sessions[2].clone()),
        "Back lands on the third session, now second"
    );
    press(cx, handle, "cmd-[");
    assert_eq!(closing.front(cx), 0);
    assert!(!cx.update(|cx| closing.shell.read(cx).history().can_go(Way::Back)));

    // Closing the session in front: its neighbour comes to the front and
    // Back does not bring it back.
    let front = rig_of_three(cx, 1440.);
    let handle = front.handle;
    press(cx, handle, "cmd-[");
    press(cx, handle, "cmd-[");
    assert_eq!(front.front(cx), 1);
    cx.update_window(handle.into(), |_, window, cx| {
        front
            .shell
            .update(cx, |shell, cx| shell.close_session(1, window, cx));
    })
    .unwrap();
    render(cx, handle);
    assert_eq!(front.front(cx), 0);
    assert!(!cx.update(|cx| front.shell.read(cx).history().can_go(Way::Back)));
    press(cx, handle, "cmd-]");
    assert_eq!(
        cx.update(|cx| front.shell.read(cx).sessions().front().cloned()),
        Some(front.sessions[2].clone())
    );

    // The session in front closes while the history stands on another one that
    // is not its workspace's neighbour: the one the history stands on comes to
    // the front, and what is ahead of it is not lost.
    let four = rig_of_four(cx);
    let handle = four.handle;
    for want in [3, 2, 1] {
        press(cx, handle, "cmd-[");
        assert_eq!(four.front(cx), want);
    }
    cx.update_window(handle.into(), |_, window, cx| {
        four.shell
            .update(cx, |shell, cx| shell.close_session(1, window, cx));
    })
    .unwrap();
    render(cx, handle);
    let in_front = |cx: &mut HeadlessAppContext, at: usize| {
        cx.update(|cx| four.shell.read(cx).sessions().front().cloned())
            == Some(four.sessions[at].clone())
    };
    assert!(
        in_front(cx, 0),
        "the history's session, not coco's neighbour"
    );
    assert!(!cx.update(|cx| four.shell.read(cx).history().can_go(Way::Back)));
    for want in [2, 3, 0] {
        press(cx, handle, "cmd-]");
        assert!(in_front(cx, want), "Forward survives, at {want}");
    }
}

/// With the sidebar hidden, or floating, the buttons start the strip after
/// the toggle.
fn the_buttons_in_the_strip(cx: &mut HeadlessAppContext) {
    // With the sidebar hidden the buttons are in the strip, where they were,
    // beside the toggle that shows it.
    let hidden = rig_of_three(cx, 1440.);
    let handle = hidden.handle;
    let shown = bounds_of(cx, handle, "history-back").left().as_f32();
    press(cx, handle, "cmd-b");
    assert!(!has(cx, handle, "sidebar-toggle"));
    let show = bounds_of(cx, handle, "show-sidebar");
    let back = bounds_of(cx, handle, "history-back");
    assert!((back.left().as_f32() - shown).abs() < 0.5, "same place");
    assert!(back.left() >= show.right());
    assert!(back.bottom().as_f32() <= 34.);
    click(cx, handle, "history-back");
    assert_eq!(hidden.front(cx), 2);

    // Where the sidebar floats they start the strip after the toggle that
    // opens it, as with the sidebar hidden.
    let floating = rig_of_three(cx, 900.);
    let handle = floating.handle;
    let show = bounds_of(cx, handle, "show-sidebar");
    let back = bounds_of(cx, handle, "history-back");
    assert!((back.left().as_f32() - shown).abs() < 0.5, "same place");
    assert!(back.left() >= show.right());
    click(cx, handle, "history-back");
    assert_eq!(floating.front(cx), 2);
}
