//! The archived view: restoring from it, a search that finds there, selecting in it.

use super::*;

/// Put `id` away through the SDK, as the TUI's `/archive` does, and read the
/// lists again.
fn archive_through_the_sdk(
    cx: &mut HeadlessAppContext,
    rig: &Rig,
    memory: &Memory,
    id: &'static str,
) {
    let store = Arc::clone(&memory.env.memory);
    let said = memory
        .env
        .bridge
        .block_on_for(Duration::from_secs(10), async move {
            agent::sessions::archive(store.as_ref(), id, false).await
        })
        .unwrap();
    assert!(
        matches!(said, agent::sessions::SessionChange::Archived(_)),
        "{said:?}"
    );
    cx.update(|cx| rig.shell.update(cx, Shell::refresh_groups));
}

/// The Archived view on real memory: reached from the view menu, rows with
/// their time and workspace, Restore from the menu and the button, Delete…
/// asking as it does in the column, `esc` from a row and the way back going
/// back, and a floating sidebar opening on the view.
pub(crate) fn restoring_from_the_archived_view(mut cx: HeadlessAppContext) {
    let memory = memory();
    let rig = real_rig_at(&mut cx, &memory, 1440.);
    let handle = rig.handle;
    archive_through_the_sdk(&mut cx, &rig, &memory, "w-1");
    archive_through_the_sdk(&mut cx, &rig, &memory, "w-2");
    wait_for(&mut cx, handle, "the lists", |cx| {
        cx.update(|cx| {
            let group = &rig.shell.read(cx).lists().groups()[0];
            group.saved.len() == 1
        })
    });
    // Out of the column, in no row of it.
    assert!(!titles(&mut cx, &rig, 3)
        .iter()
        .any(|title| title == "Count unread turns" || title == "Plan the sidebar rail"));

    the_view_lists_what_is_put_away(&mut cx, &rig);
    restoring_from_a_menu(&mut cx, &rig, &memory);
    deleting_and_the_keyboard(&mut cx, &rig, &memory);
    reaching_the_view(&mut cx, &rig, &memory);
    opening_restores(&mut cx, &rig, &memory);
}

/// The view menu opens Archived, which reads its sessions as it opens: each
/// row with its title and its workspace.
fn the_view_lists_what_is_put_away(cx: &mut HeadlessAppContext, rig: &Rig) {
    let handle = rig.handle;
    click(cx, handle, "view-menu");
    click(cx, handle, ("menu-item", 2_usize));
    assert!(has(cx, handle, "archived-back"));
    // The archived sessions are read when the view opens, not before.
    wait_for(cx, handle, "the archived lists", |cx| {
        cx.update(|cx| rig.shell.read(cx).lists().groups()[0].archived.len() == 2)
    });
    let rows: Vec<(String, String)> = (0..2_usize)
        .map(|at| {
            (
                label_of(cx, handle, ("archived-session", at)),
                value_of(cx, handle, ("archived-session", at)),
            )
        })
        .collect();
    let titles_here: Vec<_> = rows.iter().map(|(title, _)| title.as_str()).collect();
    assert_eq!(titles_here, ["Count unread turns", "Plan the sidebar rail"]);
    for at in 0..2_usize {
        assert_eq!(
            label_of(cx, handle, ("archived-workspace", at)),
            "lulu-sidebar-wt",
            "each row names its workspace"
        );
    }
}

/// Restore from the row's menu and from its `…`: the session is back in its
/// workspace's list and gone from Archived.
fn restoring_from_a_menu(cx: &mut HeadlessAppContext, rig: &Rig, memory: &Memory) {
    let handle = rig.handle;
    // Restore from the menu: back in its workspace's list, with the SDK's
    // words, and gone from Archived.
    right_click(cx, handle, ("archived-session", 1_usize));
    click(cx, handle, ("menu-item", 0_usize));
    wait_for(cx, handle, "the mark to go", |_| {
        stored_archived(memory, "w-1") == Some(false)
    });
    wait_for(cx, handle, "the lists", |cx| {
        cx.update(|cx| {
            let group = &rig.shell.read(cx).lists().groups()[0];
            group.saved.len() == 2 && group.archived.len() == 1
        })
    });
    assert_eq!(
        notices_of(cx, rig, 0).last().map(String::as_str),
        Some("Restored Plan the sidebar rail")
    );
    assert!(!has(cx, handle, ("archived-session", 1_usize)));

    // The `…` alone replaces the meta under the pointer (no Restore button;
    // Restore is the menu's first item): another workspace's archived
    // session, put away through the SDK.
    archive_through_the_sdk(cx, rig, memory, "p-1");
    wait_for(cx, handle, "the second archived row", |cx| {
        cx.update(|cx| rig.shell.read(cx).lists().groups()[1].archived.len() == 1)
    });
    assert_eq!(
        label_of(cx, handle, ("archived-session", 1_usize)),
        "Refactor the bridge"
    );
    assert_eq!(
        label_of(cx, handle, ("archived-workspace", 1_usize)),
        "coco-sidebar-repo"
    );
    cx.update_window(handle.into(), |_, window, cx| {
        window.hover(("archived-session", 1_usize), cx);
    })
    .unwrap();
    render(cx, handle);
    assert!(has(cx, handle, ("archived-more", 1_usize)));
    assert!(!has(cx, handle, ("archived-restore", 1_usize)));
    click(cx, handle, ("archived-more", 1_usize));
    assert_eq!(
        cx.update(|cx| rig.shell.read(cx).menus().words())[0],
        "Restore"
    );
    click(cx, handle, ("menu-item", 0_usize));
    wait_for(cx, handle, "the mark to go", |_| {
        stored_archived(memory, "p-1") == Some(false)
    });
    wait_for(cx, handle, "the row to go", |cx| {
        cx.update(|cx| rig.shell.read(cx).lists().groups()[1].archived.is_empty())
    });
    assert!(!has(cx, handle, ("archived-session", 1_usize)));
}

/// Delete… asks as it does in the column; the view button and the rows are
/// stops of the keyboard, and `esc` on a row goes back to the sessions.
fn deleting_and_the_keyboard(cx: &mut HeadlessAppContext, rig: &Rig, memory: &Memory) {
    let handle = rig.handle;
    // Delete… asks as it does in the column, and `esc` keeps.
    right_click(cx, handle, ("archived-session", 0_usize));
    click(cx, handle, ("menu-item", 3_usize));
    assert_eq!(
        asked(cx, rig).map(|(title, _)| title),
        Some("Delete session w-2?".to_string())
    );
    press(cx, handle, "escape");
    assert_eq!(stored_archived(memory, "w-2"), Some(true));

    // The view button is a stop of the keyboard: `⇥` from the search field
    // lands on it and `⏎` opens its menu.
    press(cx, handle, "cmd-shift-f");
    press(cx, handle, "tab");
    press(cx, handle, "enter");
    assert_eq!(
        cx.update(|cx| rig.shell.read(cx).menus().words()),
        ["By project", "By time", "Archived"]
    );
    press(cx, handle, "escape");
    assert!(!cx.update(|cx| rig.shell.read(cx).menus().is_open()));

    // The keyboard: `⇥` from the search field lands on the view button, `↓` on
    // the way back, `↓` again on the first row, and `esc` there goes back to
    // the sessions.
    press(cx, handle, "cmd-shift-f");
    press(cx, handle, "tab");
    press(cx, handle, "down");
    press(cx, handle, "down");
    press(cx, handle, "escape");
    assert_eq!(
        cx.update(|cx| rig.shell.read(cx).lists().view()),
        lulu_app::directory::SidebarList::Workspaces
    );
    assert!(has(cx, handle, ("session", 0_usize)));
    assert!(!has(cx, handle, "archived-back"));
    assert!(titles(cx, rig, 4)
        .iter()
        .any(|title| title == "Plan the sidebar rail"));
}

/// The way back is a row; the view menu, the palette's Settings group and a
/// floating sidebar reach the view.
fn reaching_the_view(cx: &mut HeadlessAppContext, rig: &Rig, memory: &Memory) {
    let handle = rig.handle;
    // The way back is a row as well; the view menu and the palette's Settings
    // group reach the view too.
    click(cx, handle, "view-menu");
    click(cx, handle, ("menu-item", 2_usize));
    click(cx, handle, "archived-back");
    assert_eq!(
        cx.update(|cx| rig.shell.read(cx).lists().view()),
        lulu_app::directory::SidebarList::Workspaces
    );
    cx.update_window(handle.into(), |_, window, cx| {
        rig.shell.update(cx, |shell, cx| {
            shell.run(
                lulu_app::keymap::Act::View(lulu_app::directory::SidebarList::Archived),
                window,
                cx,
            );
        });
    })
    .unwrap();
    render(cx, handle);
    assert!(has(cx, handle, "archived-back"));

    // A view chosen where the sidebar floats opens it, on that view.
    let narrow = open_real_rig(cx, memory, 900.);
    cx.update_window(narrow.handle.into(), |_, window, cx| {
        narrow.shell.update(cx, |shell, cx| {
            shell.run(
                lulu_app::keymap::Act::View(lulu_app::directory::SidebarList::Archived),
                window,
                cx,
            );
        });
    })
    .unwrap();
    wait_for(cx, narrow.handle, "the archived list", |cx| {
        cx.update(|cx| narrow.shell.read(cx).lists().groups()[0].archived.len() == 1)
    });
    assert!(cx.update(|cx| narrow.shell.read(cx).dock().float_open()));
    assert!(has(cx, narrow.handle, "archived-back"));
}

/// A click on a row opens the session, which restores it.
fn opening_restores(cx: &mut HeadlessAppContext, rig: &Rig, memory: &Memory) {
    let handle = rig.handle;
    wait_for(cx, handle, "the archived list", |cx| {
        cx.update(|cx| rig.shell.read(cx).lists().groups()[0].archived.len() == 1)
    });
    // A click on a row opens the session, which restores it (the agent's
    // `LoadSession` says so) and returns the column to the workspaces.
    click(cx, handle, ("archived-session", 0_usize));
    assert_eq!(
        cx.update(|cx| rig.shell.read(cx).lists().view()),
        lulu_app::directory::SidebarList::Workspaces,
        "the column lists the workspaces again"
    );
    wait_for(cx, handle, "the mark to go", |_| {
        stored_archived(memory, "w-2") == Some(false)
    });
    wait_for(cx, handle, "the session to open, restored", |cx| {
        cx.update(|cx| {
            rig.shell.read(cx).sessions().front().is_some_and(|front| {
                let front = front.read(cx);
                front.current.as_deref() == Some("w-2")
                    && front
                        .saying(cx)
                        .is_some_and(|said| said == "Restored Count unread turns")
            })
        })
    });
    wait_for(cx, handle, "its row in the list", |cx| {
        cx.update(|cx| {
            rig.shell.read(cx).lists().groups()[0]
                .saved
                .iter()
                .any(|row| row.id == "w-2")
        })
    });
}

/// Search finds an archived session by its title and by its transcript, marks
/// the result `archived` in its meta, and opening it restores it: the agent's
/// `LoadSession` takes the mark off and the window says so.
pub(crate) fn search_finds_an_archived_session_and_opening_it_restores_it(
    mut cx: HeadlessAppContext,
) {
    let memory = memory();
    let rig = real_rig_at(&mut cx, &memory, 1440.);
    let handle = rig.handle;
    archive_through_the_sdk(&mut cx, &rig, &memory, "w-1");
    archive_through_the_sdk(&mut cx, &rig, &memory, "w-2");
    wait_for(&mut cx, handle, "the lists", |cx| {
        cx.update(|cx| rig.shell.read(cx).lists().groups()[0].saved.len() == 1)
    });
    let found = |cx: &mut HeadlessAppContext, query: &str| {
        press(cx, handle, "cmd-shift-f");
        click(cx, handle, "search");
        cx.update_window(handle.into(), |_, window, cx| window.input(query, cx))
            .unwrap();
        cx.advance_clock(Duration::from_millis(300));
        wait_for(cx, handle, "the search to find it", |cx| {
            cx.advance_clock(Duration::from_millis(50));
            has(cx, handle, ("result", 0_usize))
        });
    };

    // By title: marked, and so is the one a transcript holds.
    found(&mut cx, "sidebar rail");
    assert_eq!(
        label_of(&mut cx, handle, ("result-meta", 0_usize))
            .split(" · ")
            .last(),
        Some("archived")
    );
    assert!(label_of(&mut cx, handle, ("result-meta", 0_usize)).starts_with("lulu-sidebar-wt · "));
    // A session that is not archived is not marked.
    cx.update_window(handle.into(), |_, window, cx| {
        rig.shell
            .update(cx, |shell, cx| shell.clear_search(window, cx));
    })
    .unwrap();
    found(&mut cx, "bridge");
    let mut metas: Vec<String> = Vec::new();
    for at in 0..4_usize {
        if has(&mut cx, handle, ("result-meta", at)) {
            metas.push(label_of(&mut cx, handle, ("result-meta", at)));
        }
    }
    assert!(!metas.is_empty());
    assert!(
        metas.iter().any(|meta| !meta.ends_with("archived")),
        "{metas:?}"
    );

    // The transcript of the archived "Count unread turns" holds `unread`.
    cx.update_window(handle.into(), |_, window, cx| {
        rig.shell
            .update(cx, |shell, cx| shell.clear_search(window, cx));
    })
    .unwrap();
    found(&mut cx, "state is done");
    assert!(has(&mut cx, handle, ("quote", 0_usize)), "a transcript hit");
    assert!(label_of(&mut cx, handle, ("result-meta", 0_usize)).ends_with("· archived"));

    // Opening it restores it: the mark is off, the window says so, the
    // session is open in front and listed again.
    click(&mut cx, handle, ("result", 0_usize));
    wait_for(&mut cx, handle, "the mark to go", |_| {
        stored_archived(&memory, "w-2") == Some(false)
    });
    wait_for(&mut cx, handle, "the session to open", |cx| {
        cx.update(|cx| {
            let shell = rig.shell.read(cx);
            shell
                .sessions()
                .front()
                .is_some_and(|front| front.read(cx).current.as_deref() == Some("w-2"))
        })
    });
    wait_for(&mut cx, handle, "the words", |cx| {
        cx.update(|cx| {
            rig.shell
                .read(cx)
                .sessions()
                .front()
                .and_then(|front| front.read(cx).saying(cx))
                .is_some_and(|said| said == "Restored Count unread turns")
        })
    });
    wait_for(&mut cx, handle, "the lists", |cx| {
        cx.update(|cx| {
            let group = &rig.shell.read(cx).lists().groups()[0];
            group.saved.iter().any(|row| row.id == "w-2")
        })
    });
}

/// The Archived view's selection: `⌘`-click and `⌘A` select, `esc` clears
/// without leaving, the menu is Restore N and Delete N…, Restore brings them
/// back with its words, and Delete… asks as it does in the column.
pub(crate) fn selecting_in_the_archived_view(mut cx: HeadlessAppContext) {
    let memory = memory();
    let rig = real_rig_at(&mut cx, &memory, 1440.);
    let handle = rig.handle;
    archive_through_the_sdk(&mut cx, &rig, &memory, "w-1");
    archive_through_the_sdk(&mut cx, &rig, &memory, "w-2");
    wait_for(&mut cx, handle, "the lists", |cx| {
        cx.update(|cx| rig.shell.read(cx).lists().groups()[0].saved.len() == 1)
    });
    click(&mut cx, handle, "view-menu");
    click(&mut cx, handle, ("menu-item", 2_usize));
    wait_for(&mut cx, handle, "the archived lists", |cx| {
        cx.update(|cx| rig.shell.read(cx).lists().groups()[0].archived.len() == 2)
    });

    // Newest first: Count unread turns, then Plan the sidebar rail.
    cmd_click(&mut cx, handle, ("archived-session", 0_usize));
    shift_click(&mut cx, handle, ("archived-session", 1_usize));
    assert_eq!(selected_now(&mut cx, &rig), ["w-2", "w-1"]);
    right_click(&mut cx, handle, ("archived-session", 1_usize));
    assert_eq!(
        cx.update(|cx| rig.shell.read(cx).menus().words()),
        ["Restore 2 sessions", "Delete 2 sessions…"]
    );
    press(&mut cx, handle, "escape");

    // `⌘A` on a row, then `esc` clears and stays in the view.
    press(&mut cx, handle, "cmd-shift-f");
    press(&mut cx, handle, "tab");
    press(&mut cx, handle, "down");
    press(&mut cx, handle, "down");
    press(&mut cx, handle, "cmd-a");
    assert_eq!(selected_now(&mut cx, &rig).len(), 2);
    press(&mut cx, handle, "escape");
    assert_eq!(selected_now(&mut cx, &rig), Vec::<String>::new());
    assert_eq!(
        cx.update(|cx| rig.shell.read(cx).lists().view()),
        lulu_app::directory::SidebarList::Archived,
        "esc cleared the selection and nothing else"
    );

    // Delete… asks once, and `esc` keeps.
    cmd_click(&mut cx, handle, ("archived-session", 0_usize));
    cmd_click(&mut cx, handle, ("archived-session", 1_usize));
    right_click(&mut cx, handle, ("archived-session", 0_usize));
    click(&mut cx, handle, ("menu-item", 1_usize));
    assert_eq!(
        asked(&mut cx, &rig),
        Some((
            "Delete 2 sessions?".to_string(),
            "Count unread turns, Plan the sidebar rail".to_string()
        ))
    );
    press(&mut cx, handle, "escape");
    assert_eq!(stored_archived(&memory, "w-1"), Some(true));

    // Restore N: back in the workspace's list, said once.
    cmd_click(&mut cx, handle, ("archived-session", 0_usize));
    cmd_click(&mut cx, handle, ("archived-session", 1_usize));
    right_click(&mut cx, handle, ("archived-session", 1_usize));
    click(&mut cx, handle, ("menu-item", 0_usize));
    assert_eq!(selected_now(&mut cx, &rig), Vec::<String>::new());
    for id in ["w-1", "w-2"] {
        wait_for(&mut cx, handle, "the marks to go", |_| {
            stored_archived(&memory, id) == Some(false)
        });
    }
    wait_for(&mut cx, handle, "the words", |cx| {
        notices_of(cx, &rig, 0).last().map(String::as_str) == Some("Restored 2 sessions")
    });
    wait_for(&mut cx, handle, "the lists", |cx| {
        cx.update(|cx| {
            let group = &rig.shell.read(cx).lists().groups()[0];
            group.saved.len() == 3 && group.archived.is_empty()
        })
    });

    // Put away again, then deleted from the view: the button deletes both.
    archive_through_the_sdk(&mut cx, &rig, &memory, "w-1");
    archive_through_the_sdk(&mut cx, &rig, &memory, "w-2");
    wait_for(&mut cx, handle, "the archived lists", |cx| {
        cx.update(|cx| rig.shell.read(cx).lists().groups()[0].archived.len() == 2)
    });
    cmd_click(&mut cx, handle, ("archived-session", 0_usize));
    cmd_click(&mut cx, handle, ("archived-session", 1_usize));
    right_click(&mut cx, handle, ("archived-session", 0_usize));
    click(&mut cx, handle, ("menu-item", 1_usize));
    click(&mut cx, handle, "close-ask-yes");
    for id in ["w-1", "w-2"] {
        wait_for(&mut cx, handle, "the deletions", |_| {
            stored_archived(&memory, id).is_none()
        });
    }
    wait_for(&mut cx, handle, "the words", |cx| {
        notices_of(cx, &rig, 0).last().map(String::as_str) == Some("Deleted 2 sessions")
    });
    wait_for(&mut cx, handle, "the lists", |cx| {
        cx.update(|cx| rig.shell.read(cx).lists().groups()[0].archived.is_empty())
    });
}
