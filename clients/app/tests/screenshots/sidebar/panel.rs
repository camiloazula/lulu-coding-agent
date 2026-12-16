//! The panel: its toggle, Needs you and the fold, the click and the turn, the strip, the header.

use super::*;

/// The sidebar's toggle at the top of the sidebar, always there, and the
/// review pane's in the corner of the transcript: both with the mouse.
pub(crate) fn the_panel_toggles(mut cx: HeadlessAppContext) {
    let lulu = crate::boards::repo();
    let rig = rig(&mut cx, 1440., 0, true, None, |window, cx| {
        vec![session(window, cx, &lulu, Some("s-1"), None)]
    });
    let handle = rig.handle;
    assert!(has(&mut cx, handle, "sidebar-toggle"));
    assert_eq!(label_of(&mut cx, handle, "sidebar-toggle"), "Hide sidebar");
    assert_eq!(label_of(&mut cx, handle, "pane-toggle"), "Show Side Panel");
    click(&mut cx, handle, "sidebar-toggle");
    assert!(cx.update(|cx| rig.shell.read(cx).dock().is_hidden()));
    assert!(!has(&mut cx, handle, "sidebar-toggle"));
    assert_eq!(label_of(&mut cx, handle, "show-sidebar"), "Show sidebar");
    click(&mut cx, handle, "show-sidebar");
    assert!(!cx.update(|cx| rig.shell.read(cx).dock().is_hidden()));

    // Hidden with the keyboard on it (its search, then a row), the sidebar
    // leaves the keyboard on nothing drawn: Show sidebar, which asks for what
    // `⌘B` asks for, is still heard, and so is `⌘B`.
    for row in [false, true] {
        press(&mut cx, handle, "cmd-shift-f");
        if row {
            press(&mut cx, handle, "tab");
            assert!(cx
                .update_window(handle.into(), |_, window, cx| {
                    rig.shell.read(cx).row_is_focused("view-menu", window)
                })
                .unwrap());
        }
        press(&mut cx, handle, "cmd-b");
        assert!(cx.update(|cx| rig.shell.read(cx).dock().is_hidden()));
        click(&mut cx, handle, "show-sidebar");
        assert!(
            !cx.update(|cx| rig.shell.read(cx).dock().is_hidden()),
            "Show sidebar was heard (keyboard on a row: {row})"
        );
        press(&mut cx, handle, "cmd-shift-f");
        press(&mut cx, handle, "cmd-b");
        press(&mut cx, handle, "cmd-b");
        assert!(
            !cx.update(|cx| rig.shell.read(cx).dock().is_hidden()),
            "⌘B was heard after the sidebar hid with the keyboard"
        );
    }

    // The pane opens on the toggle, and the toggle then hides it.
    assert!(!cx.update(|cx| rig.sessions[0].read(cx).pane_open()));
    click(&mut cx, handle, "pane-toggle");
    assert!(cx.update(|cx| rig.sessions[0].read(cx).pane_open()));
    assert_eq!(label_of(&mut cx, handle, "pane-toggle"), "Hide Side Panel");
    click(&mut cx, handle, "pane-toggle");
    assert!(!cx.update(|cx| rig.sessions[0].read(cx).pane_open()));
}

/// Needs you: nothing, then what ended unseen across two workspaces, each
/// with its workspace after the state; a click opens the session and the row
/// goes as the state clears, the section with its last row. It mirrors: the
/// rows stay in their workspaces, and `⌘1…9` never counts it.
pub(crate) fn needs_you_mirrors_what_waits_and_is_gone_when_nothing_does(
    mut cx: HeadlessAppContext,
) {
    let (lulu, coco) = (crate::boards::repo(), folder("coco-mcp-inspector"));
    let rig = rig(&mut cx, 1440., 0, true, None, |window, cx| {
        vec![
            session(window, cx, &lulu, Some("l-1"), None),
            session(window, cx, &lulu, Some("l-2"), None),
            session(window, cx, &coco, Some("c-1"), None),
        ]
    });
    let handle = rig.handle;
    cx.update(|cx| {
        rig.shell.update(cx, |shell, _| {
            shell.set_saved(
                &lulu,
                saved(&[
                    ("l-1", "Plan the fold", "now"),
                    ("l-2", "Read the notes", "1h ago"),
                    ("l-3", "Older work", "3h ago"),
                ]),
                Some("main".to_string()),
            );
            shell.set_saved(
                &coco,
                saved(&[
                    ("c-1", "Refactor the bridge", "2h ago"),
                    ("c-2", "Old idea", "5h ago"),
                ]),
                None,
            );
        });
    });
    render(&mut cx, handle);
    assert!(!has(&mut cx, handle, "needs-you"), "nothing waits");
    assert!(!has(&mut cx, handle, ("needs-session", 0_usize)));
    assert!(!has(&mut cx, handle, ("unread", 0_usize)), "no pill either");

    // Two turns end while the person is in the first session.
    finish_turn(&rig, &mut cx, 1, "read the notes");
    finish_turn(&rig, &mut cx, 2, "refactor the bridge");
    assert_eq!(label_of(&mut cx, handle, "needs-you"), "Needs you");
    assert_eq!(value_of(&mut cx, handle, "needs-you"), "2");
    assert_eq!(
        (rig.needs_row(&mut cx, 0), rig.needs_row(&mut cx, 1)),
        (
            ("Read the notes".to_string(), "done".to_string()),
            ("Refactor the bridge".to_string(), "done".to_string())
        )
    );
    assert_eq!(
        (
            rig.needs_workspace(&mut cx, 0),
            rig.needs_workspace(&mut cx, 1)
        ),
        (
            "lulu-coding-agent".to_string(),
            "coco-mcp-inspector".to_string()
        )
    );
    // A mirror: the rows are in their workspaces too, with their own words,
    // in one list by last activity (the session that ended is on top).
    assert_eq!(
        titles_from(&mut cx, &rig, 0),
        [
            "Read the notes",
            "Plan the fold",
            "Older work",
            "Refactor the bridge",
            "Old idea"
        ]
    );
    assert_eq!(rig.row(&mut cx, 0).1, "done");
    assert_eq!(rig.row(&mut cx, 3).1, "done");

    // A click on the mirror opens the session; looking at it clears the state
    // and the row, and `⌘2` is the second row of the workspaces (Plan the
    // fold, the front session's) and not the second of Needs you's and them.
    click(&mut cx, handle, ("needs-session", 1_usize));
    assert_eq!(rig.front(&mut cx), 2);
    assert_eq!(value_of(&mut cx, handle, "needs-you"), "1");
    assert!(!has(&mut cx, handle, ("needs-session", 1_usize)));
    assert_eq!(rig.row(&mut cx, 3).1, "2h ago", "no longer done");
    press(&mut cx, handle, "cmd-2");
    assert_eq!(
        rig.front(&mut cx),
        0,
        "the second row of the workspaces, Plan the fold"
    );

    // The last row goes and the section with it; no row moved for a click.
    click(&mut cx, handle, ("needs-session", 0_usize));
    assert_eq!(rig.front(&mut cx), 1);
    assert!(!has(&mut cx, handle, "needs-you"), "gone when empty");
    assert_eq!(
        titles_from(&mut cx, &rig, 0),
        [
            "Read the notes",
            "Plan the fold",
            "Older work",
            "Refactor the bridge",
            "Old idea"
        ]
    );
}

/// What waits sits in Needs you even when the fold hides its row in the
/// workspace, and a click on it opens the session; the fold counts what is
/// behind it and `⌘1…9` counts what is drawn.
pub(crate) fn needs_you_lists_a_session_the_fold_hides(mut cx: HeadlessAppContext) {
    let lulu = crate::boards::repo();
    let ids: Vec<String> = (1..=8).map(|n| format!("f-{n}")).collect();
    let rig = rig(&mut cx, 1440., 0, true, None, |window, cx| {
        ids.iter()
            .map(|id| session(window, cx, &lulu, Some(id), None))
            .collect()
    });
    let handle = rig.handle;
    let list: Vec<(String, String, String)> = (1..=8)
        .map(|n| (format!("f-{n}"), format!("Work {n}"), format!("{n}h ago")))
        .collect();
    let borrowed: Vec<(&str, &str, &str)> = list
        .iter()
        .map(|(id, title, when)| (id.as_str(), title.as_str(), when.as_str()))
        .collect();
    cx.update(|cx| {
        rig.shell.update(cx, |shell, _| {
            shell.set_saved(&lulu, saved(&borrowed), None);
        });
    });
    // The window opened with the first session in front, whose row the fold
    // hid, so the fold opened for it; the person folds it again.
    render(&mut cx, handle);
    assert_eq!(label_of(&mut cx, handle, ("fold", 0_usize)), "Show fewer");
    click(&mut cx, handle, ("fold", 0_usize));
    // Six sessions run (the second to the seventh); the eighth, last in the
    // workspace's list, ends while nobody looks, and the first stays idle. They
    // all did something at the same moment, so the list keeps their order: the
    // eighth is behind the fold, with the idle first.
    for at in 1..7 {
        rig.begin(&mut cx, at, "keep going");
    }
    finish_turn(&rig, &mut cx, 7, "and done");
    let drawn = titles_from(&mut cx, &rig, 0);
    assert_eq!(
        drawn[..6],
        ["Work 2", "Work 3", "Work 4", "Work 5", "Work 6", "Work 7"],
        "the newest six of the workspace; the second workspace follows"
    );
    assert_eq!(label_of(&mut cx, handle, ("fold", 0_usize)), "2 more");
    assert!(!drawn.contains(&"Work 8".to_string()));
    assert_eq!(
        rig.needs_row(&mut cx, 0),
        ("Work 8".into(), "done".into()),
        "in Needs you though its row is folded"
    );
    assert_eq!(rig.needs_workspace(&mut cx, 0), "lulu-coding-agent");
    assert!(!has(&mut cx, handle, ("needs-session", 1_usize)));

    // `⌘7` is no row: only six are drawn. A click on Needs you's row opens the
    // session, and it comes to the front with its row in sight: the fold that
    // hid it opens.
    press(&mut cx, handle, "cmd-7");
    assert_eq!(rig.front(&mut cx), 0);
    click(&mut cx, handle, ("needs-session", 0_usize));
    assert_eq!(rig.front(&mut cx), 7);
    assert!(!has(&mut cx, handle, "needs-you"), "looked at: cleared");
    let all = titles_from(&mut cx, &rig, 0);
    assert!(all.contains(&"Work 8".to_string()), "unfolded: {all:?}");
    assert_eq!(label_of(&mut cx, handle, ("fold", 0_usize)), "Show fewer");
    assert!(cx.update(|cx| rig.shell.read(cx).lists().groups()[0].show_all));
    // Folding it again is the person's, and the front session may be behind it.
    click(&mut cx, handle, ("fold", 0_usize));
    assert_eq!(label_of(&mut cx, handle, ("fold", 0_usize)), "2 more");
}

/// A workspace's list is by last activity: clicking a row moves nothing, a
/// turn started in a session puts it on top.
pub(crate) fn a_click_moves_no_row_and_a_turn_puts_a_session_on_top(mut cx: HeadlessAppContext) {
    let lulu = crate::boards::repo();
    let rig = rig(&mut cx, 1440., 0, true, None, |window, cx| {
        vec![
            session(window, cx, &lulu, Some("a"), None),
            session(window, cx, &lulu, Some("c"), None),
        ]
    });
    let handle = rig.handle;
    cx.update(|cx| {
        rig.shell.update(cx, |shell, _| {
            shell.set_saved(
                &lulu,
                saved(&[
                    ("a", "Newest", "now"),
                    ("b", "Middle", "1h ago"),
                    ("c", "Oldest", "2h ago"),
                ]),
                None,
            );
        });
    });
    render(&mut cx, handle);
    let order = ["Newest", "Middle", "Oldest"];
    assert_eq!(titles_from(&mut cx, &rig, 0)[..3], order);
    click(&mut cx, handle, ("session", 2_usize));
    assert_eq!(rig.front(&mut cx), 1, "the oldest is in front");
    assert_eq!(
        titles_from(&mut cx, &rig, 0)[..3],
        order,
        "and has not moved"
    );
    click(&mut cx, handle, ("session", 0_usize));
    assert_eq!(rig.front(&mut cx), 0);
    assert_eq!(
        titles_from(&mut cx, &rig, 0)[..3],
        order,
        "a click moves nothing"
    );
    click(&mut cx, handle, ("session", 2_usize));
    // Sending in it puts it on top.
    rig.begin(&mut cx, 1, "keep working");
    assert_eq!(
        titles_from(&mut cx, &rig, 0)[..3],
        ["Oldest", "Newest", "Middle"]
    );
    assert_eq!(rig.row(&mut cx, 0).1, "running");
    assert!(!has(&mut cx, handle, "needs-you"), "running is not waiting");
}

/// The strip over the centre column: there at every width, with the pane's
/// toggle; a double click on it asks the window to zoom and a click on the
/// toggle does not; with the sidebar hidden it holds the gutter's parts.
pub(crate) fn the_strip_is_the_windows_handle(mut cx: HeadlessAppContext) {
    let lulu = crate::boards::repo();
    for width in [1440., 1100.] {
        let rig = rig(&mut cx, width, 0, true, None, |window, cx| {
            vec![session(window, cx, &lulu, Some("s-1"), None)]
        });
        let handle = rig.handle;
        assert!(has(&mut cx, handle, "strip"), "at {width}");
        assert!(has(&mut cx, handle, "pane-toggle"));
        let strip = bounds_of(&mut cx, handle, "strip");
        assert!((strip.size.height.as_f32() - 34.).abs() < f32::EPSILON);
        assert!(
            bounds_of(&mut cx, handle, "pane-toggle").bottom() <= strip.bottom(),
            "the toggle is in the strip, not over the transcript"
        );
        assert_eq!(cx.update(|cx| rig.shell.read(cx).top().zoom_requests()), 0);
        cx.update_window(handle.into(), |_, window, cx| {
            window.double_click("strip", cx);
        })
        .unwrap();
        assert_eq!(
            cx.update(|cx| rig.shell.read(cx).top().zoom_requests()),
            1,
            "a double click on the strip zooms the window"
        );
        // The transcript starts under the strip.
        rig.begin(&mut cx, 0, "a message");
        let transcript = bounds_of(&mut cx, handle, "transcript");
        assert!(transcript.top() >= strip.bottom());
        click(&mut cx, handle, "pane-toggle");
        assert_eq!(
            cx.update(|cx| rig.shell.read(cx).top().zoom_requests()),
            1,
            "the toggle's click is not the strip's"
        );

        // Hidden sidebar: the gutter's parts are in the strip.
        press(&mut cx, handle, "cmd-b");
        assert!(has(&mut cx, handle, "strip-title"));
        assert!(has(&mut cx, handle, "show-sidebar"));
        assert!(bounds_of(&mut cx, handle, "show-sidebar").top() >= strip.top());
    }
}

/// A workspace's header: under the pointer the branch gives way to `…` (no
/// × over it), its menu is New session, Reveal folder and Close workspace, and
/// the keyboard reaches it first (`⇥`), with `⌘.` opening the menu.
pub(crate) fn the_workspace_header_swaps_its_branch_for_a_menu(mut cx: HeadlessAppContext) {
    let lulu = crate::boards::repo();
    let rig = rig(&mut cx, 1440., 0, true, None, |window, cx| {
        vec![session(window, cx, &lulu, Some("s-run"), None)]
    });
    let handle = rig.handle;
    assert!(has(&mut cx, handle, ("branch", 0_usize)));
    assert!(!has(&mut cx, handle, ("group-more", 0_usize)));
    assert!(!has(&mut cx, handle, ("close-workspace", 0_usize)));
    cx.update_window(handle.into(), |_, window, cx| {
        window.hover(("group", 0_usize), cx);
    })
    .unwrap();
    render(&mut cx, handle);
    assert!(has(&mut cx, handle, ("group-more", 0_usize)));
    assert!(
        !has(&mut cx, handle, ("branch", 0_usize)),
        "replaced, not covered"
    );

    // The keyboard: `⇥` from the search field lands on the header.
    cx.update_window(handle.into(), |_, window, cx| {
        window.hover(("session", 0_usize), cx);
    })
    .unwrap();
    press(&mut cx, handle, "cmd-shift-f");
    // The view button first, then the header.
    press(&mut cx, handle, "tab");
    press(&mut cx, handle, "down");
    assert!(has(&mut cx, handle, ("group-more", 0_usize)));
    press(&mut cx, handle, "cmd-.");
    assert_eq!(
        cx.update(|cx| rig.shell.read(cx).menus().words()),
        [
            "New session",
            "New session in a worktree",
            "Reveal folder",
            "Edit project…",
            "Archive all done",
            "Close project"
        ]
    );
    let (header, sheet) = (
        bounds_of(&mut cx, handle, ("group", 0_usize)),
        bounds_of(&mut cx, handle, "row-menu"),
    );
    assert!(sheet.top() >= header.bottom() - px(1.));
    press(&mut cx, handle, "escape");
    assert!(!cx.update(|cx| rig.shell.read(cx).menus().is_open()));
    // `↓` goes on to the first row.
    press(&mut cx, handle, "down");
    assert!(has(&mut cx, handle, ("session-more", 0_usize)));
}

/// The strip says where you are and acts on it: the session's title, the
/// workspace's folder and branch, the changes the session's tools made, and
/// the title's menu, whose Rename edits the title in the strip (also with the
/// sidebar hidden).
pub(crate) fn the_strip_says_where_you_are(mut cx: HeadlessAppContext) {
    let lulu = crate::boards::repo();
    let rig = rig(&mut cx, 1440., 0, true, None, |window, cx| {
        vec![session(window, cx, &lulu, Some("s-1"), None)]
    });
    let handle = rig.handle;
    assert_eq!(
        label_of(&mut cx, handle, "strip-title"),
        "Chips take syn_* colours"
    );
    assert!(has(&mut cx, handle, "strip-project"));
    assert_eq!(label_of(&mut cx, handle, "strip-branch"), "main");
    assert!(
        !has(&mut cx, handle, "strip-changes"),
        "nothing changed: no pill"
    );
    // The rule along the strip's bottom edge is its border; the strip's
    // contents are inside it.
    let strip = bounds_of(&mut cx, handle, "strip");
    assert!(bounds_of(&mut cx, handle, "strip-title").bottom() <= strip.bottom());

    // What the tools changed: the pill, and a click opens the pane on Changes.
    cx.update_window(handle.into(), |_, window, cx| {
        rig.sessions[0].update(cx, |session_view, cx| {
            session_view.set_changes(
                vec![
                    crate::boards::changed("src/a.rs", 10, 1),
                    crate::boards::changed("src/b.rs", 4, 2),
                ],
                cx,
            );
        });
        window.render_frame(cx);
    })
    .unwrap();
    render(&mut cx, handle);
    assert_eq!(
        label_of(&mut cx, handle, "strip-changes"),
        "2 files · +14 −3"
    );
    click(&mut cx, handle, "strip-changes");
    assert!(cx.update(|cx| {
        let session_view = rig.sessions[0].read(cx);
        session_view.pane_open() && session_view.pane_tab() == lulu_app::views::Tab::Changes
    }));
    click(&mut cx, handle, "pane-toggle");

    // The title's menu is the session's: Rename edits it in the strip, with
    // the sidebar hidden too.
    press(&mut cx, handle, "cmd-b");
    assert!(cx.update(|cx| rig.shell.read(cx).dock().is_hidden()));
    click(&mut cx, handle, "strip-title");
    assert_eq!(
        cx.update(|cx| rig.shell.read(cx).menus().words()),
        [
            "Rename",
            "Pin",
            "Copy session id",
            "Archive",
            "Close",
            "Delete…"
        ]
    );
    let (title, sheet) = (
        bounds_of(&mut cx, handle, "strip-title"),
        bounds_of(&mut cx, handle, "row-menu"),
    );
    assert!(
        (title.left() - sheet.left()).as_f32().abs() < 1.5,
        "hung from it: {title:?} {sheet:?}"
    );
    click(&mut cx, handle, ("menu-item", 0_usize));
    assert!(has(&mut cx, handle, "strip-rename"));
    assert!(!has(&mut cx, handle, "strip-title"));
    cx.update_window(handle.into(), |_, window, cx| {
        window.input("Strip rename", cx);
    })
    .unwrap();
    press(&mut cx, handle, "enter");
    assert!(!has(&mut cx, handle, "strip-rename"));
    assert_eq!(label_of(&mut cx, handle, "strip-title"), "Strip rename");
    // `esc` leaves an edit as it was.
    click(&mut cx, handle, "strip-title");
    click(&mut cx, handle, ("menu-item", 0_usize));
    press(&mut cx, handle, "escape");
    assert_eq!(label_of(&mut cx, handle, "strip-title"), "Strip rename");
    press(&mut cx, handle, "cmd-b");
}
