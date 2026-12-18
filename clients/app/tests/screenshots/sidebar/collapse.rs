//! The grouping and a collapsed workspace: their spacing, and both kept over a relaunch.

use super::*;

/// The grouping is kept in `app-state.json` and read back at the next launch;
/// the Archived view is a place to look and is not kept.
pub(crate) fn the_grouping_survives_a_relaunch(mut cx: HeadlessAppContext) {
    use lulu_app::directory::{GroupBy, SidebarList};
    let memory = memory();
    let rig = real_rig_at(&mut cx, &memory, 1440.);
    let handle = rig.handle;
    assert_eq!(
        cx.update(|cx| rig.shell.read(cx).lists().view()),
        SidebarList::Workspaces
    );
    // From the view menu: By time.
    click(&mut cx, handle, "view-menu");
    click(&mut cx, handle, ("menu-item", 1_usize));
    assert_eq!(
        cx.update(|cx| rig.shell.read(cx).lists().view()),
        SidebarList::Time
    );
    cx.update(|cx| rig.shell.update(cx, Shell::keep_now));
    let state = wait_for_state(&mut cx, handle, &memory.state, |state| {
        state.group_by == GroupBy::Time
    });
    let text = std::fs::read_to_string(&memory.state).unwrap();
    assert!(text.contains(r#""group_by": "time""#), "{text}");

    // The Archived view is not what is kept: the file still says time.
    click(&mut cx, handle, "view-menu");
    click(&mut cx, handle, ("menu-item", 2_usize));
    cx.update(|cx| rig.shell.update(cx, Shell::keep_now));
    cx.settle();
    assert_eq!(
        WindowState::load(&memory.state).group_by,
        GroupBy::Time,
        "a place to look is not a way of grouping"
    );

    // The next launch reads it back: the column is by time at once.
    let (lulu, coco) = (memory.worktree.clone(), memory.repository.clone());
    let mut again = None;
    let reopened = cx
        .open_window(size(px(1440.), px(900.)), |window, cx| {
            let first = session(window, cx, &lulu, Some("w-3"), None);
            let shell = cx.new(|cx| {
                let mut shell = Shell::new(None, state.clone(), window, cx);
                shell.hold_clock_still();
                shell.set_saved(
                    &lulu,
                    saved(&[
                        ("w-3", "Read the gitdir pointer", "1m ago"),
                        ("w-1", "Plan the sidebar rail", "yesterday"),
                    ]),
                    None,
                );
                shell.set_saved(&coco, saved(&[("p-2", "Headless", "4m ago")]), None);
                shell.adopt(first, lulu.clone(), window, cx);
                shell
            });
            again = Some(shell.clone());
            cx.new(|cx| Root::new(shell, window, cx))
        })
        .unwrap();
    render(&mut cx, reopened);
    let again = again.unwrap();
    assert_eq!(
        cx.update(|cx| again.read(cx).lists().view()),
        SidebarList::Time
    );
    assert!(has(&mut cx, reopened, "search-new"));
    assert!(!has(&mut cx, reopened, ("group", 0_usize)));
    assert_eq!(label_of(&mut cx, reopened, ("age", 0_usize)), "Today");
    assert_eq!(label_of(&mut cx, reopened, ("age", 1_usize)), "Yesterday");
    assert_eq!(
        (
            label_of(&mut cx, reopened, ("session", 0_usize)),
            value_of(&mut cx, reopened, ("session", 0_usize)),
        ),
        ("Read the gitdir pointer".to_string(), "1m ago".to_string())
    );
    assert_eq!(
        label_of(&mut cx, reopened, ("session-workspace", 0_usize)),
        "lulu-sidebar-wt"
    );

    // Back to By workspace, in the window that keeps its state: the default is
    // not written, so the next launch reads none.
    click(&mut cx, handle, "view-menu");
    click(&mut cx, handle, ("menu-item", 0_usize));
    assert_eq!(
        cx.update(|cx| rig.shell.read(cx).lists().view()),
        SidebarList::Workspaces
    );
    cx.update(|cx| rig.shell.update(cx, Shell::keep_now));
    let state = wait_for_state(&mut cx, handle, &memory.state, |state| {
        state.group_by == GroupBy::Workspace
    });
    assert_eq!(state.group_by, GroupBy::Workspace);
    let text = std::fs::read_to_string(&memory.state).unwrap();
    assert!(!text.contains("group_by"), "{text}");
}

/// The space between two collapsed workspaces is the same whether the list
/// fits or one open workspace makes it taller than the window: the headers and
/// the gap after each section keep their height (`flex_none`) instead of
/// shrinking to fit the scrolling column.
pub(crate) fn collapsed_workspaces_keep_their_spacing_in_a_crowded_list(
    mut cx: HeadlessAppContext,
) {
    let (lulu, coco, milo) = (
        crate::boards::repo(),
        folder("coco-mcp-inspector"),
        folder("milo-guards"),
    );
    let rig = rig(&mut cx, 1440., 0, true, None, |window, cx| {
        vec![
            session(window, cx, &lulu, Some("l-1"), None),
            session(window, cx, &coco, Some("c-1"), None),
            session(window, cx, &milo, Some("m-1"), None),
        ]
    });
    let handle = rig.handle;
    let list: Vec<(String, String, String)> = (1..=40)
        .map(|n| (format!("l-{n}"), format!("Work {n}"), format!("{n}h ago")))
        .collect();
    let borrowed: Vec<(&str, &str, &str)> = list
        .iter()
        .map(|(id, title, when)| (id.as_str(), title.as_str(), when.as_str()))
        .collect();
    cx.update(|cx| {
        rig.shell.update(cx, |shell, cx| {
            shell.set_saved(&lulu, saved(&borrowed), Some("main".to_string()));
            for at in 0..3 {
                shell.set_collapsed(at, true, cx);
            }
        });
    });
    render(&mut cx, handle);
    let top = |cx: &mut HeadlessAppContext, at: usize| {
        bounds_of(cx, handle, ("group", at)).origin.y.as_f32()
    };
    let spacing = |cx: &mut HeadlessAppContext| top(cx, 2) - top(cx, 1);
    let collapsed = spacing(&mut cx);

    // The first workspace open with all its rows: more than the window holds.
    cx.update(|cx| {
        rig.shell.update(cx, |shell, cx| {
            shell.set_collapsed(0, false, cx);
            shell.toggle_fold(0, cx);
        });
    });
    render(&mut cx, handle);
    let sessions = bounds_of(&mut cx, handle, "sessions");
    let header = bounds_of(&mut cx, handle, ("group", 1_usize));
    assert!(
        header.top() > sessions.bottom(),
        "the list overflows the window: the second header starts at {}, the list ends at {}",
        header.top(),
        sessions.bottom()
    );
    let crowded = spacing(&mut cx);
    assert!(
        (crowded - collapsed).abs() < 0.5,
        "two collapsed workspaces are {crowded} apart in a crowded list, {collapsed} when it fits"
    );
}

/// A workspace collapses to its header: a click on it, `⏎`, space, `←` and `→`
/// with the keyboard on it; its rows and its fold row are not drawn, Needs
/// you still lists what waits in it, `⌘1…9` and `⌘A` count what is drawn, a
/// selection loses the rows it hides, a session that comes to the front opens
/// it, and the By time view has no headers (coming back from it opens the
/// workspace of the session in front).
pub(crate) fn a_workspace_collapses_to_its_header(mut cx: HeadlessAppContext) {
    let (lulu, coco) = (crate::boards::repo(), folder("coco-mcp-inspector"));
    let rig = rig(&mut cx, 1440., 0, true, None, |window, cx| {
        vec![
            session(window, cx, &lulu, Some("l-1"), None),
            session(window, cx, &lulu, Some("l-2"), None),
            session(window, cx, &coco, Some("c-1"), None),
        ]
    });
    let handle = rig.handle;
    let list: Vec<(String, String, String)> = (1..=8)
        .map(|n| (format!("l-{n}"), format!("Work {n}"), format!("{n}h ago")))
        .collect();
    let borrowed: Vec<(&str, &str, &str)> = list
        .iter()
        .map(|(id, title, when)| (id.as_str(), title.as_str(), when.as_str()))
        .collect();
    cx.update(|cx| {
        rig.shell.update(cx, |shell, _| {
            shell.set_saved(&lulu, saved(&borrowed), Some("main".to_string()));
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

    a_click_folds_the_header(&mut cx, &rig);
    the_keyboard_folds(&mut cx, &rig);
    the_front_opens_its_workspace(&mut cx, &rig);
    by_time_does_not_fold(&mut cx, &rig);
}

/// Whether the workspace `at` is folded.
fn collapsed(cx: &mut HeadlessAppContext, rig: &Rig, at: usize) -> bool {
    cx.update(|cx| rig.shell.read(cx).lists().groups()[at].collapsed)
}

/// A click on the header folds it and opens it; `⌘1…9`, `⌘A` and the
/// selection count only the rows drawn, and the header's own buttons and the
/// selection's gestures fold nothing.
fn a_click_folds_the_header(cx: &mut HeadlessAppContext, rig: &Rig) {
    let handle = rig.handle;
    // Both are open: a folder open, six rows and the fold row of the first.
    assert_eq!(folder_of(cx, handle, 0), "open");
    assert_eq!(folder_of(cx, handle, 1), "open");
    assert_eq!(titles_from(cx, rig, 0).len(), 6 + 2);
    assert_eq!(label_of(cx, handle, ("fold", 0_usize)), "2 more");

    // A click on the header folds it: the closed folder, no row, no fold row;
    // the header stays, and so does the gap after it.
    click(cx, handle, ("group", 0_usize));
    assert_eq!(folder_of(cx, handle, 0), "collapsed");
    assert!(collapsed(cx, rig, 0));
    assert!(!has(cx, handle, ("fold", 0_usize)));
    assert!(has(cx, handle, ("session-end", 0_usize)));
    assert_eq!(
        titles_from(cx, rig, 0),
        ["Refactor the bridge", "Old idea"],
        "the second workspace's rows are the ones drawn, from number 0"
    );
    // `⌘1…9` counts what is drawn.
    press(cx, handle, "cmd-1");
    assert_eq!(
        rig.front(cx),
        2,
        "the first drawn row is the second workspace's"
    );
    // So does `⌘A`: only the rows drawn, none of the collapsed workspace's.
    tab_to_row(cx, handle, 1);
    press(cx, handle, "cmd-a");
    assert_eq!(selected_now(cx, rig), ["c-1", "c-2"]);
    assert!(
        selected_now(cx, rig).iter().all(|id| !id.starts_with("l-")),
        "nothing of what is not drawn"
    );
    press(cx, handle, "escape");
    assert_eq!(selected_now(cx, rig), Vec::<String>::new());
    // A row selected and then collapsed away leaves the selection.
    cmd_click(cx, handle, ("session", 0_usize));
    assert_eq!(selected_now(cx, rig), ["c-1"]);
    click(cx, handle, ("group", 1_usize));
    assert!(collapsed(cx, rig, 1));
    assert_eq!(
        selected_now(cx, rig),
        Vec::<String>::new(),
        "its workspace collapsed: the row is not drawn"
    );
    click(cx, handle, ("group", 1_usize));
    assert!(!collapsed(cx, rig, 1));
    // `⌘`-click and `⇧`-click are the selection's gestures: not the header's.
    cmd_click(cx, handle, ("group", 0_usize));
    assert!(collapsed(cx, rig, 0));
    shift_click(cx, handle, ("group", 0_usize));
    assert!(collapsed(cx, rig, 0));
    assert!(!collapsed(cx, rig, 1));
    // The `+` and the `…` are buttons of their own: neither folds or opens.
    click(cx, handle, ("new-session", 0_usize));
    assert!(collapsed(cx, rig, 0));
    click(cx, handle, ("group", 0_usize));
    assert!(!collapsed(cx, rig, 0));
    assert_eq!(titles_from(cx, rig, 0).len(), 6 + 2);
    assert_eq!(label_of(cx, handle, ("fold", 0_usize)), "2 more");
    click(cx, handle, ("new-session", 0_usize));
    assert!(!collapsed(cx, rig, 0));
    cx.update_window(handle.into(), |_, window, cx| {
        window.hover(("group", 0_usize), cx);
    })
    .unwrap();
    render(cx, handle);
    click(cx, handle, ("group-more", 0_usize));
    assert!(cx.update(|cx| rig.shell.read(cx).menus().is_open()));
    assert!(!collapsed(cx, rig, 0), "the menu's button does not fold");
    press(cx, handle, "escape");
}

/// The keyboard reaches the header, folds it and opens it; folded, it is a
/// stop of its own.
fn the_keyboard_folds(cx: &mut HeadlessAppContext, rig: &Rig) {
    let handle = rig.handle;
    // The keyboard: `⇥` and `↓` reach the first header. `⏎` and space fold
    // and open, `←` folds, `→` opens, each only when it changes something.
    press(cx, handle, "cmd-shift-f");
    press(cx, handle, "tab");
    press(cx, handle, "down");
    assert!(has(cx, handle, ("group-more", 0_usize)), "on the header");
    for (key, then) in [
        ("enter", true),
        ("enter", false),
        ("space", true),
        ("left", true),
        ("right", false),
        ("right", false),
        ("left", true),
    ] {
        press(cx, handle, key);
        assert_eq!(collapsed(cx, rig, 0), then, "after {key}");
        assert_eq!(
            folder_of(cx, handle, 0),
            if then { "collapsed" } else { "open" }
        );
    }
    // Folded, the header is a stop of its own: `↓` goes to the next header,
    // not to a row that is not drawn.
    press(cx, handle, "down");
    assert!(has(cx, handle, ("group-more", 1_usize)), "the next header");
    assert!(!has(cx, handle, ("group-more", 0_usize)));
    press(cx, handle, "up");
    assert!(has(cx, handle, ("group-more", 0_usize)));
    press(cx, handle, "right");
    assert!(!collapsed(cx, rig, 0));
    press(cx, handle, "escape");
}

/// Needs you mirrors what waits in a folded workspace, and a session that
/// comes to the front, or is renamed, opens its workspace.
fn the_front_opens_its_workspace(cx: &mut HeadlessAppContext, rig: &Rig) {
    let handle = rig.handle;
    // Needs you mirrors what waits in a folded workspace, and nothing leaves
    // it: the row is in Needs you and not in the workspace.
    click(cx, handle, ("group", 1_usize));
    assert!(collapsed(cx, rig, 1));
    // The turn ends while the person is in the first session.
    cx.update_window(handle.into(), |_, window, cx| {
        rig.shell
            .update(cx, |shell, cx| shell.switch_to(0, window, cx));
    })
    .unwrap();
    finish_turn(rig, cx, 2, "refactor the bridge");
    assert_eq!(
        rig.needs_row(cx, 0),
        ("Refactor the bridge".to_string(), "done".to_string())
    );
    assert_eq!(rig.needs_workspace(cx, 0), "coco-mcp-inspector");
    assert_eq!(titles_from(cx, rig, 0).len(), 6, "the first one's, six");
    // A click on it brings the session to the front with its row in sight:
    // the workspace opens.
    click(cx, handle, ("needs-session", 0_usize));
    assert_eq!(rig.front(cx), 2);
    assert!(!collapsed(cx, rig, 1));
    assert_eq!(folder_of(cx, handle, 1), "open");
    assert!(titles_from(cx, rig, 0).contains(&"Refactor the bridge".to_string()));

    // A session that comes to the front opens its workspace, whatever brings
    // it there (`switch_to`: a row, `⌘N`, `⌃⇥`, a search hit), a session in
    // the list or not.
    click(cx, handle, ("group", 0_usize));
    assert!(collapsed(cx, rig, 0));
    cx.update_window(handle.into(), |_, window, cx| {
        rig.shell
            .update(cx, |shell, cx| shell.switch_to(1, window, cx));
    })
    .unwrap();
    render(cx, handle);
    assert_eq!(rig.front(cx), 1);
    assert!(!collapsed(cx, rig, 0));
    assert_eq!(folder_of(cx, handle, 0), "open");
    // Renaming a session (`F2`, the menu) shows its row too.
    click(cx, handle, ("group", 0_usize));
    cx.update_window(handle.into(), |_, window, cx| {
        rig.shell
            .update(cx, |shell, cx| shell.rename_session("l-3", window, cx));
    })
    .unwrap();
    render(cx, handle);
    assert!(!collapsed(cx, rig, 0));
    assert!(has(cx, handle, ("session-rename", 2_usize)), "in sight");
    press(cx, handle, "escape");
}

/// By time has no headers and no folding; back to By workspace, the front's
/// workspace is open.
fn by_time_does_not_fold(cx: &mut HeadlessAppContext, rig: &Rig) {
    let handle = rig.handle;
    // By time has no headers and no folding: a collapsed workspace's rows
    // are all in their day groups.
    click(cx, handle, ("group", 0_usize));
    click(cx, handle, ("group", 1_usize));
    assert!(collapsed(cx, rig, 0));
    assert!(collapsed(cx, rig, 1));
    click(cx, handle, "view-menu");
    click(cx, handle, ("menu-item", 1_usize));
    assert!(!has(cx, handle, ("group-folder", 0_usize)));
    assert!(!has(cx, handle, ("group", 0_usize)));
    assert!(has(cx, handle, ("session", 0_usize)));
    assert!(collapsed(cx, rig, 0), "the view does not open it");
    // Back to By workspace, the workspace of the session in front is open, so
    // its row is in sight; the other is as it was left.
    click(cx, handle, "view-menu");
    click(cx, handle, ("menu-item", 0_usize));
    assert_eq!(rig.front(cx), 1);
    assert_eq!(folder_of(cx, handle, 0), "open");
    assert_eq!(folder_of(cx, handle, 1), "collapsed", "as it was left");
}

/// What is collapsed is kept in `app-state.json` and read back at the next
/// launch; opening it again removes the key, and the first session of a
/// launch does not open the workspace it is in.
pub(crate) fn the_collapse_survives_a_relaunch(mut cx: HeadlessAppContext) {
    let memory = memory();
    let rig = real_rig_at(&mut cx, &memory, 1440.);
    let handle = rig.handle;
    let (lulu, coco) = (memory.worktree.clone(), memory.repository.clone());
    assert!(cx.update(|cx| rig
        .shell
        .read(cx)
        .lists()
        .groups()
        .iter()
        .all(|group| !group.collapsed)));
    click(&mut cx, handle, ("group", 1_usize));
    assert_eq!(folder_of(&mut cx, handle, 1), "collapsed");
    cx.update(|cx| rig.shell.update(cx, Shell::keep_now));
    let place = cx.update(|cx| rig.shell.read(cx).lists().groups()[1].path.clone());
    let state = wait_for_state(&mut cx, handle, &memory.state, |state| {
        state.collapsed == [place.clone()]
    });
    let text = std::fs::read_to_string(&memory.state).unwrap();
    assert!(text.contains(r#""collapsed""#), "{text}");

    // The next launch reads it: the second workspace starts folded, with the
    // first session in the first.
    let launch = |cx: &mut HeadlessAppContext, in_folder: &Path| {
        let (state, lulu, coco, in_folder) = (
            state.clone(),
            lulu.clone(),
            coco.clone(),
            in_folder.to_path_buf(),
        );
        let mut made = None;
        let window = cx
            .open_window(size(px(1440.), px(900.)), |window, cx| {
                let first = session(window, cx, &in_folder, Some("w-3"), None);
                let shell = cx.new(|cx| {
                    let mut shell = Shell::new(None, state, window, cx);
                    shell.hold_clock_still();
                    shell.set_saved(
                        &lulu,
                        saved(&[("w-3", "Read the gitdir pointer", "1m ago")]),
                        None,
                    );
                    shell.set_saved(&coco, saved(&[("p-2", "Headless", "4m ago")]), None);
                    shell.adopt(first, in_folder.clone(), window, cx);
                    shell
                });
                made = Some(shell.clone());
                cx.new(|cx| Root::new(shell, window, cx))
            })
            .unwrap();
        render(cx, window);
        (window, made.unwrap())
    };
    let (window, again) = launch(&mut cx, &lulu);
    let flags: Vec<bool> = cx.update(|cx| {
        again
            .read(cx)
            .lists()
            .groups()
            .iter()
            .map(|listed| listed.collapsed)
            .collect()
    });
    assert_eq!(flags, [false, true]);
    assert_eq!(folder_of(&mut cx, window, 0), "open");
    assert_eq!(folder_of(&mut cx, window, 1), "collapsed");
    assert!(has(&mut cx, window, ("session", 0_usize)));
    assert!(
        !has(&mut cx, window, ("session", 1_usize)),
        "folded: no row"
    );

    // A launch whose first session is in the folded workspace leaves it
    // folded: the person left it so. A session that comes later opens it.
    let (window, again) = launch(&mut cx, &coco);
    assert_eq!(folder_of(&mut cx, window, 1), "collapsed");
    cx.update_window(window.into(), |_, window, cx| {
        let later = session(window, cx, &coco, Some("p-9"), None);
        again.update(cx, |shell, cx| {
            shell.adopt(later, coco.clone(), window, cx);
        });
    })
    .unwrap();
    render(&mut cx, window);
    assert_eq!(folder_of(&mut cx, window, 1), "open");

    // Opened again in the window that keeps its state, the key goes: nothing
    // is written for what is not collapsed.
    click(&mut cx, handle, ("group", 1_usize));
    assert_eq!(folder_of(&mut cx, handle, 1), "open");
    cx.update(|cx| rig.shell.update(cx, Shell::keep_now));
    let state = wait_for_state(&mut cx, handle, &memory.state, |state| {
        state.collapsed.is_empty()
    });
    assert!(state.collapsed.is_empty());
    let text = std::fs::read_to_string(&memory.state).unwrap();
    assert!(!text.contains("collapsed"), "{text}");
}
