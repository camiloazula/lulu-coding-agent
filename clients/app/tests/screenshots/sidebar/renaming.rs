//! Renaming and deleting a session from the sidebar.

use super::*;

/// The names given to the session `id`, in order, as its log keeps them
/// (`None` for a name taken back).
fn titles_named(memory: &Memory, id: &str) -> Vec<Option<String>> {
    std::fs::read_to_string(memory.sessions.join(format!("{id}.jsonl")))
        .unwrap_or_default()
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .filter(|record| record["type"] == "title")
        .map(|record| record["title"].as_str().map(str::to_string))
        .collect()
}

/// The title the memory capability has for `id`.
fn stored_title(cx: &mut HeadlessAppContext, memory: &Memory, id: &'static str) -> Option<String> {
    let store = Arc::clone(&memory.env.memory);
    memory
        .env
        .bridge
        .block_on_for(Duration::from_secs(10), async move {
            store.session_meta(id).await
        })
        .unwrap()
        .and_then(|meta| meta.title)
        .inspect(|_| cx.settle())
}

/// A session's row from the keyboard: `⇥` reaches the rows, `↓` moves, `F2`
/// renames in the row, `⌘.` opens its menu hung from its `…`, `⌘⌫` asks to
/// delete; a name saved through `/title`'s own code and read back from the
/// memory capability; `esc` leaves it; an emptied field takes the name back
/// and an unchanged one saves nothing.
pub(crate) fn renaming_from_the_keyboard(mut cx: HeadlessAppContext) {
    let memory = memory();
    let rig = real_rig_at(&mut cx, &memory, 1440.);
    let handle = rig.handle;
    assert_eq!(
        titles(&mut cx, &rig, 5),
        [
            "Read the gitdir pointer",
            "Count unread turns",
            "Plan the sidebar rail",
            "Refactor the bridge",
            "Headless screenshot flows",
        ]
    );

    // `⇥` from the search field reaches the first row, `↓` the second, and
    // `F2` edits its title where it stands; `⏎` saves.
    tab_to_row(&mut cx, handle, 1);
    assert!(
        has(&mut cx, handle, ("session-more", 1_usize)),
        "actions show"
    );
    // One `…` per row: Rename is in the menu and on `F2`, no pencil.
    assert!(!has(&mut cx, handle, ("session-rename-button", 1_usize)));
    press(&mut cx, handle, "f2");
    assert!(has(&mut cx, handle, ("session-rename", 1_usize)));
    assert!(!has(&mut cx, handle, ("session-title", 1_usize)));
    assert_eq!(
        label_of(&mut cx, handle, ("session-rename", 1_usize)),
        "Session title"
    );
    cx.update_window(handle.into(), |_, window, cx| {
        window.input("Count the unread turns", cx);
    })
    .unwrap();
    press(&mut cx, handle, "enter");
    assert!(!has(&mut cx, handle, ("session-rename", 1_usize)), "saved");
    wait_for(&mut cx, handle, "the name to be stored", |cx| {
        stored_title(cx, &memory, "w-2").as_deref() == Some("Count the unread turns")
    });
    assert_eq!(rig.row(&mut cx, 1).0, "Count the unread turns");
    assert_eq!(
        rig.row(&mut cx, 0).0,
        "Read the gitdir pointer",
        "the others keep their names"
    );

    // The keyboard is back on the row: `⌘.` opens its menu under its `…`,
    // the sheet reaching the row's edge, and `esc` closes the menu first.
    press(&mut cx, handle, "cmd-.");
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
    let (row, sheet) = (
        bounds_of(&mut cx, handle, ("session", 1_usize)),
        bounds_of(&mut cx, handle, "row-menu"),
    );
    let gap = (row.right() - sheet.right()).as_f32();
    assert!(
        (gap - 4.).abs() < 1.5,
        "the sheet ends at the button's edge, 4 px inside the row's: {gap}"
    );
    assert!(sheet.top() > row.top() + px(24.));
    press(&mut cx, handle, "down");
    press(&mut cx, handle, "escape");
    assert!(!cx.update(|cx| rig.shell.read(cx).menus().is_open()));
    // `esc` again leaves the rows for the composer.
    press(&mut cx, handle, "escape");

    // An unchanged field saves nothing: the first-message title is not
    // frozen into a name. An emptied one takes a name back.
    tab_to_row(&mut cx, handle, 0);
    press(&mut cx, handle, "f2");
    press(&mut cx, handle, "enter");
    assert!(titles_named(&memory, "w-3").is_empty(), "nothing was saved");
    assert_eq!(rig.row(&mut cx, 0).0, "Read the gitdir pointer");
    press(&mut cx, handle, "down");
    press(&mut cx, handle, "f2");
    cx.update_window(handle.into(), |_, window, cx| {
        window.press("cmd-a", cx);
        window.press("backspace", cx);
    })
    .unwrap();
    press(&mut cx, handle, "enter");
    wait_for(&mut cx, handle, "the name to be taken back", |cx| {
        stored_title(cx, &memory, "w-2").as_deref() == Some("Count unread turns")
    });
    let named = titles_named(&memory, "w-2");
    assert_eq!(named.last(), Some(&None), "the name is taken back");
    wait_for(&mut cx, handle, "its row to say so", |cx| {
        rig.row(cx, 1).0 == "Count unread turns"
    });
    let notices = cx.update(|cx| rig.sessions[0].read(cx).notices.clone());
    assert_eq!(
        notices.last().map(String::as_str),
        Some(agent::present::TITLE_CLEARED)
    );

    // `esc` leaves an edit with nothing saved.
    press(&mut cx, handle, "f2");
    cx.update_window(handle.into(), |_, window, cx| window.input("not saved", cx))
        .unwrap();
    press(&mut cx, handle, "escape");
    assert!(!has(&mut cx, handle, ("session-rename", 1_usize)));
    assert_eq!(rig.row(&mut cx, 1).0, "Count unread turns");
    assert_eq!(
        titles_named(&memory, "w-2"),
        named,
        "nothing more was saved"
    );
}

/// A session's row: Rename in its menu, an open session whose first save is
/// not in the list yet, Delete… (asks once, `esc` and `⌘W` keep, the button
/// deletes), the refusal while a turn runs, Close above Delete…, and the
/// deletion of an open session that is idle.
pub(crate) fn renaming_and_deleting(mut cx: HeadlessAppContext) {
    let memory = memory();
    let rig = real_rig_at(&mut cx, &memory, 1440.);
    let handle = rig.handle;

    // Rename in the menu of a row (a right click); an open session that the
    // list does not hold yet can be renamed too, and says why it cannot save.
    cx.update_window(handle.into(), |_, window, cx| {
        window.right_click(("session", 2_usize), cx);
        window.render_frame(cx);
    })
    .unwrap();
    click(&mut cx, handle, ("menu-item", 0_usize));
    assert!(has(&mut cx, handle, ("session-rename", 2_usize)));
    press(&mut cx, handle, "escape");

    // Delete… asks once, in the TUI's words, and `esc` keeps the session.
    cx.update_window(handle.into(), |_, window, cx| {
        window.right_click(("session", 2_usize), cx);
        window.render_frame(cx);
    })
    .unwrap();
    click(&mut cx, handle, ("menu-item", 5_usize));
    assert_eq!(
        asked(&mut cx, &rig),
        Some((
            "Delete session w-1?".to_string(),
            "Plan the sidebar rail".to_string()
        ))
    );
    press(&mut cx, handle, "escape");
    assert_eq!(asked(&mut cx, &rig), None);
    assert!(stored_title(&mut cx, &memory, "w-1").is_some());
    // `⌘⌫` on the row asks the same, and Delete deletes.
    tab_to_row(&mut cx, handle, 2);
    press(&mut cx, handle, "cmd-backspace");
    assert!(asked(&mut cx, &rig).is_some());
    press(&mut cx, handle, "cmd-w");
    assert_eq!(asked(&mut cx, &rig), None, "⌘W keeps it");
    assert_eq!(cx.update(|cx| rig.shell.read(cx).sessions().count()), 2);
    press(&mut cx, handle, "cmd-backspace");
    click(&mut cx, handle, "close-ask-yes");
    wait_for(&mut cx, handle, "the session to be gone", |cx| {
        stored_title(cx, &memory, "w-1").is_none()
    });
    wait_for(&mut cx, handle, "its row to go", |cx| {
        titles(cx, &rig, 4)[2] != "Plan the sidebar rail"
    });
    assert_eq!(
        titles(&mut cx, &rig, 4),
        [
            "Read the gitdir pointer",
            "Count unread turns",
            "Refactor the bridge",
            "Headless screenshot flows",
        ]
    );

    // A turn that runs refuses it, with a notice, and asks nothing.
    rig.begin(&mut cx, 1, "keep running");
    cx.update_window(handle.into(), |_, window, cx| {
        window.right_click(("session", 2_usize), cx);
        window.render_frame(cx);
    })
    .unwrap();
    let words = cx.update(|cx| rig.shell.read(cx).menus().words());
    assert_eq!(words.last().map(String::as_str), Some("Delete…"));
    assert!(
        words.iter().any(|word| word == "Close"),
        "an open session can be closed"
    );
    click(&mut cx, handle, ("menu-item", words.len() - 1));
    assert_eq!(asked(&mut cx, &rig), None, "nothing is asked");
    let notices = cx.update(|cx| rig.sessions[0].read(cx).notices.clone());
    assert_eq!(
        notices.last().map(String::as_str),
        Some("Session p-2 is in use; finish or cancel the turn first.")
    );
    assert!(stored_title(&mut cx, &memory, "p-2").is_some());

    // An open session that is idle is deleted: its agent is stopped first
    // (the session is closed, the window lands on the other), then the
    // transcript goes and stays gone when the lists are read again.
    cx.update_window(handle.into(), |_, window, cx| {
        window.right_click(("session", 0_usize), cx);
        window.render_frame(cx);
    })
    .unwrap();
    let words = cx.update(|cx| rig.shell.read(cx).menus().words());
    let close = words.iter().position(|word| *word == "Close").unwrap();
    assert_eq!(words[close + 1], "Delete…", "Close above Delete…");
    click(&mut cx, handle, ("menu-item", close + 1));
    assert_eq!(
        asked(&mut cx, &rig).map(|(title, _)| title),
        Some("Delete session w-3?".to_string())
    );
    click(&mut cx, handle, "close-ask-yes");
    assert_eq!(
        cx.update(|cx| rig.shell.read(cx).sessions().count()),
        1,
        "the session left the window at once"
    );
    assert_eq!(
        rig.front(&mut cx),
        0,
        "the other session is in front (the running one)"
    );
    wait_for(&mut cx, handle, "the transcript to go", |cx| {
        stored_title(cx, &memory, "w-3").is_none()
    });
    assert!(!memory.sessions.join("w-3.jsonl").exists());
    // Nothing brought it back: read the lists again, twice.
    for _ in 0..2 {
        cx.update(|cx| rig.shell.update(cx, Shell::refresh_groups));
        cx.settle();
        render(&mut cx, handle);
    }
    wait_for(&mut cx, handle, "the lists", |cx| {
        cx.update(|cx| rig.shell.read(cx).lists().groups()[0].saved.len() == 1)
    });
    assert!(!titles(&mut cx, &rig, 4)
        .iter()
        .any(|title| title == "Read the gitdir pointer"));
    assert!(stored_title(&mut cx, &memory, "w-3").is_none());

    // Close leaves the session saved (the running one stays open: ask first).
    cx.update_window(handle.into(), |_, window, cx| {
        window.right_click(("session", 1_usize), cx);
        window.render_frame(cx);
    })
    .unwrap();
    assert!(cx.update(|cx| rig.shell.read(cx).menus().is_open()));
    press(&mut cx, handle, "escape");
    assert!(!cx.update(|cx| rig.shell.read(cx).menus().is_open()));
}

/// The last session of a window deleted while idle: the window lands on an
/// empty session of its workspace.
pub(crate) fn deleting_the_only_open_session_leaves_an_empty_one(mut cx: HeadlessAppContext) {
    let memory = memory();
    let worktree = memory.worktree.clone();
    let rig = rig(
        &mut cx,
        1440.,
        0,
        true,
        Some(memory.env.clone()),
        |window, cx| vec![session(window, cx, &worktree, Some("w-3"), None)],
    );
    let handle = rig.handle;
    wait_for(&mut cx, handle, "the lists", |cx| {
        cx.update(|cx| rig.shell.read(cx).lists().groups()[0].saved.len() == 3)
    });
    cx.update_window(handle.into(), |_, window, cx| {
        window.right_click(("session", 0_usize), cx);
        window.render_frame(cx);
    })
    .unwrap();
    let words = cx.update(|cx| rig.shell.read(cx).menus().words());
    click(&mut cx, handle, ("menu-item", words.len() - 1));
    click(&mut cx, handle, "close-ask-yes");
    wait_for(&mut cx, handle, "an empty session to start", |cx| {
        cx.update(|cx| rig.shell.read(cx).sessions().count() == 1)
    });
    wait_for(&mut cx, handle, "the transcript to go", |cx| {
        stored_title(cx, &memory, "w-3").is_none()
    });
    let (empty, current) = cx.update(|cx| {
        let shell = rig.shell.read(cx);
        let session_view = shell.sessions().front().unwrap().read(cx);
        (
            !session_view.conversation.has_turns(),
            session_view.current.clone(),
        )
    });
    assert!(
        empty && current.is_none(),
        "an empty session of the workspace: {empty} {current:?}"
    );
}

/// An open session whose first save the list has not read yet is called what
/// its row says, and can be renamed: the field opens (the save then says why
/// it cannot, until the session is saved).
pub(crate) fn an_open_session_not_in_the_list_yet_can_be_renamed(mut cx: HeadlessAppContext) {
    let lulu = crate::boards::repo();
    let rig = rig(&mut cx, 1440., 0, true, None, |window, cx| {
        vec![session(window, cx, &lulu, Some("x-new"), None)]
    });
    let handle = rig.handle;
    rig.begin(&mut cx, 0, "a first message");
    cx.update(|cx| {
        rig.shell
            .update(cx, |shell, cx| shell.focus_session_row("x-new", cx));
    });
    render(&mut cx, handle);
    press(&mut cx, handle, "f2");
    assert!(has(&mut cx, handle, ("session-rename", 0_usize)));
    press(&mut cx, handle, "escape");
    assert!(!has(&mut cx, handle, ("session-rename", 0_usize)));
}
