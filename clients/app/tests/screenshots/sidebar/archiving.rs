//! Archiving a session: the archived board, the menu and the key, archiving all that is done.

use super::*;

/// The Archived board (`app.md` §11): the column lists the archived sessions
/// of both workspaces by time under the day groups, each row's meta its time
/// and its workspace, `← Back to sessions` on top, Needs you not drawn though
/// a session waits, and a row with its menu open (Restore, Reveal folder,
/// Copy session id, Delete…). It is reached as a person reaches it: the view
/// menu at the search field.
pub(crate) fn archived_board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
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
            shell.set_archived(
                &lulu,
                saved(&[
                    ("a-1", "Plan the archive menu", "2h ago"),
                    ("a-2", "Explain capabilities/", "yesterday"),
                    ("a-3", "Image read: the sidebar dots", "3d ago"),
                    ("a-4", "Markdown in the app's own style", "12d ago"),
                ]),
            );
            shell.set_archived(
                &coco,
                saved(&[
                    ("a-5", "What is this project about?", "1h ago"),
                    ("a-6", "Headless screenshot flows", "5d ago"),
                    ("a-7", "Refactor the bridge, first try", "30d ago"),
                ]),
            );
        });
    });

    opening_the_view(&mut cx, &rig);
    the_view_by_time(&mut cx, &rig);
    a_rows_menu_drawn(&mut cx, &rig, out, dark);
}

/// A session waits, so that Needs you is there to be left out; the view menu
/// hangs at the search field and opens Archived.
fn opening_the_view(cx: &mut HeadlessAppContext, rig: &Rig) {
    let handle = rig.handle;
    // A session waits, so that Needs you is there to be left out.
    rig.begin(cx, 1, "refactor the bridge");
    rig.play(cx, 1, bridge_question(3));
    assert!(has(cx, handle, "needs-you"));
    assert!(has(cx, handle, ("session", 0_usize)));
    assert_eq!(
        cx.update(|cx| rig.shell.read(cx).lists().view()),
        lulu_app::directory::SidebarList::Workspaces
    );

    // The view menu at the search field: By workspace (checked), a separator,
    // Archived.
    click(cx, handle, "view-menu");
    assert_eq!(
        cx.update(|cx| rig.shell.read(cx).menus().words()),
        ["By project", "By time", "Archived"]
    );
    let (button, sheet) = (
        bounds_of(cx, handle, "view-menu"),
        bounds_of(cx, handle, "row-menu"),
    );
    assert!(
        (button.right() - sheet.right()).as_f32().abs() < 1.5,
        "the sheet ends where the button does: {button:?} {sheet:?}"
    );
    assert!(sheet.top() >= button.bottom());
    click(cx, handle, ("menu-item", 2_usize));
    assert!(!cx.update(|cx| rig.shell.read(cx).menus().is_open()));
    assert_eq!(
        cx.update(|cx| rig.shell.read(cx).lists().view()),
        lulu_app::directory::SidebarList::Archived
    );
}

/// The way back on top, and the archived rows of both workspaces by time,
/// under the day groups.
fn the_view_by_time(cx: &mut HeadlessAppContext, rig: &Rig) {
    let handle = rig.handle;
    // The way back on top; Needs you and the workspaces are not drawn.
    assert_eq!(label_of(cx, handle, "archived-back"), "Back to sessions");
    assert!(!has(cx, handle, "needs-you"), "Needs you is not drawn");
    assert!(!has(cx, handle, ("session", 0_usize)));
    assert!(!has(cx, handle, ("group", 0_usize)));
    // By time across both workspaces, under the day groups: the empty
    // group (this week's: three days and five are in it, none is empty here)
    // is left out only when it has nothing.
    let headings: Vec<String> = (0..4_usize)
        .map(|at| label_of(cx, handle, ("age", at)))
        .collect();
    assert_eq!(headings, ["Today", "Yesterday", "Last 7 days", "Older"]);
    assert!(!has(cx, handle, ("age", 4_usize)));
    let rows: Vec<(String, String, String)> = (0..7_usize)
        .map(|at| {
            (
                label_of(cx, handle, ("archived-session", at)),
                value_of(cx, handle, ("archived-session", at)),
                label_of(cx, handle, ("archived-workspace", at)),
            )
        })
        .collect();
    let expected = [
        (
            "What is this project about?",
            "1h ago",
            "coco-mcp-inspector",
        ),
        ("Plan the archive menu", "2h ago", "lulu-coding-agent"),
        ("Explain capabilities/", "yesterday", "lulu-coding-agent"),
        (
            "Image read: the sidebar dots",
            "3 days ago",
            "lulu-coding-agent",
        ),
        (
            "Headless screenshot flows",
            "5 days ago",
            "coco-mcp-inspector",
        ),
        (
            "Markdown in the app's own style",
            "12 days ago",
            "lulu-coding-agent",
        ),
        (
            "Refactor the bridge, first try",
            "30 days ago",
            "coco-mcp-inspector",
        ),
    ];
    for (at, (title, time, workspace)) in expected.iter().enumerate() {
        assert_eq!(
            rows[at],
            (
                (*title).to_string(),
                (*time).to_string(),
                (*workspace).to_string()
            ),
            "row {at}"
        );
    }
    assert!(!has(cx, handle, ("archived-session", 7_usize)));
    // No icon says a row is archived: every row of the view is. Its slot is
    // there, empty, until the `…` takes its place (never both, never neither).
    for at in 0..7_usize {
        assert_ne!(
            has(cx, handle, ("archived-state", at)),
            has(cx, handle, ("archived-more", at)),
            "row {at}"
        );
    }
    // The workspace is no wider than 90 px and the title keeps 120 px.
    for at in 0..7_usize {
        let (title, label) = (
            bounds_of(cx, handle, ("archived-title", at)),
            bounds_of(cx, handle, ("archived-workspace", at)),
        );
        assert!(label.size.width.as_f32() <= 90.5, "row {at}: {label:?}");
        assert!(
            title.size.width.as_f32() >= 119.5 && title.size.width > label.size.width,
            "row {at}: the title keeps 120 px and is wider than the label: {title:?} {label:?}"
        );
    }
}

/// A row's menu, hung from its `…`, which replaces the empty slot under the
/// pointer: the board.
fn a_rows_menu_drawn(cx: &mut HeadlessAppContext, rig: &Rig, out: &Path, dark: bool) {
    let handle = rig.handle;
    // A row's menu, hung from its `…`, which replaces the empty slot under the
    // pointer.
    cx.update_window(handle.into(), |_, window, cx| {
        window.hover(("archived-session", 1_usize), cx);
    })
    .unwrap();
    render(cx, handle);
    click(cx, handle, ("archived-more", 1_usize));
    assert_eq!(
        cx.update(|cx| rig.shell.read(cx).menus().words()),
        ["Restore", "Reveal folder", "Copy session id", "Delete…"]
    );
    capture(
        cx,
        handle,
        out,
        &crate::golden::named("app-sidebar-archived", dark),
    );
}

/// Archive from a row's menu and from `⇧⌘A`, on real memory: the session
/// leaves the column at once and stays on disk marked, an open one is closed
/// first, the SDK's words are said, and a turn that runs refuses with the
/// SDK's notice and keeps the session open and unmarked.
pub(crate) fn archiving_from_the_menu_and_the_key(mut cx: HeadlessAppContext) {
    let memory = memory();
    let rig = real_rig_at(&mut cx, &memory, 1440.);

    archiving_from_the_menu(&mut cx, &rig, &memory);
    the_key_archives_the_front(&mut cx, &rig, &memory);
    a_session_in_use_refuses(&mut cx, &rig, &memory);
    the_empty_session_offers_no_archived_record(&memory);
    nothing_saved_refuses(&mut cx, &memory);
}

/// Archive from the menu of a saved row that is not open: it asks nothing
/// and the row leaves the column at once.
fn archiving_from_the_menu(cx: &mut HeadlessAppContext, rig: &Rig, memory: &Memory) {
    let handle = rig.handle;
    // The menu of a saved row that is not open: Archive between Copy session
    // id and Delete…, with its key.
    right_click(cx, handle, ("session", 2_usize));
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
    click(cx, handle, ("menu-item", 4_usize));
    assert_eq!(asked(cx, rig), None, "Archive asks nothing");
    // Gone from the column at once, before the lists are read again.
    assert!(
        !titles(cx, rig, 4)
            .iter()
            .any(|title| title == "Plan the sidebar rail"),
        "the row left the column"
    );
    wait_for(cx, handle, "the mark", |_| {
        stored_archived(memory, "w-1") == Some(true)
    });
    wait_for(cx, handle, "the lists", |cx| {
        cx.update(|cx| {
            let group = &rig.shell.read(cx).lists().groups()[0];
            group.saved.len() == 2
        })
    });
    wait_for(cx, handle, "the SDK's words", |cx| {
        notices_of(cx, rig, 0).last().map(String::as_str) == Some("Archived Plan the sidebar rail")
    });
    assert_eq!(cx.update(|cx| rig.shell.read(cx).sessions().count()), 2);
}

/// The key archives the session in front, closing it first.
fn the_key_archives_the_front(cx: &mut HeadlessAppContext, rig: &Rig, memory: &Memory) {
    let handle = rig.handle;
    // The key archives the session in front: it is open, so it is closed
    // first, and the window lands on the other session.
    assert_eq!(rig.front(cx), 0);
    click(cx, handle, "composer");
    press(cx, handle, "cmd-shift-a");
    assert_eq!(
        cx.update(|cx| rig.shell.read(cx).sessions().count()),
        1,
        "the session left the window at once"
    );
    wait_for(cx, handle, "the mark", |_| {
        stored_archived(memory, "w-3") == Some(true)
    });
    assert_eq!(rig.front(cx), 0, "the other session is in front");
    wait_for(cx, handle, "the lists", |cx| {
        cx.update(|cx| rig.shell.read(cx).lists().groups()[0].saved.len() == 1)
    });
    assert_eq!(
        titles(cx, rig, 3),
        [
            "Count unread turns",
            "Refactor the bridge",
            "Headless screenshot flows"
        ]
    );
}

/// A turn that runs, or a question waiting, refuses it, with the SDK's
/// notice.
fn a_session_in_use_refuses(cx: &mut HeadlessAppContext, rig: &Rig, memory: &Memory) {
    let handle = rig.handle;
    // A turn that runs refuses it, on the menu and on the key, with the
    // SDK's notice: nothing is closed, nothing is marked.
    rig.begin(cx, 1, "keep running");
    // A turn started puts its session on top of its workspace.
    let running = titles(cx, rig, 3)
        .iter()
        .position(|title| title == "Headless screenshot flows")
        .unwrap();
    right_click(cx, handle, ("session", running));
    let words = cx.update(|cx| rig.shell.read(cx).menus().words());
    let archive = words.iter().position(|word| *word == "Archive").unwrap();
    click(cx, handle, ("menu-item", archive));
    assert_eq!(asked(cx, rig), None);
    let refusal = "Session p-2 is in use; finish or cancel the turn first.";
    wait_for(cx, handle, "the refusal", |cx| {
        notices_of(cx, rig, 1).last().map(String::as_str) == Some(refusal)
    });
    press(cx, handle, "cmd-shift-a");
    assert_eq!(cx.update(|cx| rig.shell.read(cx).sessions().count()), 1);
    assert_eq!(stored_archived(memory, "p-2"), Some(false));
    assert!(
        titles(cx, rig, 3)
            .iter()
            .any(|title| title == "Headless screenshot flows"),
        "its row stays"
    );

    // A question waiting on you refuses it too, with the same notice.
    cx.update(|cx| rig.sessions[1].update(cx, |session_view, _| session_view.notices.clear()));
    rig.play(cx, 1, bridge_question(3));
    assert!(has(cx, handle, ("needs-session", 0_usize)));
    press(cx, handle, "cmd-shift-a");
    wait_for(cx, handle, "the refusal while it waits", |cx| {
        notices_of(cx, rig, 1).last().map(String::as_str) == Some(refusal)
    });
    assert_eq!(cx.update(|cx| rig.shell.read(cx).sessions().count()), 1);
    assert_eq!(stored_archived(memory, "p-2"), Some(false));
}

/// The empty session reads the record of the newest session that is not
/// archived.
fn the_empty_session_offers_no_archived_record(memory: &Memory) {
    // The empty session reads the record of the newest session that is not
    // archived: w-3 and w-1 are away, so the workspace offers w-2's, which
    // changed one file; the archived ones have no record to offer.
    let (store, worktree) = (Arc::clone(&memory.env.memory), memory.worktree.clone());
    let layout = store.layout("w-2").expect("a layout");
    let changes = worktree.join(&layout.changes);
    std::fs::create_dir_all(&changes).unwrap();
    let changed = worktree.join("changed-by-w-2.txt");
    std::fs::write(&changed, "changed\n").unwrap();
    std::fs::write(
        changes.join("index.jsonl"),
        serde_json::json!({"op": "begin", "path": changed, "base": null}).to_string() + "\n",
    )
    .unwrap();
    let starters = memory
        .env
        .bridge
        .block_on_for(Duration::from_secs(20), async move {
            lulu_app::starters::gather(worktree, store).await
        })
        .unwrap();
    assert_eq!(
        starters
            .chips
            .iter()
            .map(lulu_app::starters::Starter::text)
            .collect::<Vec<_>>(),
        ["Review the file the last session changed"],
        "an archived session is not offered"
    );
}

/// An id reserved and never saved, or nothing said yet: nothing to put away,
/// in the SDK's words.
fn nothing_saved_refuses(cx: &mut HeadlessAppContext, memory: &Memory) {
    // An id that was reserved and never saved is not closed for it: the SDK's
    // words, and the session stays open.
    let worktree = memory.worktree.clone();
    let ghost = rig_with_env(cx, memory, |window, cx| {
        vec![session(window, cx, &worktree, Some("ghost"), None)]
    });
    click(cx, ghost.handle, "composer");
    press(cx, ghost.handle, "cmd-shift-a");
    wait_for(cx, ghost.handle, "the words", |cx| {
        notices_of(cx, &ghost, 0).last().map(String::as_str)
            == Some(agent::present::ARCHIVE_NOTHING_SAVED)
    });
    assert_eq!(cx.update(|cx| ghost.shell.read(cx).sessions().count()), 1);

    // Nothing said yet, nothing saved to put away: the SDK's words.
    let lulu = crate::boards::repo();
    let scripted = rig(cx, 1440., 0, true, None, |window, cx| {
        vec![session(window, cx, &lulu, None, None)]
    });
    click(cx, scripted.handle, "composer");
    press(cx, scripted.handle, "cmd-shift-a");
    assert_eq!(
        notices_of(cx, &scripted, 0).last().map(String::as_str),
        Some(agent::present::ARCHIVE_NOTHING_SAVED)
    );
}

/// Archive all done from the header's menu of the workspace at `group`: the
/// ask that comes up once the workspace's sessions are read, its title and its
/// words.
fn ask_to_archive_all(cx: &mut HeadlessAppContext, rig: &Rig, group: usize) -> (String, String) {
    right_click(cx, rig.handle, ("group", group));
    click(cx, rig.handle, ("menu-item", 4_usize));
    wait_for(cx, rig.handle, "the ask", |cx| asked(cx, rig).is_some());
    asked(cx, rig).unwrap()
}

/// Archive all done on a workspace's header, on real memory: one ask on the
/// Close ask's card that counts the idle sessions (`Archive 3 sessions?`,
/// Archive / Keep), `esc` keeps, the button archives them all, the open one
/// closes and the window lands on an empty session of the workspace; a
/// session that runs stays, and says so in the ask.
pub(crate) fn archive_all_done_asks_once(mut cx: HeadlessAppContext) {
    let memory = memory();
    let rig = real_rig_at(&mut cx, &memory, 1440.);
    let handle = rig.handle;

    let (title, body) = ask_to_archive_all(&mut cx, &rig, 0);
    assert_eq!(title, "Archive 3 sessions?");
    assert!(body.contains("Archived brings them back"), "{body}");
    assert_eq!(label_of(&mut cx, handle, "close-ask-yes"), "Archive");
    assert_eq!(label_of(&mut cx, handle, "close-ask-no"), "Keep");
    // `⏎`, `esc` and the close keys keep everything.
    press(&mut cx, handle, "escape");
    assert_eq!(asked(&mut cx, &rig), None);
    ask_to_archive_all(&mut cx, &rig, 0);
    press(&mut cx, handle, "cmd-w");
    assert_eq!(asked(&mut cx, &rig), None, "⌘W keeps them");
    for id in ["w-1", "w-2", "w-3"] {
        assert_eq!(stored_archived(&memory, id), Some(false), "{id}");
    }
    assert_eq!(cx.update(|cx| rig.shell.read(cx).sessions().count()), 2);

    // Archive: all three, the open one included, which is in front.
    ask_to_archive_all(&mut cx, &rig, 0);
    click(&mut cx, handle, "close-ask-yes");
    assert_eq!(asked(&mut cx, &rig), None);
    for id in ["w-1", "w-2", "w-3"] {
        wait_for(&mut cx, handle, "the marks", |_| {
            stored_archived(&memory, id) == Some(true)
        });
    }
    wait_for(&mut cx, handle, "an empty session of the workspace", |cx| {
        cx.update(|cx| {
            let shell = rig.shell.read(cx);
            let Some(front) = shell.sessions().front() else {
                return false;
            };
            let front = front.read(cx);
            shell.sessions().count() == 2
                && front.current.is_none()
                && !front.conversation.has_turns()
                && shell
                    .front_group()
                    .is_some_and(|group| group.name == "lulu-sidebar-wt")
        })
    });
    wait_for(&mut cx, handle, "the lists", |cx| {
        cx.update(|cx| {
            let group = &rig.shell.read(cx).lists().groups()[0];
            group.saved.is_empty()
        })
    });
    wait_for(&mut cx, handle, "the words", |cx| {
        shown_notices(cx, &rig).contains(&"Archived 3 sessions".to_string())
    });
    // Nothing idle is left in it: a notice, no ask.
    right_click(&mut cx, handle, ("group", 0_usize));
    click(&mut cx, handle, ("menu-item", 4_usize));
    wait_for(&mut cx, handle, "the notice", |cx| {
        shown_notices(cx, &rig).contains(&"Nothing to archive in lulu-sidebar-wt.".to_string())
    });
    assert_eq!(asked(&mut cx, &rig), None);

    // A workspace with a session in use: the one that runs stays, and the ask
    // counts the other alone.
    rig.begin(&mut cx, 1, "keep running");
    let repository = cx.update(|cx| {
        rig.shell
            .read(cx)
            .lists()
            .groups()
            .iter()
            .position(|group| group.name == "coco-sidebar-repo")
            .unwrap()
    });
    let (title, body) = ask_to_archive_all(&mut cx, &rig, repository);
    assert_eq!(title, "Archive 1 session?");
    assert!(body.contains("1 session in use stays"), "{body}");
    click(&mut cx, handle, "close-ask-yes");
    wait_for(&mut cx, handle, "the mark", |_| {
        stored_archived(&memory, "p-1") == Some(true)
    });
    assert_eq!(stored_archived(&memory, "p-2"), Some(false), "it runs");
    assert_eq!(cx.update(|cx| rig.shell.read(cx).sessions().count()), 2);
    // Settled before the window goes: the words said, the lists read.
    wait_for(&mut cx, handle, "the words and the lists", |cx| {
        shown_notices(cx, &rig).contains(&"Archived Refactor the bridge".to_string())
            && cx.update(|cx| rig.shell.read(cx).lists().groups()[repository].saved.len() == 1)
    });
}

/// Archive all done reaches every session of the workspace: the ones the fold
/// hides and the ones past the sidebar's fifty. The repository holds fifty-seven
/// (the sidebar reads fifty), one of them open and running, and the ask counts
/// the fifty-six that are not in use.
pub(crate) fn archive_all_done_reaches_past_the_sidebars_fifty(mut cx: HeadlessAppContext) {
    let memory = memory_with(55);
    let rig = open_real_rig(&mut cx, &memory, 1440.);
    let handle = rig.handle;
    wait_for(&mut cx, handle, "the lists", |cx| {
        cx.update(|cx| {
            let shell = rig.shell.read(cx);
            shell.lists().groups().len() == 2 && shell.lists().groups()[1].saved.len() == 50
        })
    });
    assert!(
        has(&mut cx, handle, ("fold", 1_usize)),
        "the fold hides most"
    );
    rig.begin(&mut cx, 1, "keep running");
    let (title, body) = ask_to_archive_all(&mut cx, &rig, 1);
    assert_eq!(title, "Archive 56 sessions?");
    assert!(body.ends_with(" 1 session in use stays."), "{body}");
    click(&mut cx, handle, "close-ask-yes");
    for id in ["p-1", "x-1", "x-55"] {
        wait_for(&mut cx, handle, "the marks", |_| {
            stored_archived(&memory, id) == Some(true)
        });
    }
    assert_eq!(stored_archived(&memory, "p-2"), Some(false), "it runs");
    wait_for(&mut cx, handle, "the lists", |cx| {
        cx.update(|cx| {
            let group = &rig.shell.read(cx).lists().groups()[1];
            group.saved.len() == 1 && group.saved[0].id == "p-2"
        })
    });
    wait_for(&mut cx, handle, "the words", |cx| {
        shown_notices(cx, &rig).contains(&"Archived 56 sessions".to_string())
    });
}
