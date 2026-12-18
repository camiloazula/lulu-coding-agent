//! Selecting rows: by pointer and keyboard, ranges, and what archive, close and delete do.

use super::*;

// -- selecting sessions (`app.md` §7, §13) -----------------------------------

/// The saved sessions of [`memory`] by the title their row says.
const SELECTABLE: [(&str, &str); 5] = [
    ("Plan the sidebar rail", "w-1"),
    ("Count unread turns", "w-2"),
    ("Read the gitdir pointer", "w-3"),
    ("Refactor the bridge", "p-1"),
    ("Headless screenshot flows", "p-2"),
];

/// The id of the session whose row says `title`.
fn id_called(title: &str) -> Option<&'static str> {
    SELECTABLE
        .iter()
        .find(|(called, _)| *called == title)
        .map(|(_, id)| *id)
}

/// The numbers of the rows that say `wanted`, among the first `count` rows
/// drawn now.
fn rows_called(
    cx: &mut HeadlessAppContext,
    rig: &Rig,
    count: usize,
    wanted: &[&str],
) -> Vec<usize> {
    let drawn = titles(cx, rig, count);
    wanted
        .iter()
        .map(|title| {
            let at = drawn.iter().position(|row| row == title);
            assert!(at.is_some(), "no row says {title}: {drawn:?}");
            at.unwrap_or_default()
        })
        .collect()
}

/// `⌘`-click the rows that say `wanted`, one after the other.
fn select_rows(cx: &mut HeadlessAppContext, rig: &Rig, count: usize, wanted: &[&str]) {
    for at in rows_called(cx, rig, count, wanted) {
        cmd_click(cx, rig.handle, ("session", at));
    }
}

/// The ids of the saved sessions the first `count` rows say, in the order
/// drawn: what `⌘A` selects.
fn drawn_ids(cx: &mut HeadlessAppContext, rig: &Rig, count: usize) -> Vec<String> {
    titles(cx, rig, count)
        .iter()
        .filter_map(|title| id_called(title).map(str::to_string))
        .collect()
}

/// Selecting rows on real memory: `⌘`-click adds and takes off, `⇧`-click
/// selects from the row last clicked over the rows as drawn, a plain click and
/// `esc` clear, `⌘A` selects every row and `⇧↓` extends from the row the
/// keyboard is on; a session not saved yet cannot be selected; and the menu on
/// a selected row is the selection's, on a row that is not it is the row's own.
pub(crate) fn selecting_rows_with_the_pointer_and_the_keyboard(mut cx: HeadlessAppContext) {
    let memory = memory();
    let (worktree, repository) = (memory.worktree.clone(), memory.repository.clone());
    // The two open sessions, and a third that has said nothing: not saved.
    let rig = rig_with_env(&mut cx, &memory, |window, cx| {
        vec![
            session(window, cx, &worktree, Some("w-3"), None),
            session(window, cx, &repository, Some("p-2"), None),
            session(window, cx, &worktree, None, None),
        ]
    });
    let handle = rig.handle;
    wait_for(&mut cx, handle, "the lists", |cx| {
        cx.update(|cx| {
            let shell = rig.shell.read(cx);
            shell.lists().groups()[0].saved.len() == 3 && shell.lists().groups()[1].saved.len() >= 2
        })
    });
    let rows = 6;
    assert_eq!(selected_now(&mut cx, &rig), Vec::<String>::new());
    let unsaved = titles(&mut cx, &rig, rows)
        .iter()
        .position(|title| id_called(title).is_none())
        .expect("the session that has said nothing has a row");

    the_pointer_selects(&mut cx, &rig, rows, unsaved);
    a_click_then_a_shift_click(&mut cx, &rig, rows);
    the_keyboard_selects(&mut cx, &rig, rows);
    the_selection_goes_with_the_view(&mut cx, &rig, rows);
}

/// `⌘`-click selects rows and takes them off, and the menu on a selected row
/// is the selection's; a session not saved yet cannot be selected.
fn the_pointer_selects(cx: &mut HeadlessAppContext, rig: &Rig, rows: usize, unsaved: usize) {
    let handle = rig.handle;
    // `⌘`-click selects two rows, in the order they were clicked, and the
    // menu on either is the selection's: neither is open, so no Close.
    select_rows(
        cx,
        rig,
        rows,
        &["Plan the sidebar rail", "Count unread turns"],
    );
    assert_eq!(selected_now(cx, rig), ["w-1", "w-2"]);
    let rail = rows_called(cx, rig, rows, &["Plan the sidebar rail"])[0];
    right_click(cx, handle, ("session", rail));
    assert_eq!(
        cx.update(|cx| rig.shell.read(cx).menus().words()),
        ["Archive 2 sessions", "Delete 2 sessions…"]
    );
    press(cx, handle, "escape");
    assert_eq!(
        selected_now(cx, rig),
        ["w-1", "w-2"],
        "esc closed the menu only"
    );

    // A right click on a row that is not selected opens its own menu and
    // leaves the selection alone.
    let bridge = rows_called(cx, rig, rows, &["Refactor the bridge"])[0];
    right_click(cx, handle, ("session", bridge));
    assert_eq!(
        cx.update(|cx| rig.shell.read(cx).menus().words())
            .first()
            .map(String::as_str),
        Some("Rename")
    );
    assert_eq!(selected_now(cx, rig), ["w-1", "w-2"]);
    press(cx, handle, "escape");

    // `⌘`-click on a selected row takes it off; one row alone has its own
    // menu; a session not saved yet cannot be selected.
    select_rows(cx, rig, rows, &["Count unread turns"]);
    assert_eq!(selected_now(cx, rig), ["w-1"]);
    cmd_click(cx, handle, ("session", unsaved));
    assert_eq!(
        selected_now(cx, rig),
        ["w-1"],
        "nothing was saved to select"
    );
    right_click(cx, handle, ("session", rail));
    assert_eq!(
        cx.update(|cx| rig.shell.read(cx).menus().words())
            .first()
            .map(String::as_str),
        Some("Rename"),
        "one row is no selection"
    );
    press(cx, handle, "escape");
}

/// A plain click opens the session and clears the selection; `⇧`-click
/// selects from it down to the row clicked, as drawn.
fn a_click_then_a_shift_click(cx: &mut HeadlessAppContext, rig: &Rig, rows: usize) {
    let handle = rig.handle;
    // A plain click opens the session as it does and clears the selection;
    // it is where `⇧`-click selects from: every saved row down to the one
    // clicked, as drawn, the session not saved skipped.
    let flows = rows_called(cx, rig, rows, &["Headless screenshot flows"])[0];
    click(cx, handle, ("session", flows));
    assert_eq!(selected_now(cx, rig), Vec::<String>::new());
    let gitdir = rows_called(cx, rig, rows, &["Read the gitdir pointer"])[0];
    shift_click(cx, handle, ("session", gitdir));
    let drawn = titles(cx, rig, rows);
    let (low, high) = (flows.min(gitdir), flows.max(gitdir));
    let range: Vec<String> = drawn[low..=high]
        .iter()
        .filter_map(|title| id_called(title))
        .map(str::to_string)
        .collect();
    assert!(range.len() >= 2, "{drawn:?}");
    assert_eq!(
        selected_now(cx, rig),
        range,
        "the rows from one to the other, as drawn: {drawn:?}"
    );
    click(cx, handle, ("session", flows));
    assert_eq!(selected_now(cx, rig), Vec::<String>::new());
}

/// `⌘A` selects every saved row, `esc` clears them, and `⇧↓` takes the row
/// the keyboard is on and the next.
fn the_keyboard_selects(cx: &mut HeadlessAppContext, rig: &Rig, rows: usize) {
    let handle = rig.handle;
    // The keyboard: `⌘A` on a row selects every saved row, `esc` clears them
    // and the next one goes back to the composer.
    let first = titles(cx, rig, rows)
        .iter()
        .position(|title| id_called(title).is_some())
        .unwrap();
    tab_to_row(cx, handle, first);
    press(cx, handle, "cmd-a");
    assert_eq!(selected_now(cx, rig), drawn_ids(cx, rig, rows));
    assert_eq!(selected_now(cx, rig).len(), 5, "the unsaved one is not");
    press(cx, handle, "escape");
    assert_eq!(selected_now(cx, rig), Vec::<String>::new());

    // `⇧↓` puts the row the keyboard is on in the selection first, then moves
    // and takes the next row too.
    press(cx, handle, "shift-down");
    let order = drawn_ids(cx, rig, rows);
    assert_eq!(selected_now(cx, rig), order[..2]);
    press(cx, handle, "shift-down");
    assert_eq!(selected_now(cx, rig), order[..3]);
    press(cx, handle, "escape");
    assert_eq!(selected_now(cx, rig), Vec::<String>::new());
}

/// The selection goes with the view and with a search.
fn the_selection_goes_with_the_view(cx: &mut HeadlessAppContext, rig: &Rig, rows: usize) {
    let handle = rig.handle;
    // The selection goes with the view and with a search.
    select_rows(
        cx,
        rig,
        rows,
        &["Plan the sidebar rail", "Count unread turns"],
    );
    cx.update_window(handle.into(), |_, window, cx| {
        rig.shell.update(cx, |shell, cx| {
            shell.show_view(lulu_app::directory::SidebarList::Time, window, cx);
        });
    })
    .unwrap();
    render(cx, handle);
    assert_eq!(selected_now(cx, rig), Vec::<String>::new(), "another view");
    cx.update_window(handle.into(), |_, window, cx| {
        rig.shell.update(cx, |shell, cx| {
            shell.show_view(lulu_app::directory::SidebarList::Workspaces, window, cx);
        });
    })
    .unwrap();
    render(cx, handle);
    select_rows(
        cx,
        rig,
        rows,
        &["Plan the sidebar rail", "Count unread turns"],
    );
    assert_eq!(selected_now(cx, rig).len(), 2);
    cx.update_window(handle.into(), |_, window, cx| {
        rig.shell.update(cx, |shell, cx| {
            shell.set_query("rail".to_string(), window, cx);
        });
    })
    .unwrap();
    render(cx, handle);
    assert_eq!(selected_now(cx, rig), Vec::<String>::new(), "a search");
}

/// Needs you's mirror and the row in its workspace are one session: selected
/// by id, so either takes it in and out, and the menu on a mirror is the
/// selection's.
pub(crate) fn a_mirrored_row_is_selected_with_its_session(mut cx: HeadlessAppContext) {
    let rig = states(&mut cx, 1440.);
    let handle = rig.handle;
    render(&mut cx, handle);
    // Needs you's first two rows: both sessions are open.
    cmd_click(&mut cx, handle, ("needs-session", 0_usize));
    let first = selected_now(&mut cx, &rig);
    assert_eq!(first.len(), 1);
    // The same session's row in its workspace takes it off again.
    let title = rig.needs_row(&mut cx, 0).0;
    let drawn: Vec<String> = titles(&mut cx, &rig, 8);
    let own = drawn.iter().position(|row| *row == title).unwrap();
    cmd_click(&mut cx, handle, ("session", own));
    assert_eq!(selected_now(&mut cx, &rig), Vec::<String>::new());
    cmd_click(&mut cx, handle, ("session", own));
    assert_eq!(selected_now(&mut cx, &rig), first, "by id, from either row");
    cmd_click(&mut cx, handle, ("needs-session", 1_usize));
    assert_eq!(selected_now(&mut cx, &rig).len(), 2);
    right_click(&mut cx, handle, ("needs-session", 1_usize));
    assert_eq!(
        cx.update(|cx| rig.shell.read(cx).menus().words()),
        [
            "Archive 2 sessions",
            "Close 2 sessions",
            "Delete 2 sessions…"
        ],
        "both are open: Close is offered, by the number of open ones"
    );
}

/// A session that waits is two rows, in Needs you and in its workspace, and a
/// range counts each as a place of its own: a `⇧`-click and `⇧↓` from the row
/// in the workspace run over the workspace's rows, not over Needs you's, and
/// the keyboard lands on the workspace's row. A range replaces the one before
/// it, the rows toggled with `⌘` stay, `⇧↑` after `⇧↓` shrinks it, and on a
/// session not saved yet the keyboard moves on without selecting it.
pub(crate) fn ranges_run_over_the_rows_as_drawn_and_replace_each_other(mut cx: HeadlessAppContext) {
    let rig = states(&mut cx, 1440.);
    let handle = rig.handle;
    render(&mut cx, handle);
    // The workspaces' rows, as the rail's board lists them: the empty session
    // that is not saved, then `s-run`, `s-1`, `s-2`, and the coco workspace's
    // `s-bridge` (waiting, so in Needs you too) and `s-3`.
    let rows: Vec<String> = (0..6).map(|at| rig.row(&mut cx, at).0).collect();
    assert_eq!(rows[4], "Refactor the bridge", "{rows:?}");

    // A plain click, then `⇧`-click on the waiting session's row in its
    // workspace: the rows between them in the workspace, `s-1` and `s-2`
    // among them, and nothing of what Needs you lists after it.
    click(&mut cx, handle, ("session", 1_usize));
    shift_click(&mut cx, handle, ("session", 4_usize));
    assert_eq!(
        selected_now(&mut cx, &rig),
        ["s-run", "s-1", "s-2", "s-bridge"]
    );

    // A range replaces the one before it.
    shift_click(&mut cx, handle, ("session", 2_usize));
    assert_eq!(selected_now(&mut cx, &rig), ["s-run", "s-1"]);

    // The rows toggled with `⌘` stay when the range moves.
    click(&mut cx, handle, ("session", 1_usize));
    cmd_click(&mut cx, handle, ("session", 5_usize));
    shift_click(&mut cx, handle, ("session", 1_usize));
    assert_eq!(
        selected_now(&mut cx, &rig),
        ["s-3", "s-run", "s-1", "s-2", "s-bridge"],
        "from the row toggled to the one clicked"
    );
    shift_click(&mut cx, handle, ("session", 3_usize));
    assert_eq!(
        selected_now(&mut cx, &rig),
        ["s-3", "s-2", "s-bridge"],
        "the range is the toggled row's to this one"
    );
    click(&mut cx, handle, ("session", 1_usize));
    assert_eq!(selected_now(&mut cx, &rig), Vec::<String>::new());

    // `⇧↓` from the waiting session's row in its workspace goes to the next
    // row of that workspace, not to Needs you's.
    cx.update(|cx| {
        rig.shell
            .update(cx, |shell, cx| shell.focus_session_row("s-bridge", cx));
    });
    render(&mut cx, handle);
    press(&mut cx, handle, "shift-down");
    assert_eq!(selected_now(&mut cx, &rig), ["s-bridge", "s-3"]);
    let focused = |cx: &mut HeadlessAppContext, key: &str| {
        cx.update_window(handle.into(), |_, window, cx| {
            rig.shell.read(cx).row_is_focused(key, window)
        })
        .unwrap()
    };
    assert!(
        focused(&mut cx, "s-3"),
        "the workspace's row, not Needs you's"
    );
    // `⇧↑` takes it back.
    press(&mut cx, handle, "shift-up");
    assert_eq!(selected_now(&mut cx, &rig), ["s-bridge"], "it shrinks");
    assert!(focused(&mut cx, "s-bridge"));
    press(&mut cx, handle, "escape");
    assert_eq!(selected_now(&mut cx, &rig), Vec::<String>::new());

    // On a session not saved yet nothing is selected, and the keyboard goes on
    // to the next row that can be.
    cx.update(|cx| {
        rig.shell
            .update(cx, |shell, cx| shell.focus_session_row("open-0", cx));
    });
    render(&mut cx, handle);
    assert!(focused(&mut cx, "open-0"));
    press(&mut cx, handle, "shift-down");
    assert_eq!(selected_now(&mut cx, &rig), Vec::<String>::new());
    assert!(focused(&mut cx, "s-run"), "it moved on");
}

/// The words of the menu of the row at `at` of the column, opened with a
/// right click.
fn menu_of_row(cx: &mut HeadlessAppContext, rig: &Rig, at: usize) -> Vec<String> {
    right_click(cx, rig.handle, ("session", at));
    cx.update(|cx| rig.shell.read(cx).menus().words())
}

/// Archive N on real memory: it asks nothing, the rows leave at once, the
/// sessions are marked on disk, an open one closes (the window lands on an
/// empty session of its workspace) and a session in use stays and is counted.
pub(crate) fn archiving_the_selection_leaves_a_session_in_use(mut cx: HeadlessAppContext) {
    let memory = memory();
    let rig = real_rig_at(&mut cx, &memory, 1440.);
    let handle = rig.handle;
    // The repository's open session runs: it stays.
    rig.begin(&mut cx, 1, "keep running");
    select_rows(
        &mut cx,
        &rig,
        5,
        &[
            "Plan the sidebar rail",
            "Read the gitdir pointer",
            "Headless screenshot flows",
        ],
    );
    assert_eq!(selected_now(&mut cx, &rig), ["w-1", "w-3", "p-2"]);
    let first = rows_called(&mut cx, &rig, 5, &["Plan the sidebar rail"])[0];
    assert_eq!(
        menu_of_row(&mut cx, &rig, first),
        [
            "Archive 3 sessions",
            "Close 2 sessions",
            "Delete 3 sessions…"
        ]
    );
    click(&mut cx, handle, ("menu-item", 0_usize));
    assert_eq!(asked(&mut cx, &rig), None, "Archive asks nothing");
    assert_eq!(selected_now(&mut cx, &rig), Vec::<String>::new());
    // Gone from the column at once; the one that runs stays in it.
    let drawn = titles(&mut cx, &rig, 5);
    assert!(
        !drawn
            .iter()
            .any(|title| title == "Plan the sidebar rail" || title == "Read the gitdir pointer"),
        "{drawn:?}"
    );
    assert!(drawn
        .iter()
        .any(|title| title == "Headless screenshot flows"));
    for id in ["w-1", "w-3"] {
        wait_for(&mut cx, handle, "the marks", |_| {
            stored_archived(&memory, id) == Some(true)
        });
    }
    assert_eq!(stored_archived(&memory, "p-2"), Some(false), "it runs");
    wait_for(&mut cx, handle, "the words", |cx| {
        let said = shown_notices(cx, &rig);
        said.contains(&"Archived 2 sessions".to_string())
            && said.contains(&"1 session in use stays.".to_string())
    });
    // The session in front went: the window lands on an empty session of the
    // workspace, and the one that runs is still open.
    wait_for(&mut cx, handle, "an empty session of the workspace", |cx| {
        cx.update(|cx| {
            let shell = rig.shell.read(cx);
            let Some(front) = shell.sessions().front() else {
                return false;
            };
            shell.sessions().count() == 2
                && front.read(cx).current.is_none()
                && shell
                    .front_group()
                    .is_some_and(|group| group.name == "lulu-sidebar-wt")
        })
    });
    // A session in use and one that is idle: the idle one goes.
    select_rows(
        &mut cx,
        &rig,
        4,
        &["Headless screenshot flows", "Refactor the bridge"],
    );
    let flows = rows_called(&mut cx, &rig, 4, &["Headless screenshot flows"])[0];
    assert_eq!(
        menu_of_row(&mut cx, &rig, flows),
        [
            "Archive 2 sessions",
            "Close 1 session",
            "Delete 2 sessions…"
        ]
    );
    click(&mut cx, handle, ("menu-item", 0_usize));
    wait_for(&mut cx, handle, "the mark", |_| {
        stored_archived(&memory, "p-1") == Some(true)
    });
    assert_eq!(stored_archived(&memory, "p-2"), Some(false));
}

/// Close N: the open sessions that are idle close without asking, one in use
/// stays and is counted, and a session that is not open is left as it is.
pub(crate) fn closing_the_selection_leaves_a_session_in_use(mut cx: HeadlessAppContext) {
    let memory = memory();
    let rig = real_rig_at(&mut cx, &memory, 1440.);
    let handle = rig.handle;
    rig.begin(&mut cx, 1, "keep running");
    select_rows(
        &mut cx,
        &rig,
        5,
        &[
            "Read the gitdir pointer",
            "Headless screenshot flows",
            "Plan the sidebar rail",
        ],
    );
    let first = rows_called(&mut cx, &rig, 5, &["Read the gitdir pointer"])[0];
    assert_eq!(
        menu_of_row(&mut cx, &rig, first),
        [
            "Archive 3 sessions",
            "Close 2 sessions",
            "Delete 3 sessions…"
        ]
    );
    click(&mut cx, handle, ("menu-item", 1_usize));
    assert_eq!(asked(&mut cx, &rig), None, "Close asks nothing");
    assert_eq!(selected_now(&mut cx, &rig), Vec::<String>::new());
    wait_for(&mut cx, handle, "the words", |cx| {
        shown_notices(cx, &rig).contains(&"Closed 1 session; 1 session in use stays.".to_string())
    });
    assert_eq!(cx.update(|cx| rig.shell.read(cx).sessions().count()), 1);
    // Closing leaves them saved and listed.
    for id in ["w-1", "w-3", "p-2"] {
        assert_eq!(stored_archived(&memory, id), Some(false), "{id}");
    }
    assert_eq!(titles(&mut cx, &rig, 5).len(), 5);
    assert!(titles(&mut cx, &rig, 5)
        .iter()
        .any(|title| title == "Read the gitdir pointer"));
}

/// Delete N…: one ask on the Close ask's card, the title counting them and
/// the body naming the first three and the rest; `esc` keeps, and so do `⏎` and
/// the close keys; `⌘⌫` on a selected row asks the same; the button deletes each
/// as one is deleted (an open one closes first), a session in use is counted
/// in the ask and left out.
pub(crate) fn deleting_the_selection_asks_once(mut cx: HeadlessAppContext) {
    let memory = memory();
    let rig = real_rig_at(&mut cx, &memory, 1440.);
    let handle = rig.handle;
    select_rows(
        &mut cx,
        &rig,
        5,
        &[
            "Plan the sidebar rail",
            "Count unread turns",
            "Refactor the bridge",
            "Read the gitdir pointer",
        ],
    );
    let first = rows_called(&mut cx, &rig, 5, &["Plan the sidebar rail"])[0];
    let words = menu_of_row(&mut cx, &rig, first);
    assert_eq!(
        words,
        [
            "Archive 4 sessions",
            "Close 1 session",
            "Delete 4 sessions…"
        ]
    );
    click(&mut cx, handle, ("menu-item", words.len() - 1));
    assert_eq!(
        asked(&mut cx, &rig),
        Some((
            "Delete 4 sessions?".to_string(),
            "Plan the sidebar rail, Count unread turns, Refactor the bridge and 1 more".to_string()
        ))
    );
    assert_eq!(label_of(&mut cx, handle, "close-ask-yes"), "Delete");
    assert_eq!(label_of(&mut cx, handle, "close-ask-no"), "Keep");
    assert_eq!(selected_now(&mut cx, &rig), Vec::<String>::new());
    // `⏎`, `esc` and the close keys keep everything.
    press(&mut cx, handle, "escape");
    assert_eq!(asked(&mut cx, &rig), None);

    // `⌘⌫` on a selected row asks the same, about the selection.
    select_rows(
        &mut cx,
        &rig,
        5,
        &["Count unread turns", "Plan the sidebar rail"],
    );
    let plan = rows_called(&mut cx, &rig, 5, &["Plan the sidebar rail"])[0];
    tab_to_row(&mut cx, handle, plan);
    press(&mut cx, handle, "cmd-backspace");
    assert_eq!(
        asked(&mut cx, &rig),
        Some((
            "Delete 2 sessions?".to_string(),
            "Count unread turns, Plan the sidebar rail".to_string()
        ))
    );
    press(&mut cx, handle, "cmd-w");
    assert_eq!(asked(&mut cx, &rig), None, "⌘W keeps them");
    for id in ["w-1", "w-2", "w-3", "p-1", "p-2"] {
        assert_eq!(stored_archived(&memory, id), Some(false), "{id} is kept");
    }

    // A session in use is counted in the ask and left out; an open one that
    // is idle goes, and the window lands on an empty session of its workspace.
    rig.begin(&mut cx, 1, "keep running");
    select_rows(
        &mut cx,
        &rig,
        5,
        &[
            "Plan the sidebar rail",
            "Read the gitdir pointer",
            "Headless screenshot flows",
        ],
    );
    let plan = rows_called(&mut cx, &rig, 5, &["Plan the sidebar rail"])[0];
    right_click(&mut cx, handle, ("session", plan));
    click(&mut cx, handle, ("menu-item", 2_usize));
    assert_eq!(
        asked(&mut cx, &rig),
        Some((
            "Delete 2 sessions?".to_string(),
            "Plan the sidebar rail, Read the gitdir pointer. 1 session in use stays.".to_string()
        ))
    );
    click(&mut cx, handle, "close-ask-yes");
    assert_eq!(asked(&mut cx, &rig), None);
    for id in ["w-1", "w-3"] {
        wait_for(&mut cx, handle, "the deletions", |_| {
            stored_archived(&memory, id).is_none()
        });
    }
    assert_eq!(stored_archived(&memory, "p-2"), Some(false), "it runs");
    assert_eq!(stored_archived(&memory, "w-2"), Some(false), "not selected");
    wait_for(&mut cx, handle, "the words", |cx| {
        shown_notices(cx, &rig).contains(&"Deleted 2 sessions".to_string())
    });
    wait_for(&mut cx, handle, "an empty session of the workspace", |cx| {
        cx.update(|cx| {
            let shell = rig.shell.read(cx);
            shell
                .sessions()
                .front()
                .is_some_and(|front| front.read(cx).current.is_none())
                && shell
                    .front_group()
                    .is_some_and(|group| group.name == "lulu-sidebar-wt")
        })
    });
    wait_for(&mut cx, handle, "the lists", |cx| {
        cx.update(|cx| rig.shell.read(cx).lists().groups()[0].saved.len() == 1)
    });
}
