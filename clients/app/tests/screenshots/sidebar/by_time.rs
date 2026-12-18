//! The list by time: its board, a crowded list's rows, switching to it and back.

use super::*;

// -- By time -------------------------------------------------------------------

/// The two boards' workspaces for the By time checks: sessions from today to
/// a month ago in both, and four open: the one in front, one running, one
/// that ended while nobody looked and one that waits.
fn time_rig(cx: &mut HeadlessAppContext) -> Rig {
    let (lulu, coco) = (crate::boards::repo(), folder("coco-mcp-inspector"));
    let rig = rig(cx, 1440., 0, true, None, |window, cx| {
        vec![
            session(window, cx, &lulu, Some("s-md"), None),
            session(window, cx, &lulu, Some("s-explain"), None),
            session(window, cx, &coco, Some("s-bridge"), None),
            session(window, cx, &lulu, Some("s-t2"), None),
        ]
    });
    cx.update(|cx| {
        rig.shell.update(cx, |shell, _| {
            let mut rows = saved(&[
                ("s-md", "Markdown in the app's own style", "now"),
                ("s-explain", "Explain capabilities/", "1m ago"),
                ("s-sidebar", "Sidebar sessions design", "3m ago"),
                ("s-t1", "What files did I just link?", "2h ago"),
                ("s-t2", "Shell card says esc skip", "4h ago"),
                ("s-t3", "Chips take syn_* colours", "9h ago"),
                ("s-y1", "Long paste as a chip", "yesterday"),
                ("s-w1", "Explain this project in ten lines", "3d ago"),
                ("s-o1", "Capabilities with Groq", "20d ago"),
            ]);
            // Two of them ran in worktrees, as on the Sidebar board: one with
            // commits of its own, one clean.
            for (id, name, branch) in [
                ("s-t1", WORKTREE_AHEAD, "lulu/link-files"),
                ("s-y1", WORKTREE_CLEAN, "lulu/syn-colours"),
            ] {
                if let Some(row) = rows.iter_mut().find(|row| row.id == id) {
                    row.tree = Some(lulu_app::sessions::Tree {
                        folder: crate::boards::repo_dir().join(".lulu/worktrees").join(name),
                        branch: Some(branch.to_string()),
                    });
                }
            }
            shell.set_saved(&lulu, rows, Some("main".to_string()));
            shell.set_saved(
                &coco,
                saved(&[
                    ("s-bridge", "Refactor the bridge", "1h ago"),
                    ("s-c1", "What is this project about?", "5h ago"),
                    ("s-c2", "Headless screenshot flows", "yesterday"),
                    ("s-c3", "Revert told to the model", "6d ago"),
                    ("s-c4", "The first try at the bridge", "24d ago"),
                ]),
                Some("bridge-rewrite".to_string()),
            );
            board_git(shell, &lulu, &coco);
        });
    });
    // The window is behind, as it is for the whole board: the system
    // announces the question, and no card is over the sidebar.
    cx.update(|cx| {
        rig.shell
            .update(cx, |shell, cx| shell.set_active(false, cx));
    });
    rig.begin(cx, 1, "explain capabilities");
    rig.play(
        cx,
        1,
        vec![crate::boards::read("c1", crate::cards::SHELL_RS)],
    );
    // The light on the running title is caught mid-sweep, as on the Sidebar board.
    cx.update(|cx| {
        rig.sessions[1].update(cx, |session_view, cx| {
            session_view.hold_light(LIGHT_AT);
            cx.notify();
        });
    });
    rig.begin(cx, 2, "refactor the bridge");
    rig.play(cx, 2, bridge_question(3));
    finish_turn(&rig, cx, 3, "say skip, not leave out");
    rig
}

/// The title and meta of the By time rows `0..count`.
fn time_rows(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    count: usize,
) -> Vec<(String, String)> {
    (0..count)
        .map(|at| {
            (
                label_of(cx, handle, ("session", at)),
                value_of(cx, handle, ("session", at)),
            )
        })
        .collect()
}

/// The By time board (`app.md` §11): every workspace's sessions in one list
/// under Today, Yesterday, Last 7 days and Older, newest first, each row naming
/// its workspace before its slot, Needs you on top and still
/// a mirror, no workspace header, a `+` at the search row, today's group folded
/// at six with `2 more`. It is reached as a person reaches it: the view menu at
/// the search field.
pub(crate) fn time_board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let rig = time_rig(&mut cx);
    let handle = rig.handle;
    assert!(has(&mut cx, handle, ("group", 0_usize)), "by workspace");
    assert!(!has(&mut cx, handle, "search-new"), "no + at the search");

    choosing_by_time(&mut cx, &rig);
    needs_you_on_top(&mut cx, &rig);
    the_rows_by_time(&mut cx, &rig);
    the_slot_and_the_workspace(&mut cx, &rig);
    the_pointer_on_a_row_drawn(&mut cx, &rig, out, dark);
}

/// By time chosen from the view menu.
fn choosing_by_time(cx: &mut HeadlessAppContext, rig: &Rig) {
    let handle = rig.handle;
    click(cx, handle, "view-menu");
    assert_eq!(
        cx.update(|cx| rig.shell.read(cx).menus().words()),
        ["By project", "By time", "Archived"]
    );
    click(cx, handle, ("menu-item", 1_usize));
    assert!(!cx.update(|cx| rig.shell.read(cx).menus().is_open()));
    assert_eq!(
        cx.update(|cx| rig.shell.read(cx).lists().view()),
        lulu_app::directory::SidebarList::Time
    );
}

/// No workspace header, the day groups once each, and Needs you on top.
fn needs_you_on_top(cx: &mut HeadlessAppContext, rig: &Rig) {
    let handle = rig.handle;
    // No workspace header; the day groups, once each.
    assert!(!has(cx, handle, ("group", 0_usize)));
    assert!(!has(cx, handle, ("group", 1_usize)));
    let headings: Vec<String> = (0..4_usize)
        .map(|at| label_of(cx, handle, ("age", at)))
        .collect();
    assert_eq!(headings, ["Today", "Yesterday", "Last 7 days", "Older"]);
    assert!(!has(cx, handle, ("age", 4_usize)));

    // Needs you on top, a mirror: what waits and what ended, each naming its
    // workspace, and both rows are in their day group too.
    assert_eq!(label_of(cx, handle, "needs-you"), "Needs you");
    assert_eq!(value_of(cx, handle, "needs-you"), "2");
    assert_eq!(
        rig.needs_row(cx, 0),
        (
            "Shell card says esc skip".to_string(),
            "done · main · 3 files changed".to_string()
        )
    );
    assert_eq!(
        rig.needs_row(cx, 1),
        (
            "Refactor the bridge".to_string(),
            "waiting on you · bridge-rewrite · 2 commits ahead".to_string()
        )
    );
    assert_eq!(rig.needs_workspace(cx, 0), "lulu-coding-agent");
    assert_eq!(rig.needs_workspace(cx, 1), "coco-mcp-inspector");
    let (needs, first_heading) = (
        bounds_of(cx, handle, "needs-you"),
        bounds_of(cx, handle, ("age", 0_usize)),
    );
    assert!(needs.bottom() <= first_heading.top(), "Needs you is on top");
}

/// Each day group's rows, newest activity first, across both workspaces.
fn the_rows_by_time(cx: &mut HeadlessAppContext, rig: &Rig) {
    let handle = rig.handle;
    // Today's group: the newest six of eight, newest activity first. The
    // running, the done and the waiting session lead (their agents did
    // something), then the saved ones by time; each row's tooltip says the
    // state or the time, and the row names its workspace.
    let rows = time_rows(cx, handle, 13);
    let dirty = " · main · 3 files changed";
    let ahead = " · bridge-rewrite · 2 commits ahead";
    let said = |at: usize, title: &str, when: &str| {
        assert_eq!(
            (rows[at].0.as_str(), rows[at].1.as_str()),
            (title, when),
            "{rows:?}"
        );
    };
    said(0, "Explain capabilities/", &format!("running{dirty}"));
    said(1, "Shell card says esc skip", &format!("done{dirty}"));
    said(2, "Refactor the bridge", &format!("waiting on you{ahead}"));
    said(
        3,
        "Markdown in the app's own style",
        &format!("just now{dirty}"),
    );
    said(4, "Sidebar sessions design", &format!("3m ago{dirty}"));
    said(
        5,
        "What files did I just link?",
        "2h ago · lulu/link-files · 2 commits ahead",
    );
    assert_eq!(label_of(cx, handle, ("day-fold", 0_usize)), "2 more");
    assert!(!has(cx, handle, ("day-fold", 1_usize)), "two are few");
    // Then Yesterday, Last 7 days and Older, across both workspaces.
    said(6, "Long paste as a chip", "yesterday · lulu/syn-colours");
    said(7, "Headless screenshot flows", &format!("yesterday{ahead}"));
    said(
        8,
        "Explain this project in ten lines",
        &format!("3 days ago{dirty}"),
    );
    said(9, "Revert told to the model", &format!("6 days ago{ahead}"));
    said(10, "Capabilities with Groq", &format!("20 days ago{dirty}"));
    said(
        11,
        "The first try at the bridge",
        &format!("24 days ago{ahead}"),
    );
}

/// The git slot, the workspace each row names and the marks of the row in
/// front, and the search row's `+` and view button.
fn the_slot_and_the_workspace(cx: &mut HeadlessAppContext, rig: &Rig) {
    let handle = rig.handle;
    // The slot holds the git icon, but for the rows that need you: the clean
    // worktree, the dirty workspace and the folder with commits ahead, in
    // their colours, and the light is on the running title.
    for (at, git) in [
        (0_usize, true),
        (1, false),
        (2, false),
        (3, true),
        (5, true),
    ] {
        assert_eq!(has(cx, handle, ("session-git", at)), git, "row {at}");
    }
    crate::theme::drawn_in_roles(
        cx,
        handle,
        &[
            (("session-git", 0_usize).into(), Part::Whole, Role::Warn),
            (("session-git", 5_usize).into(), Part::Whole, Role::Ahead),
            (("session-git", 6_usize).into(), Part::Whole, Role::Hint),
            (("session-git", 7_usize).into(), Part::Whole, Role::Ahead),
        ],
    );
    assert!(
        crate::theme::shows_role(cx, handle, ("session-title", 0_usize).into(), Role::Glint) > 0,
        "the light is on the running title"
    );
    assert!(!has(cx, handle, ("session", 12_usize)), "no more rows");
    // Each row names its workspace, no wider than 90 px and cut to `…` before
    // the title is: the title, which says which session it is, keeps 120 px.
    for at in 0..12_usize {
        let (title, workspace) = (
            bounds_of(cx, handle, ("session-title", at)),
            bounds_of(cx, handle, ("session-workspace", at)),
        );
        assert!(
            workspace.size.width.as_f32() <= 90.5,
            "row {at}: the workspace is wider than 90 px: {workspace:?}"
        );
        assert!(
            title.size.width.as_f32() >= 119.5 && title.size.width > workspace.size.width,
            "row {at}: the title keeps 120 px and is wider than the workspace: {title:?} {workspace:?}"
        );
    }
    for (at, name) in [
        "lulu-coding-agent",
        "lulu-coding-agent",
        "coco-mcp-inspector",
    ]
    .into_iter()
    .enumerate()
    {
        assert_eq!(label_of(cx, handle, ("session-workspace", at)), name);
    }
    // The session in front is marked, as in its workspace.
    assert_eq!(
        cx.update_window(handle.into(), |_, window, _| window
            .try_find(("session", 3_usize))
            .and_then(|found| found.selected()))
            .unwrap(),
        Some(true)
    );
    // `+` is at the search row, with the view button after it.
    let (search, plus, view) = (
        bounds_of(cx, handle, "search"),
        bounds_of(cx, handle, "search-new"),
        bounds_of(cx, handle, "view-menu"),
    );
    assert!(search.right() <= plus.left() && plus.right() <= view.left());
    assert_eq!(
        label_of(cx, handle, "search-new"),
        "New session in lulu-coding-agent"
    );
}

/// The pointer on a row of the second workspace: the `…` in the slot's box.
/// The board.
fn the_pointer_on_a_row_drawn(cx: &mut HeadlessAppContext, rig: &Rig, out: &Path, dark: bool) {
    let handle = rig.handle;
    // The pointer is on a row of the second workspace: the slot gives way to
    // `…`, as in the workspaces' list, and the workspace's name stays. The
    // button is drawn in the slot's own box.
    let slot = bounds_of(cx, handle, ("session-git", 7_usize));
    cx.update_window(handle.into(), |_, window, cx| {
        window.hover(("session", 7_usize), cx);
    })
    .unwrap();
    render(cx, handle);
    assert!(has(cx, handle, ("session-more", 7_usize)));
    assert!(!has(cx, handle, ("session-git", 7_usize)));
    assert!(has(cx, handle, ("session-workspace", 7_usize)));
    assert_eq!(
        bounds_of(cx, handle, ("session-more", 7_usize)),
        slot,
        "the `…` is where the slot was"
    );
    capture(
        cx,
        handle,
        out,
        &crate::golden::named("app-sidebar-time", dark),
    );
}

/// Switching to By time and back: from the view menu, from the View menu of
/// the bar and from the palette's Settings group (each ends on the same view),
/// the fold of each day group on its own, `⌘1…9` counting the rows as drawn,
/// and a floating sidebar opening on the view.
/// By time puts every workspace's rows in one list, and the list is a
/// scrolling column: when it is taller than the window, a row keeps the
/// height of §4 (`space::ROW`) instead of shrinking to fit (`flex_none`), so
/// the two views have the same rhythm.
pub(crate) fn a_crowded_by_time_list_keeps_its_rows_tall(mut cx: HeadlessAppContext) {
    use lulu_app::directory::SidebarList;
    let lulu = crate::boards::repo();
    let rig = rig(&mut cx, 1440., 0, true, None, |window, cx| {
        vec![session(window, cx, &lulu, Some("c-t0"), None)]
    });
    let handle = rig.handle;
    // Eight sessions in each of the four age groups: six shown and a fold
    // under each, more than a 900 px window holds.
    let mut rows = Vec::new();
    for (age, when) in [
        ("t", "1m ago"),
        ("y", "yesterday"),
        ("w", "3d ago"),
        ("o", "20d ago"),
    ] {
        for n in 0..8 {
            rows.push((format!("c-{age}{n}"), format!("Session {age} {n}"), when));
        }
    }
    let list: Vec<(&str, &str, &str)> = rows
        .iter()
        .map(|(id, title, when)| (id.as_str(), title.as_str(), *when))
        .collect();
    cx.update_window(handle.into(), |_, window, cx| {
        rig.shell.update(cx, |shell, cx| {
            shell.set_saved(&lulu, saved(&list), Some("main".to_string()));
            shell.run(lulu_app::keymap::Act::View(SidebarList::Time), window, cx);
        });
    })
    .unwrap();
    render(&mut cx, handle);
    assert_eq!(
        cx.update(|cx| rig.shell.read(cx).lists().view()),
        SidebarList::Time
    );
    let list = bounds_of(&mut cx, handle, "sessions");
    let last = bounds_of(&mut cx, handle, ("session", 23_usize));
    assert!(
        last.bottom() > list.bottom(),
        "the list overflows the window: last row ends at {}, the list at {}",
        last.bottom(),
        list.bottom()
    );
    for number in [0_usize, 5, 6, 12, 18, 23] {
        let row = bounds_of(&mut cx, handle, ("session", number));
        assert!(
            (row.size.height.as_f32()
                - lulu_app::theme::space::row(lulu_app::theme::TextSize::DEFAULT))
            .abs()
                < 0.5,
            "row {number} is {} tall in a crowded list",
            row.size.height
        );
    }
}

pub(crate) fn switching_to_by_time_and_back(mut cx: HeadlessAppContext) {
    use lulu_app::directory::SidebarList;
    let rig = time_rig(&mut cx);
    let handle = rig.handle;
    let view = |cx: &mut HeadlessAppContext| cx.update(|cx| rig.shell.read(cx).lists().view());
    assert_eq!(view(&mut cx), SidebarList::Workspaces);

    // The View menu of the bar (`Act::View`).
    cx.update_window(handle.into(), |_, window, cx| {
        rig.shell.update(cx, |shell, cx| {
            shell.run(lulu_app::keymap::Act::View(SidebarList::Time), window, cx);
        });
    })
    .unwrap();
    render(&mut cx, handle);
    assert_eq!(view(&mut cx), SidebarList::Time);
    assert!(has(&mut cx, handle, ("age", 0_usize)));
    // The view menu marks the one in use.
    click(&mut cx, handle, "view-menu");
    assert_eq!(
        cx.update(|cx| rig.shell.read(cx).menus().words()),
        ["By project", "By time", "Archived"]
    );
    click(&mut cx, handle, ("menu-item", 0_usize));
    assert_eq!(view(&mut cx), SidebarList::Workspaces);
    assert!(has(&mut cx, handle, ("group", 0_usize)));
    assert!(!has(&mut cx, handle, ("age", 0_usize)));
    assert!(!has(&mut cx, handle, "search-new"));

    // The palette's Settings group: `Sidebar › By time`.
    press(&mut cx, handle, "cmd-k");
    cx.update_window(handle.into(), |_, window, cx| {
        window.input("sidebar by time", cx);
    })
    .unwrap();
    render(&mut cx, handle);
    press(&mut cx, handle, "enter");
    assert_eq!(view(&mut cx), SidebarList::Time, "the palette's row");
    assert!(!has(&mut cx, handle, "palette-overlay"));

    // Each day group folds on its own: Today holds eight rows.
    assert_eq!(label_of(&mut cx, handle, ("day-fold", 0_usize)), "2 more");
    assert!(!has(&mut cx, handle, ("session", 12_usize)));
    click(&mut cx, handle, ("day-fold", 0_usize));
    assert_eq!(
        label_of(&mut cx, handle, ("day-fold", 0_usize)),
        "Show fewer"
    );
    let rows = time_rows(&mut cx, handle, 14);
    assert_eq!(rows[6].0, "What is this project about?");
    assert_eq!(rows[7].0, "Chips take syn_* colours");
    assert_eq!(rows[8].0, "Long paste as a chip", "Yesterday follows");
    assert!(!has(&mut cx, handle, ("session", 14_usize)));
    click(&mut cx, handle, ("day-fold", 0_usize));
    assert_eq!(label_of(&mut cx, handle, ("day-fold", 0_usize)), "2 more");

    // `⌘1…9` counts the rows as drawn: the fourth is today's fourth.
    press(&mut cx, handle, "cmd-4");
    assert_eq!(rig.front(&mut cx), 0, "Markdown in the app's own style");
    press(&mut cx, handle, "cmd-1");
    assert_eq!(rig.front(&mut cx), 1, "the running one, first of all");

    // The Archived view goes back to the grouping it came from.
    click(&mut cx, handle, "view-menu");
    click(&mut cx, handle, ("menu-item", 2_usize));
    assert_eq!(view(&mut cx), SidebarList::Archived);
    click(&mut cx, handle, "archived-back");
    assert_eq!(
        view(&mut cx),
        SidebarList::Time,
        "back to what it was grouped by"
    );

    // A view chosen where the sidebar floats opens it, on that view.
    let narrow = {
        let (lulu, coco) = (crate::boards::repo(), folder("coco-mcp-inspector"));
        let narrow = rig_at_width(&mut cx, &lulu, &coco);
        cx.update_window(narrow.handle.into(), |_, window, cx| {
            narrow.shell.update(cx, |shell, cx| {
                shell.run(lulu_app::keymap::Act::View(SidebarList::Time), window, cx);
            });
        })
        .unwrap();
        render(&mut cx, narrow.handle);
        narrow
    };
    assert!(cx.update(|cx| narrow.shell.read(cx).dock().float_open()));
    assert!(has(&mut cx, narrow.handle, "search-new"));
}

/// A window too narrow for the sidebar beside the session, over two sessions.
fn rig_at_width(cx: &mut HeadlessAppContext, lulu: &Path, coco: &Path) -> Rig {
    rig(cx, 900., 0, true, None, |window, cx| {
        vec![
            session(window, cx, lulu, Some("s-run"), None),
            session(window, cx, coco, Some("s-bridge"), None),
        ]
    })
}
