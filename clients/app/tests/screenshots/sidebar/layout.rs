//! Where the sidebar sits and what its rows show: the float, the light, the slot, the edge.

use super::*;

/// Where the window is too narrow for the sidebar beside the session, it
/// floats: closed at first, the strip's toggle (or `⌘B`) draws the whole
/// sidebar over the window with the session unmoved under it, and a session
/// chosen, `esc`, a press outside it or the toggle again closes it. A window
/// wide enough docks it again.
pub(crate) fn the_sidebar_floats_in_a_narrow_window(mut cx: HeadlessAppContext) {
    let rig = states(&mut cx, 900.);
    let shell = |cx: &mut HeadlessAppContext, read: fn(&Shell) -> bool| {
        cx.update(|cx| read(rig.shell.read(cx)))
    };
    assert!(shell(&mut cx, |shell: &Shell| shell.dock().floats()));
    assert!(
        !shell(&mut cx, |shell: &Shell| shell.dock().float_open()),
        "closed at first"
    );
    assert!(!has(&mut cx, rig.handle, "sidebar"));
    assert!(
        has(&mut cx, rig.handle, "show-sidebar"),
        "the strip has the toggle"
    );
    let column = |cx: &mut HeadlessAppContext| {
        let front = rig.front(cx);
        cx.update(|cx| rig.sessions[front].read(cx).sidebar_width().round() as u32)
    };
    assert_eq!(column(&mut cx), 0, "the session has the whole window");
    // The toggle draws the whole sidebar over the session, which keeps its
    // width; it does not drag.
    click(&mut cx, rig.handle, "show-sidebar");
    assert!(shell(&mut cx, |shell: &Shell| shell.dock().float_open()));
    assert!(has(&mut cx, rig.handle, "sidebar-float"));
    assert!(
        has(&mut cx, rig.handle, "search"),
        "the full sidebar, its field too"
    );
    assert!(!has(&mut cx, rig.handle, "sidebar-edge"));
    assert_eq!(column(&mut cx), 0, "nothing under it moved");
    // A session chosen in it closes it.
    click(&mut cx, rig.handle, ("session", 5_usize));
    assert_eq!(rig.front(&mut cx), 3);
    assert!(
        !shell(&mut cx, |shell: &Shell| shell.dock().float_open()),
        "a choice closes it"
    );
    // `esc` closes it.
    press(&mut cx, rig.handle, "cmd-b");
    assert!(
        shell(&mut cx, |shell: &Shell| shell.dock().float_open()),
        "`⌘B` opens it"
    );
    click(&mut cx, rig.handle, "search");
    press(&mut cx, rig.handle, "escape");
    assert!(
        !shell(&mut cx, |shell: &Shell| shell.dock().float_open()),
        "`esc` closes it"
    );
    // A press outside it closes it, and reaches nothing under it.
    click(&mut cx, rig.handle, "show-sidebar");
    assert!(shell(&mut cx, |shell: &Shell| shell.dock().float_open()));
    click(&mut cx, rig.handle, "sidebar-float");
    assert!(
        !shell(&mut cx, |shell: &Shell| shell.dock().float_open()),
        "a press outside closes it"
    );
    assert_eq!(rig.front(&mut cx), 3, "and chose nothing");
    // The sidebar's own toggle closes it too.
    click(&mut cx, rig.handle, "show-sidebar");
    click(&mut cx, rig.handle, "sidebar-toggle");
    assert!(!shell(&mut cx, |shell: &Shell| shell.dock().float_open()));
    // A window wide enough docks it, beside the session.
    click(&mut cx, rig.handle, "show-sidebar");
    cx.update_window(rig.handle.into(), |_, window, _| {
        window.resize(size(px(1200.), px(900.)));
    })
    .unwrap();
    render(&mut cx, rig.handle);
    assert!(!shell(&mut cx, |shell: &Shell| shell.dock().floats()));
    assert!(
        !shell(&mut cx, |shell: &Shell| shell.dock().float_open()),
        "docking closes the float"
    );
    assert!(has(&mut cx, rig.handle, "sidebar"));
    assert!(!has(&mut cx, rig.handle, "sidebar-float"));
    assert_eq!(column(&mut cx), 260);
    // And narrow again, it floats closed.
    cx.update_window(rig.handle.into(), |_, window, _| {
        window.resize(size(px(900.), px(900.)));
    })
    .unwrap();
    render(&mut cx, rig.handle);
    assert!(shell(&mut cx, |shell: &Shell| shell.dock().floats()));
    assert!(!has(&mut cx, rig.handle, "sidebar"));
}

/// A workspace that has no `hold_clock_still`: its tick runs.
fn ticking(
    window: &mut gpui_kit::Window,
    cx: &mut gpui_kit::App,
    path: &Path,
    id: &str,
) -> Entity<SessionView> {
    let model: agent::ModelRef = "omlx:nemotron-3.5-lightning".parse().unwrap();
    cx.new(|cx| {
        let mut session_view = SessionView::new(
            None,
            None,
            Facts::new(agent::Config::default(), Some(model)),
            path.to_path_buf(),
            window,
            cx,
        );
        session_view.set_sessions(Vec::new(), Some(id.to_string()));
        session_view
    })
}

/// The running session's window tick steps once every 80 ms in the session's
/// own workspace; the shell, and with it the sidebar, is drawn only for the
/// ticks that move the light on that session's title: one draw for each step of
/// the sweep, none while the light rests, none while the sidebar is hidden,
/// none while nothing runs. The session in front is drawn from its cache
/// whatever the sidebar does (counted by its own renders).
#[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
pub(crate) fn the_light_sweeps_a_running_title(mut cx: HeadlessAppContext) {
    let (lulu, coco) = (crate::boards::repo(), folder("coco-mcp-inspector"));
    let rig = rig(&mut cx, 1440., 0, true, None, |window, cx| {
        vec![
            session(window, cx, &lulu, Some("s-1"), None),
            ticking(window, cx, &coco, "s-bridge"),
        ]
    });
    let drawn = Rc::new(Cell::new(0_usize));
    let seen = Rc::clone(&drawn);
    let _watch = cx.update(|cx| cx.observe(&rig.shell, move |_, _| seen.set(seen.get() + 1)));
    let ticks =
        |cx: &mut HeadlessAppContext| cx.update(|cx| rig.sessions[1].read(cx).ticker().tick());
    let glow = |cx: &mut HeadlessAppContext| cx.update(|cx| rig.shell.read(cx).glow(1));
    // What the front session was drawn: a draw as the window makes one after
    // a notification, not the refreshing one a test's `render` makes.
    let front = |cx: &mut HeadlessAppContext| cx.update(|cx| rig.sessions[0].read(cx).renders());
    let draw = |cx: &mut HeadlessAppContext| {
        cx.update_window(rig.handle.into(), |_, window, cx| {
            window.draw(cx).clear(cx);
        })
        .unwrap();
    };
    let step = Duration::from_millis(80);
    let advance = |cx: &mut HeadlessAppContext| {
        cx.advance_clock(step);
        cx.settle();
        draw(cx);
    };

    // Nothing runs: nothing is drawn for a second, and there is no light.
    drawn.set(0);
    cx.advance_clock(Duration::from_secs(1));
    cx.settle();
    draw(&mut cx);
    assert_eq!(
        (ticks(&mut cx), drawn.get(), glow(&mut cx)),
        (0, 0, None),
        "an idle window is still"
    );

    // The second session runs in the background: the light enters at the first
    // letter of "Refactor the bridge" (the one draw for that), then each tick
    // moves it one letter and is one draw of the shell; the session in front
    // is not drawn for any of them.
    rig.begin(&mut cx, 1, "refactor the bridge");
    draw(&mut cx);
    assert_eq!(
        glow(&mut cx),
        Some(0),
        "the light enters at the first letter"
    );
    drawn.set(0);
    let before = front(&mut cx);
    for expected in 1..=3_u32 {
        advance(&mut cx);
        assert_eq!(ticks(&mut cx), expected, "one step at each tick");
        assert_eq!(glow(&mut cx), Some(expected as usize), "the light moves on");
        assert_eq!(
            drawn.get(),
            expected as usize,
            "the shell is drawn once for each step of the light"
        );
        assert_eq!(
            front(&mut cx),
            before,
            "the session in front is drawn from its cache"
        );
    }

    // With the sidebar hidden the light moves on and nothing is drawn for it;
    // shown again, it is where it has got to.
    press(&mut cx, rig.handle, "cmd-b");
    drawn.set(0);
    for _ in 0..5 {
        advance(&mut cx);
    }
    assert_eq!(ticks(&mut cx), 8);
    assert_eq!(glow(&mut cx), Some(8), "the light moves on, unseen");
    assert_eq!(drawn.get(), 0, "no draw for a sidebar that is not there");
    press(&mut cx, rig.handle, "cmd-b");
    drawn.set(0);

    // The rest of the sweep: a draw for each step, until the light has left
    // the last letter; then it rests, and a resting light draws nothing for as
    // long as it rests, then comes round again with one draw.
    let mut resting = 0;
    let mut longest = 0;
    let mut sweeps = 0;
    let front_before = front(&mut cx);
    for _ in 0..130 {
        let (then, tick) = (glow(&mut cx), ticks(&mut cx));
        drawn.set(0);
        advance(&mut cx);
        let now = glow(&mut cx);
        assert_eq!(ticks(&mut cx), tick + 1);
        assert_eq!(
            drawn.get(),
            usize::from(now != then),
            "tick {}: the light went from {then:?} to {now:?}",
            tick + 1
        );
        if now.is_none() {
            resting += 1;
            longest = longest.max(resting);
        } else {
            resting = 0;
            sweeps += usize::from(then.is_none());
        }
    }
    assert_eq!(
        longest, 41,
        "the light rests for 41 ticks (about three seconds)"
    );
    assert_eq!(sweeps, 2, "it came round again after each rest");
    assert_eq!(ticks(&mut cx), 138, "the tick counts on");
    // Over those 130 ticks (10.4 s) the session in front was drawn for its
    // caret's blink (twice a second at most), never for a tick or a step of
    // the light.
    let drawn_in_front = front(&mut cx) - front_before;
    assert!(
        drawn_in_front <= 2 * 10_400 / 500,
        "the session in front was drawn {drawn_in_front} times in 130 ticks"
    );

    // The session in front is drawn again when it is itself notified.
    let before = front(&mut cx);
    cx.update(|cx| rig.sessions[0].update(cx, |_, cx| cx.notify()));
    draw(&mut cx);
    assert_eq!(front(&mut cx), before + 1, "its own notification draws it");

    // The turn ends: the light goes out, and with it everything.
    rig.play(
        &mut cx,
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
    draw(&mut cx);
    assert_eq!(glow(&mut cx), None, "no turn, no light");
    drawn.set(0);
    let stopped = ticks(&mut cx);
    cx.advance_clock(Duration::from_secs(2));
    cx.settle();
    draw(&mut cx);
    assert_eq!((ticks(&mut cx), drawn.get()), (stopped, 0), "still again");

    // The next turn starts the light over at the first letter, wherever the
    // window's tick has got to.
    rig.begin(&mut cx, 1, "refactor it again");
    draw(&mut cx);
    assert_eq!(
        glow(&mut cx),
        Some(0),
        "each turn's light starts at the first letter"
    );
    advance(&mut cx);
    assert_eq!(glow(&mut cx), Some(1));
}

/// A worktree that comes into a workspace's list (a saved list that lands after
/// the window was open, a session restored from Archived) is a folder to read:
/// it is among the folders with no state yet until it has one, and a folder
/// already read is not.
pub(crate) fn a_worktree_that_comes_into_the_list_is_a_folder_to_read(mut cx: HeadlessAppContext) {
    let (lulu, coco) = (crate::boards::repo(), folder("coco-mcp-inspector"));
    let rig = rig(&mut cx, 1440., 0, true, None, |window, cx| {
        vec![session(window, cx, &lulu, Some("s-1"), None)]
    });
    let unread =
        |cx: &mut HeadlessAppContext| cx.update(|cx| rig.shell.read(cx).unread_git_folders());
    let given = agent::worktree::WorktreeStatus {
        branch: Some("main".to_string()),
        changed: 0,
        ahead: 0,
    };
    // Both workspaces are folders to read, until they are read.
    assert_eq!(unread(&mut cx), [lulu.clone(), coco.clone()]);
    cx.update(|cx| {
        rig.shell.update(cx, |shell, _| {
            shell.set_git(&lulu, Some(given.clone()));
            shell.set_git(&coco, Some(given.clone()));
        });
    });
    assert!(unread(&mut cx).is_empty(), "everything listed is read");

    // The list lands with a session that ran in a worktree: its folder is the
    // one to read, and only it.
    let tree = lulu.join(".lulu/worktrees").join(WORKTREE_AHEAD);
    let mut rows = design_rows();
    rows.truncate(5);
    cx.update(|cx| {
        rig.shell.update(cx, |shell, _| {
            shell.set_saved(&lulu, rows, Some("main".to_string()));
        });
    });
    assert_eq!(unread(&mut cx), std::slice::from_ref(&tree));
    cx.update(|cx| {
        rig.shell.update(cx, |shell, _| {
            shell.set_git(&tree, Some(given));
        });
    });
    assert!(unread(&mut cx).is_empty());
}

/// The folder a session's row is read in is the sidebar's own spelling of it,
/// whatever spelling the session's folder has: a workspace listed under its
/// real path, a session opened through a symbolic link to it.
pub(crate) fn a_session_through_a_link_is_read_in_the_workspaces_folder(
    mut cx: HeadlessAppContext,
) {
    let lulu = crate::boards::repo();
    let link = crate::golden::scratch().join("lulu-link");
    let _ = std::fs::remove_file(&link);
    std::os::unix::fs::symlink(&lulu, &link).unwrap();
    let rig = rig(&mut cx, 1440., 0, true, None, |window, cx| {
        vec![session(window, cx, &link, Some("s-1"), None)]
    });
    assert_eq!(
        cx.update(|cx| rig
            .shell
            .read(cx)
            .sessions()
            .session(0)
            .map(|session_view| session_view.read(cx).folder().to_path_buf())),
        Some(link.clone()),
        "the session was opened through the link"
    );
    assert_eq!(
        cx.update(|cx| rig.shell.read(cx).git_folder_of(0)),
        Some(lulu.clone()),
        "its row is read in the folder the sidebar lists"
    );
    assert!(cx.update(|cx| rig.shell.read(cx).unread_git_folders().contains(&lulu)));
    let _ = std::fs::remove_file(&link);
}

/// A running session's title that is longer than its row is cut with the
/// light mid-sweep: where the light is on letters that are drawn, they are lit;
/// where it is past the cut, nothing breaks and nothing is lit.
pub(crate) fn a_long_running_title_is_cut_with_the_light_on_it(mut cx: HeadlessAppContext) {
    const TITLE: &str = "Rework every one of the sidebar rows so that a title this long is cut where the row ends and nowhere else";
    let lulu = crate::boards::repo();
    let rig = rig(&mut cx, 1440., 0, true, None, |window, cx| {
        vec![session(window, cx, &lulu, Some("s-long"), None)]
    });
    let handle = rig.handle;
    cx.update(|cx| {
        rig.shell.update(cx, |shell, _| {
            shell.set_saved(
                &lulu,
                saved(&[("s-long", TITLE, "now")]),
                Some("main".to_string()),
            );
        });
    });
    rig.begin(&mut cx, 0, "rework the sidebar rows");
    let light = |cx: &mut HeadlessAppContext, head: u32| {
        cx.update(|cx| {
            rig.sessions[0].update(cx, |session_view, cx| {
                session_view.hold_light(head);
                cx.notify();
            });
        });
        render(cx, handle);
        (
            cx.update(|cx| rig.shell.read(cx).glow(0)),
            crate::theme::shows_role(cx, handle, ("session-title", 0_usize).into(), Role::Glint),
        )
    };
    // Mid-sweep over letters that are drawn.
    let (head, lit) = light(&mut cx, 8);
    assert_eq!(head, Some(8));
    assert!(lit > 0, "the light is on the letters that fit");
    // Past the cut: the title is wider than its row, the light is on letters
    // that are not drawn, and the row is as wide as it was.
    let width = bounds_of(&mut cx, handle, ("session-title", 0_usize))
        .size
        .width;
    let (head, lit) = light(&mut cx, 90);
    assert_eq!(head, Some(90));
    assert_eq!(lit, 0, "letters that are cut are not drawn, lit or not");
    assert_eq!(
        bounds_of(&mut cx, handle, ("session-title", 0_usize))
            .size
            .width,
        width,
        "the light does not change the row"
    );
    // And the light that leaves the title's last letter is gone.
    let letters = TITLE.chars().count() as u32;
    let (head, lit) = light(&mut cx, letters + 5);
    assert_eq!((head, lit), (None, 0));
}

/// The row number of the session titled `title` among the rows drawn.
fn row_of(cx: &mut HeadlessAppContext, handle: WindowHandle<Root>, title: &str) -> usize {
    (0..20_usize)
        .find(|at| label_of(cx, handle, ("session", *at)) == title)
        .expect("a row with that title")
}

/// A row's slot (`app.md` §7) holds the icon of a state that needs you, else
/// the git icon of the folder the session works in, else nothing: a running
/// session has no ring there (its title carries the light), an idle one in a
/// folder that is not a repository has nothing, and a state that needs you
/// wins over the git icon. Under the pointer the `…` is drawn in its place.
pub(crate) fn the_slot_holds_a_needs_you_icon_else_the_git_icon(mut cx: HeadlessAppContext) {
    let rig = states(&mut cx, 1440.);
    let handle = rig.handle;
    let (lulu, coco) = (crate::boards::repo_dir(), folder_dir("coco-mcp-inspector"));
    let state_of = |changed: usize, ahead: usize| agent::worktree::WorktreeStatus {
        branch: Some("main".to_string()),
        changed,
        ahead,
    };
    let git = |cx: &mut HeadlessAppContext, lulu_at: Option<(usize, usize)>, coco_at| {
        cx.update(|cx| {
            rig.shell.update(cx, |shell, cx| {
                shell.set_git(
                    &lulu,
                    lulu_at.map(|(changed_count, ahead_by)| state_of(changed_count, ahead_by)),
                );
                shell.set_git(&coco, coco_at);
                cx.notify();
            });
        });
        render(cx, handle);
    };

    // The lulu folder has changes, the coco folder is clean.
    git(&mut cx, Some((2, 0)), Some(state_of(0, 0)));
    let running = row_of(&mut cx, handle, "Shell card says esc skip");
    let fresh = row_of(&mut cx, handle, "New session");
    let stopped = row_of(&mut cx, handle, "Chips take syn_* colours");
    let waiting = row_of(&mut cx, handle, "Refactor the bridge");
    let done = row_of(&mut cx, handle, "Headless screenshot flows");
    for at in [running, fresh] {
        assert!(has(&mut cx, handle, ("session-git", at)), "row {at}");
    }
    for at in [stopped, waiting, done] {
        assert!(has(&mut cx, handle, ("session-state", at)), "row {at}");
        assert!(!has(&mut cx, handle, ("session-git", at)), "row {at}");
    }
    crate::theme::drawn_in_roles(
        &mut cx,
        handle,
        &[
            // Running: the git icon, in `warn` for changed files, no ring.
            (("session-git", running).into(), Part::Whole, Role::Warn),
            (("session-git", fresh).into(), Part::Whole, Role::Warn),
            // The states that need you, in their own colours.
            (("session-state", stopped).into(), Part::Whole, Role::Warn),
            (("session-state", waiting).into(), Part::Whole, Role::Warn),
            (("session-state", done).into(), Part::Whole, Role::Ok),
        ],
    );

    // Clean is `hint`; ahead is `ahead` (a violet), also under a session that
    // is running.
    git(&mut cx, Some((0, 0)), Some(state_of(0, 3)));
    crate::theme::drawn_in_roles(
        &mut cx,
        handle,
        &[
            (("session-git", running).into(), Part::Whole, Role::Hint),
            (("session-git", fresh).into(), Part::Whole, Role::Hint),
        ],
    );
    // Changed files outrank commits not pushed.
    git(&mut cx, Some((1, 5)), Some(state_of(0, 3)));
    crate::theme::drawn_in_roles(
        &mut cx,
        handle,
        &[(("session-git", running).into(), Part::Whole, Role::Warn)],
    );
    git(&mut cx, Some((0, 4)), Some(state_of(0, 3)));
    crate::theme::drawn_in_roles(
        &mut cx,
        handle,
        &[(("session-git", running).into(), Part::Whole, Role::Ahead)],
    );

    // Not a repository (or not read yet): nothing in the slot of a running or
    // an idle session, and the states that need you still show.
    git(&mut cx, None, None);
    for at in [running, fresh, stopped, waiting, done] {
        assert!(!has(&mut cx, handle, ("session-git", at)), "row {at}");
        assert!(has(&mut cx, handle, ("session-state", at)), "row {at}");
    }
    for at in [running, fresh] {
        assert!(
            crate::theme::is_blank(&mut cx, handle, ("session-state", at).into()),
            "row {at}: a session that runs has no ring in the slot, and an idle one in a non-repository nothing"
        );
    }
    for at in [stopped, done] {
        assert!(
            !crate::theme::is_blank(&mut cx, handle, ("session-state", at).into()),
            "row {at}"
        );
    }

    // Under the pointer the `…` is drawn where the slot was: the icon is gone.
    git(&mut cx, Some((2, 0)), Some(state_of(0, 0)));
    cx.update_window(handle.into(), |_, window, cx| {
        window.hover(("session", running), cx);
    })
    .unwrap();
    render(&mut cx, handle);
    assert!(has(&mut cx, handle, ("session-more", running)));
    assert!(!has(&mut cx, handle, ("session-git", running)), "replaced");
    assert!(!has(&mut cx, handle, ("session-state", running)));
}

/// What the sidebar takes off the centre column: the session in front is told
/// the width of what sits left of it (the docked sidebar's, nothing when it is
/// hidden or floats over the session), and the composer, the tray and the
/// pane read that.
pub(crate) fn the_centre_column_has_the_sidebars_width(mut cx: HeadlessAppContext) {
    let lulu = crate::boards::repo();
    let wide = rig(&mut cx, 1440., 0, true, None, |window, cx| {
        vec![session(window, cx, &lulu, Some("s-1"), None)]
    });
    let narrow = rig(&mut cx, 900., 0, true, None, |window, cx| {
        vec![session(window, cx, &lulu, Some("s-1"), None)]
    });
    let width = |cx: &mut HeadlessAppContext, rig: &Rig| {
        cx.update(|cx| rig.sessions[0].read(cx).sidebar_width().round() as u32)
    };
    assert_eq!(width(&mut cx, &wide), 260);
    press(&mut cx, wide.handle, "cmd-b");
    assert_eq!(width(&mut cx, &wide), 0, "hidden: the whole window");
    press(&mut cx, wide.handle, "cmd-b");
    assert_eq!(width(&mut cx, &wide), 260);
    assert_eq!(width(&mut cx, &narrow), 0, "floating: the whole window");
    press(&mut cx, narrow.handle, "cmd-b");
    assert_eq!(width(&mut cx, &narrow), 0, "open, it is over the session");
}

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
#[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
pub(crate) fn the_sidebar_edge_drags(mut cx: HeadlessAppContext) {
    let lulu = crate::boards::repo();
    let rig = rig(&mut cx, 1300., 0, true, None, |window, cx| {
        vec![session(window, cx, &lulu, Some("s-1"), None)]
    });
    let handle = rig.handle;
    let widths = |cx: &mut HeadlessAppContext| {
        cx.update(|cx| {
            (
                rig.shell.read(cx).dock().width().round() as u32,
                rig.sessions[0].read(cx).sidebar_width().round() as u32,
            )
        })
    };
    assert_eq!(widths(&mut cx), (260, 260));
    drag_edge(&mut cx, handle, "sidebar-edge", 330., 1);
    assert_eq!(
        widths(&mut cx),
        (330, 330),
        "the sidebar follows the pointer"
    );
    drag_edge(&mut cx, handle, "sidebar-edge", 40., 1);
    assert_eq!(widths(&mut cx), (200, 200), "never under 200 px");
    drag_edge(&mut cx, handle, "sidebar-edge", 1000., 1);
    assert_eq!(widths(&mut cx), (420, 420), "never over 420 px");
    drag_edge(&mut cx, handle, "sidebar-edge", 0., 2);
    assert_eq!(widths(&mut cx), (260, 260), "a double click puts it back");

    // With the pane open at 600 px the transcript keeps its 360 px: the
    // sidebar stops at 1300 − 600 − 360, and the pane does not move.
    cx.update_window(handle.into(), |_, window, cx| {
        rig.sessions[0].update(cx, |session_view, cx| {
            session_view.set_pane_width(600., cx);
            session_view.open_pane(lulu_app::views::Tab::Changes, window, cx);
        });
    })
    .unwrap();
    render(&mut cx, handle);
    drag_edge(&mut cx, handle, "sidebar-edge", 420., 1);
    assert_eq!(
        widths(&mut cx),
        (340, 340),
        "the transcript keeps its least"
    );
    let pane = cx.update(|cx| rig.sessions[0].read(cx).pane_width().round() as u32);
    assert_eq!(pane, 600, "the pane keeps its width");

    // The pane's edge puts its width back the same way.
    drag_edge(&mut cx, handle, "pane-edge", 0., 2);
    let pane = cx.update(|cx| rig.sessions[0].read(cx).pane_width().round() as u32);
    assert_eq!(pane, 480, "a double click on the pane's edge puts it back");

    // A pane opened beside a sidebar widened while it was closed gives way:
    // it keeps its 600 px for later, and is drawn 1300 − 420 − 360 wide.
    cx.update_window(handle.into(), |_, window, cx| {
        rig.sessions[0].update(cx, |session_view, cx| session_view.close_pane(window, cx));
    })
    .unwrap();
    render(&mut cx, handle);
    drag_edge(&mut cx, handle, "sidebar-edge", 420., 1);
    assert_eq!(widths(&mut cx), (420, 420));
    cx.update_window(handle.into(), |_, window, cx| {
        rig.sessions[0].update(cx, |session_view, cx| {
            session_view.set_pane_width(600., cx);
            session_view.open_pane(lulu_app::views::Tab::Changes, window, cx);
        });
    })
    .unwrap();
    render(&mut cx, handle);
    let drawn = bounds_of(&mut cx, handle, "pane")
        .size
        .width
        .as_f32()
        .round() as u32;
    assert_eq!(drawn, 520, "the pane gives the transcript its least");
    let pane = cx.update(|cx| rig.sessions[0].read(cx).pane_width().round() as u32);
    assert_eq!(pane, 600, "and keeps the width it was dragged to");

    // A double click goes back only as far as the room allows: with the
    // pane at 760 px and the sidebar at 200, 1300 − 740 − 360 is 200.
    drag_edge(&mut cx, handle, "sidebar-edge", 0., 1);
    cx.update(|cx| {
        rig.sessions[0].update(cx, |session_view, cx| session_view.set_pane_width(760., cx));
    });
    render(&mut cx, handle);
    drag_edge(&mut cx, handle, "sidebar-edge", 0., 2);
    assert_eq!(
        widths(&mut cx),
        (200, 200),
        "the double click keeps the room"
    );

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
    let from = bounds_of(&mut cx, handle, "sidebar-edge").center();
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
    toggle(&mut cx);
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
    toggle(&mut cx);
    assert_eq!(
        widths(&mut cx),
        (200, 200),
        "a hidden sidebar does not drag"
    );

    // A floating sidebar does not drag: it has no edge.
    let narrow = crate::sessions::rig(&mut cx, 900., 0, true, None, |window, cx| {
        vec![session(window, cx, &lulu, Some("s-2"), None)]
    });
    assert!(!has(&mut cx, narrow.handle, "sidebar-edge"));
}
