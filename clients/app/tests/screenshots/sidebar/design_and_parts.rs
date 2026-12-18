//! The Sidebar board, floating too, and its parts: a workspace header, the strip, a selection.

use super::*;

/// The sidebar's second board: in a window too narrow for it beside the
/// session (900 px), the sidebar of [`design_board`] floating over the
/// session, opened from the strip's toggle.
pub(crate) fn floating_board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let rig = states(&mut cx, 900.);
    render(&mut cx, rig.handle);
    click(&mut cx, rig.handle, "show-sidebar");
    render(&mut cx, rig.handle);
    assert!(cx.update(|cx| rig.shell.read(cx).dock().float_open()));
    capture(
        &mut cx,
        rig.handle,
        out,
        &crate::golden::named("app-sidebar-narrow", dark),
    );
}

/// The board of the design "Sessions in the sidebar" (`app.md` §11): Needs you
/// on top (a session that ended and one that waits, each with its workspace),
/// then the first workspace's sessions in one list by last activity (the one
/// running and the one that ended first, the one in front after them, one being
/// renamed in its row) with the newest six and `▸ 38 more`, the second
/// workspace with its waiting session, a row with the pointer on it and its
/// menu open on Delete…, both panel toggles in the window's corners and the
/// review pane's tooltip showing.
pub(crate) fn design_board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let rig = design_rig(&mut cx);

    needs_you_mirrors(&mut cx, &rig);
    the_rows_by_activity(&mut cx, &rig);
    the_slot_the_light_and_the_rename(&mut cx, &rig);
    a_rows_menu_and_the_toggle_drawn(&mut cx, &rig, out, dark);
}

/// Needs you: the session that ended and the one that waits, each naming
/// its workspace, with its state's icon, and its title kept.
fn needs_you_mirrors(cx: &mut HeadlessAppContext, rig: &Rig) {
    let handle = rig.handle;
    // Needs you: the session that ended and the one that waits, each naming its
    // workspace; a mirror, so both stay in their workspaces.
    assert_eq!(label_of(cx, handle, "needs-you"), "Needs you");
    assert_eq!(value_of(cx, handle, "needs-you"), "2");
    assert_eq!(label_of(cx, handle, "needs-count"), "2 need you");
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
    // A session that needs you has its state's icon in the slot, not the git
    // icon its folder would give it.
    for at in 0..2_usize {
        assert!(has(cx, handle, ("needs-state", at)));
        assert!(!has(cx, handle, ("needs-git", at)));
    }
    assert_eq!(rig.needs_workspace(cx, 0), "lulu-coding-agent");
    assert_eq!(rig.needs_workspace(cx, 1), "coco-mcp-inspector");
    assert!(!has(cx, handle, ("needs-session", 2_usize)));
    // A mirrored row gives its workspace's name up to the title, never the
    // title to the name: the label is no wider than 90 px, and the title, which
    // says which session wants you, keeps at least 120 px and is wider than it.
    for at in 0..2_usize {
        let (title, label) = (
            bounds_of(cx, handle, ("needs-title", at)),
            bounds_of(cx, handle, ("needs-workspace", at)),
        );
        assert!(label.size.width.as_f32() <= 90.5, "row {at}: {label:?}");
        assert!(
            title.size.width.as_f32() >= 119.5 && title.size.width > label.size.width,
            "row {at}: the title keeps 120 px and is wider than the label: {title:?} {label:?}"
        );
    }
}

/// The rows: one list per workspace by last activity, the newest six and a
/// fold for the rest.
fn the_rows_by_activity(cx: &mut HeadlessAppContext, rig: &Rig) {
    // The rows: one list per workspace by last activity, open or saved alike,
    // the newest six and a fold for the rest, and no day heading anywhere.
    let rows: Vec<(String, String)> = (0..8).map(|at| rig.row(cx, at)).collect();
    let words = |at: usize| (rows[at].0.as_str(), rows[at].1.as_str());
    assert_eq!(
        words(0),
        ("Explain capabilities/", "running · main · 3 files changed")
    );
    assert_eq!(
        words(1),
        ("Shell card says esc skip", "done · main · 3 files changed")
    );
    assert_eq!(
        words(2),
        (
            "Markdown in the app's own style",
            "just now · main · 3 files changed"
        )
    );
    assert_eq!(
        words(3),
        ("Sidebar sessions design", "3m ago · main · 3 files changed")
    );
    assert_eq!(
        words(4),
        (
            "What files did I just link?",
            "2h ago · lulu/link-files · 2 commits ahead"
        ),
        "a worktree with commits of its own: its branch and its count, not the workspace's"
    );
    assert_eq!(
        words(5),
        ("Chips take syn_* colours", "9h ago · lulu/syn-colours"),
        "a clean worktree: the whole branch after the time, in its tooltip"
    );
    assert_eq!(
        words(6),
        (
            "Refactor the bridge",
            "waiting on you · bridge-rewrite · 2 commits ahead"
        )
    );
    assert_eq!(
        words(7),
        (
            "What is this project about?",
            "24 days ago · bridge-rewrite · 2 commits ahead"
        )
    );
}

/// The slot at the right end, the light on the running title, and the
/// newest saved session's title as a field.
fn the_slot_the_light_and_the_rename(cx: &mut HeadlessAppContext, rig: &Rig) {
    let handle = rig.handle;
    // The slot at the right end: a state that needs you takes it over (done,
    // waiting); every other row has the git icon of its folder, which is
    // `warn`, `ahead` and `hint` as the folder is changed, ahead or clean, and
    // a row in its own workspace's list names no workspace.
    for (at, git) in [
        (0_usize, true),
        (1, false),
        (2, true),
        (4, true),
        (5, true),
        (6, false),
        (7, true),
    ] {
        assert_eq!(
            has(cx, handle, ("session-git", at)),
            git,
            "row {at} holds the git icon: {git}"
        );
        assert_eq!(has(cx, handle, ("session-state", at)), !git, "row {at}");
    }
    assert!(!has(cx, handle, ("session-workspace", 5_usize)));
    crate::theme::drawn_in_roles(
        cx,
        handle,
        &[
            (("session-git", 0_usize).into(), Part::Whole, Role::Warn),
            (("session-git", 2_usize).into(), Part::Whole, Role::Warn),
            (("session-git", 4_usize).into(), Part::Whole, Role::Ahead),
            (("session-git", 5_usize).into(), Part::Whole, Role::Hint),
            (("session-git", 7_usize).into(), Part::Whole, Role::Ahead),
            (("session-state", 1_usize).into(), Part::Whole, Role::Ok),
            (("session-state", 6_usize).into(), Part::Whole, Role::Warn),
        ],
    );
    // The running title has the light on `ain`; no other title has any.
    assert_eq!(cx.update(|cx| rig.shell.read(cx).glow(1)), Some(6));
    let lit = |cx: &mut HeadlessAppContext, at: usize| {
        crate::theme::shows_role(cx, handle, ("session-title", at).into(), Role::Glint)
    };
    assert!(lit(cx, 0) > 0, "the light is on the running title");
    for at in 1..6_usize {
        assert_eq!(lit(cx, at), 0, "row {at} has no light");
    }
    for at in 0..8_usize {
        assert!(!has(cx, handle, ("span", at)), "no day heading");
    }
    assert_eq!(label_of(cx, handle, ("fold", 0_usize)), "38 more");
    assert!(!has(cx, handle, ("fold", 1_usize)), "two are few");
    assert!(!has(cx, handle, ("session", 8_usize)), "no more rows");
    assert!(has(cx, handle, "sidebar-toggle"));
    assert!(has(cx, handle, "pane-toggle"));

    // The newest saved session is being renamed: its title is a field.
    cx.update_window(handle.into(), |_, window, cx| {
        rig.shell.update(cx, |shell, cx| {
            shell.rename_session("s-sidebar", window, cx);
        });
    })
    .unwrap();
    render(cx, handle);
    assert!(has(cx, handle, ("session-rename", 3_usize)));
    assert!(!has(cx, handle, ("session-title", 3_usize)));
}

/// A saved row's menu open on Delete…, and the review pane's toggle with its
/// key. The board.
fn a_rows_menu_and_the_toggle_drawn(
    cx: &mut HeadlessAppContext,
    rig: &Rig,
    out: &Path,
    dark: bool,
) {
    let handle = rig.handle;
    // The pointer is on a saved row of the second workspace; its menu is open
    // on Delete…, below the fold of the first, which stays in sight.
    cx.update_window(handle.into(), |_, window, cx| {
        rig.shell
            .update(cx, |shell, cx| shell.open_menu_of("s-c1", window, cx));
    })
    .unwrap();
    render(cx, handle);
    press(cx, handle, "up");
    assert!(cx.update(|cx| rig.shell.read(cx).menus().is_open()));
    assert_eq!(
        cx.update(|cx| rig.shell.read(cx).menus().words()),
        [
            "Rename",
            "Pin",
            "Reveal folder",
            "Copy session id",
            "Archive",
            "Delete…"
        ]
    );
    // The review pane's toggle shows what it does and its key.
    cx.update_window(handle.into(), |_, window, cx| {
        window.hover("pane-toggle", cx);
    })
    .unwrap();
    for _ in 0..4 {
        cx.advance_clock(Duration::from_millis(250));
        cx.settle();
        render(cx, handle);
    }
    capture(cx, handle, out, &crate::golden::named("app-sidebar", dark));
}

/// The board of the workspace header: the first workspace folded to its
/// header (the closed folder, its branch), the second open with the pointer on
/// its header, its branch replaced by `…` and its menu open.
pub(crate) fn workspace_board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let (lulu, coco) = (crate::boards::repo(), folder("coco-mcp-inspector"));
    let rig = rig(&mut cx, 1440., 0, true, None, |window, cx| {
        vec![
            session(window, cx, &lulu, Some("s-md"), None),
            session(window, cx, &coco, Some("s-bridge"), None),
        ]
    });
    cx.update(|cx| {
        rig.shell.update(cx, |shell, _| {
            shell.set_saved(&lulu, design_rows(), Some("main".to_string()));
            shell.set_saved(
                &coco,
                saved(&[
                    ("s-bridge", "Refactor the bridge", "1h ago"),
                    ("s-c1", "What is this project about?", "24d ago"),
                ]),
                Some("bridge-rewrite".to_string()),
            );
            board_git(shell, &lulu, &coco);
        });
    });
    let handle = rig.handle;
    render(&mut cx, handle);
    // The first workspace is folded to its header, the closed folder before
    // its name; the second is open.
    // (Not by a click: the pointer would stay on its header, and the
    // header under the pointer shows `…` in its branch's place.)
    cx.update(|cx| {
        rig.shell
            .update(cx, |shell, cx| shell.toggle_collapse(0, cx));
    });
    render(&mut cx, handle);
    assert_eq!(folder_of(&mut cx, handle, 0), "collapsed");
    assert_eq!(folder_of(&mut cx, handle, 1), "open");
    cx.update_window(handle.into(), |_, window, cx| {
        window.hover(("group", 1_usize), cx);
    })
    .unwrap();
    render(&mut cx, handle);
    cx.update_window(handle.into(), |_, window, cx| {
        rig.shell
            .update(cx, |shell, cx| shell.open_group_menu(1, None, window, cx));
    })
    .unwrap();
    render(&mut cx, handle);
    assert!(has(&mut cx, handle, ("group-more", 1_usize)));
    assert!(!has(&mut cx, handle, ("branch", 1_usize)));
    assert!(
        has(&mut cx, handle, ("branch", 0_usize)),
        "the other keeps its"
    );
    capture(
        &mut cx,
        handle,
        out,
        &crate::golden::named("app-sidebar-workspace", dark),
    );
}

/// The board of a selection (`app.md` §11): the Sidebar board's window with two
/// open sessions selected (the one that ended and the one in front, the first
/// also in Needs you), the pointer on one of them and the selection's menu
/// open: Archive 2 sessions, Close 2 sessions, Delete 2 sessions….
pub(crate) fn selection_board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let rig = design_rig(&mut cx);
    let handle = rig.handle;
    assert_eq!(rig.row(&mut cx, 1).0, "Shell card says esc skip");
    assert_eq!(rig.row(&mut cx, 2).0, "Markdown in the app's own style");
    cmd_click(&mut cx, handle, ("session", 1_usize));
    cmd_click(&mut cx, handle, ("session", 2_usize));
    assert_eq!(selected_now(&mut cx, &rig), ["s-t2", "s-md"]);
    right_click(&mut cx, handle, ("session", 2_usize));
    assert_eq!(
        cx.update(|cx| rig.shell.read(cx).menus().words()),
        [
            "Archive 2 sessions",
            "Close 2 sessions",
            "Delete 2 sessions…"
        ]
    );
    capture(
        &mut cx,
        handle,
        out,
        &crate::golden::named("app-sidebar-selection", dark),
    );
}

/// The board of the strip: the session's title with its menu open, the
/// workspace's folder and branch, and the changes the tools made.
pub(crate) fn strip_board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let lulu = crate::boards::repo();
    let rig = rig(&mut cx, 1440., 0, true, None, |window, cx| {
        let session_view = session(window, cx, &lulu, Some("s-md"), None);
        session_view.update(cx, |session_view, cx| {
            session_view.set_changes(
                vec![
                    crate::boards::changed("clients/app/src/views/strip.rs", 120, 6),
                    crate::boards::changed("docs/design/app.md", 24, 9),
                    crate::boards::changed("clients/app/tests/screenshots/sidebar.rs", 40, 0),
                ],
                cx,
            );
        });
        vec![session_view]
    });
    cx.update(|cx| {
        rig.shell.update(cx, |shell, _| {
            shell.set_saved(&lulu, design_rows(), Some("main".to_string()));
            board_git(shell, &lulu, &folder("coco-mcp-inspector"));
        });
    });
    let handle = rig.handle;
    render(&mut cx, handle);
    click(&mut cx, handle, "strip-title");
    assert!(cx.update(|cx| rig.shell.read(cx).menus().is_open()));
    assert_eq!(
        label_of(&mut cx, handle, "strip-changes"),
        "3 files · +184 −15"
    );
    capture(
        &mut cx,
        handle,
        out,
        &crate::golden::named("app-strip", dark),
    );
}
