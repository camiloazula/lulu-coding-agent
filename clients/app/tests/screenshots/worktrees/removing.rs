//! When a worktree goes: asked on leaving, kept while in use, removed by archive and close.

use super::*;

/// What leaving a session in a worktree asks. A clean worktree is removed
/// without a word, the branch kept; one with files not committed asks once on
/// the Close ask's card, Keep the files or Remove, and the session leaves
/// either way; deleting asks the TUI's question first.
pub(crate) fn leaving_a_worktree_asks_only_when_files_are_uncommitted(mut cx: HeadlessAppContext) {
    let fixture = fixture("lulu-worktree-leaving");
    let mut made = Vec::new();
    for (name, id, asked) in [
        ("clean000", "t-clean", "Clean work"),
        ("kept0000", "t-kept", "Kept work"),
        ("dirty000", "t-dirty", "Dirty work"),
        ("delete00", "t-delete", "Delete work"),
    ] {
        let tree = agent::worktree::add(&fixture.repo, name).unwrap();
        fixture.save(id, asked, &tree.folder);
        made.push(tree);
    }
    // The last three have a file not committed.
    for tree in &made[1..] {
        std::fs::write(tree.folder.join("new.txt"), "x").unwrap();
    }
    let rig = fixture.window(&mut cx);
    let handle = rig.handle;
    wait_for(
        &mut cx,
        handle,
        "the four sessions in the workspace",
        |cx| {
            cx.update(|cx| {
                let shell = rig.shell.read(cx);
                shell.lists().groups().len() == 1 && shell.lists().groups()[0].saved.len() == 4
            })
        },
    );

    a_clean_worktree_goes(&mut cx, &rig, &fixture);
    uncommitted_files_ask(&mut cx, &rig, &fixture);
    remove_takes_the_files(&mut cx, &rig, &fixture);
    deleting_a_session_asks_too(&mut cx, &rig, &fixture);
}

/// Whether the worktree `name`'s folder is there.
fn folder_there(fixture: &Fixture, name: &str) -> bool {
    agent::worktree::folder_of(&fixture.repo, name).exists()
}

/// Whether the worktree `name`'s branch is there.
fn branch_there(fixture: &Fixture, name: &str) -> bool {
    !git(
        &fixture.repo,
        &["branch", "--list", &format!("lulu/{name}")],
    )
    .is_empty()
}

/// Clean: no ask, the worktree goes, the branch stays.
fn a_clean_worktree_goes(cx: &mut HeadlessAppContext, rig: &Rig, fixture: &Fixture) {
    let handle = rig.handle;
    // Clean: no ask, the worktree goes, the branch stays.
    archive(cx, rig, "t-clean");
    wait_for(cx, handle, "the archive", |_| {
        fixture.meta("t-clean").is_some_and(|meta| meta.archived)
    });
    wait_for(cx, handle, "the worktree removed", |_| {
        !folder_there(fixture, "clean000")
    });
    assert_eq!(asked(cx, rig), None);
    assert!(branch_there(fixture, "clean000"), "the branch is kept");
}

/// Not committed: asked once, the files named; Keep the files and a close
/// key keep them.
fn uncommitted_files_ask(cx: &mut HeadlessAppContext, rig: &Rig, fixture: &Fixture) {
    let handle = rig.handle;
    // Not committed: asked once, and the files name themselves.
    archive(cx, rig, "t-kept");
    wait_for(cx, handle, "the ask", |cx| asked(cx, rig).is_some());
    let (title, body) = asked(cx, rig).unwrap();
    assert_eq!(title, "Remove the worktree of “Kept work”?");
    assert_eq!(
        body,
        "Uncommitted: new.txt. Remove deletes them; the branch is kept."
    );
    assert_eq!(
        label_of(cx, handle, "close-ask-yes").as_deref(),
        Some("Remove")
    );
    assert_eq!(
        label_of(cx, handle, "close-ask-no").as_deref(),
        Some("Keep the files")
    );
    assert!(
        !fixture.meta("t-kept").unwrap().archived,
        "nothing happens until you answer"
    );
    // Keep the files: the session is archived, the folder stays.
    click(cx, handle, "close-ask-no");
    wait_for(cx, handle, "the archive", |_| {
        fixture.meta("t-kept").is_some_and(|meta| meta.archived)
    });
    assert_eq!(asked(cx, rig), None);
    assert!(
        folder_there(fixture, "kept0000"),
        "Keep the files keeps them"
    );
    assert!(branch_there(fixture, "kept0000"));

    // A close key keeps too (`⏎` and `esc` do the same): a key never removes
    // files.
    archive(cx, rig, "t-dirty");
    wait_for(cx, handle, "the ask", |cx| asked(cx, rig).is_some());
    press(cx, handle, "cmd-w");
    wait_for(cx, handle, "the archive", |_| {
        fixture.meta("t-dirty").is_some_and(|meta| meta.archived)
    });
    assert!(folder_there(fixture, "dirty000"), "⌘W keeps the files");
}

/// Remove: the files go with the worktree, the branch stays, and it is
/// said.
fn remove_takes_the_files(cx: &mut HeadlessAppContext, rig: &Rig, fixture: &Fixture) {
    let handle = rig.handle;
    // Remove: the files go with the worktree; the branch stays; it is said.
    cx.update(|cx| rig.shell.update(cx, Shell::refresh_groups));
    wait_for(cx, handle, "the list", |cx| {
        cx.update(|cx| rig.shell.read(cx).lists().groups()[0].saved.len() == 1)
    });
    archive(cx, rig, "t-delete");
    wait_for(cx, handle, "the ask", |cx| asked(cx, rig).is_some());
    click(cx, handle, "close-ask-yes");
    wait_for(cx, handle, "the worktree removed", |_| {
        !folder_there(fixture, "delete00")
    });
    assert!(branch_there(fixture, "delete00"));
    wait_for(cx, handle, "the words", |cx| {
        notices(cx, rig, 0).contains(&"Removed the worktree; lulu/delete00 is kept.".to_string())
    });
    assert!(fixture.meta("t-delete").is_some_and(|meta| meta.archived));
}

/// Deleting a session in a worktree: the TUI's question first, then the
/// worktree's when it has files not committed; what the keys and the
/// buttons left is still there.
fn deleting_a_session_asks_too(cx: &mut HeadlessAppContext, rig: &Rig, fixture: &Fixture) {
    let handle = rig.handle;
    // Deleting a session in a worktree: the TUI's question first, then the
    // worktree's when it has files not committed.
    let tree = agent::worktree::add(&fixture.repo, "erase000").unwrap();
    fixture.save("t-erase", "Erase work", &tree.folder);
    std::fs::write(tree.folder.join("new.txt"), "x").unwrap();
    cx.update(|cx| rig.shell.update(cx, Shell::refresh_groups));
    wait_for(cx, handle, "the list", |cx| {
        cx.update(|cx| rig.shell.read(cx).lists().groups()[0].saved.len() == 1)
    });
    cx.update_window(handle.into(), |_, window, app| {
        rig.shell
            .update(app, |shell, cx| shell.delete_session("t-erase", window, cx));
    })
    .unwrap();
    render(cx, handle);
    assert_eq!(
        asked(cx, rig).map(|(title, _)| title).as_deref(),
        Some("Delete session t-erase?")
    );
    click(cx, handle, "close-ask-yes");
    wait_for(cx, handle, "the worktree's ask", |cx| {
        asked(cx, rig).is_some_and(|(title, _)| title.starts_with("Remove the worktree"))
    });
    click(cx, handle, "close-ask-yes");
    wait_for(cx, handle, "the session deleted", |_| {
        fixture.meta("t-erase").is_none()
    });
    wait_for(cx, handle, "the worktree removed", |_| {
        !folder_there(fixture, "erase000")
    });
    assert!(branch_there(fixture, "erase000"));

    // What the keys and the buttons left is still there.
    assert!(folder_there(fixture, "dirty000") && folder_there(fixture, "kept0000"));
}

/// Archive the saved session `id` from the sidebar's own call.
fn archive(cx: &mut HeadlessAppContext, rig: &Rig, id: &'static str) {
    let handle = rig.handle;
    cx.update_window(handle.into(), |_, window, app| {
        rig.shell
            .update(app, |shell, cx| shell.archive_session(id, window, cx));
    })
    .unwrap();
    render(cx, handle);
}

/// The notices of every session open in the window.
fn every_notice(cx: &mut HeadlessAppContext, rig: &Rig) -> Vec<String> {
    cx.update(|cx| {
        let shell = rig.shell.read(cx);
        (0..shell.sessions().count())
            .filter_map(|at| shell.sessions().session(at))
            .flat_map(|session_view| session_view.read(cx).notices.clone())
            .collect()
    })
}

/// A worktree holds sessions, not one: leaving leaves it alone while another
/// session is in it, whether that one is saved (and not archived) or open and
/// not saved yet (the case after `/clear`), and says so; nothing is asked of a
/// worktree another session may have written in. Once the last one leaves, it
/// goes (or asks) as ever.
pub(crate) fn a_worktree_another_session_is_in_is_never_removed(mut cx: HeadlessAppContext) {
    let fixture = fixture("lulu-worktree-shared");
    let clean = agent::worktree::add(&fixture.repo, "shared00").unwrap();
    fixture.save("t-a", "First in it", &clean.folder);
    fixture.save("t-b", "Second in it", &clean.folder);
    let dirty = agent::worktree::add(&fixture.repo, "sharedd0").unwrap();
    std::fs::write(dirty.folder.join("new.txt"), "x").unwrap();
    fixture.save("t-c", "Third in it", &dirty.folder);
    fixture.save("t-d", "Fourth in it", &dirty.folder);
    let rig = fixture.window(&mut cx);
    let handle = rig.handle;
    wait_for(&mut cx, handle, "the four sessions", |cx| {
        cx.update(|cx| rig.shell.read(cx).lists().groups()[0].saved.len() == 4)
    });

    // Two sessions in a clean worktree: archiving one leaves it, said.
    archive(&mut cx, &rig, "t-a");
    wait_for(&mut cx, handle, "the archive", |_| {
        fixture.meta("t-a").is_some_and(|meta| meta.archived)
    });
    wait_for(&mut cx, handle, "the words", |cx| {
        every_notice(cx, &rig).contains(&agent::present::WORKTREE_IN_USE.to_string())
    });
    assert!(fixture.tree_exists("shared00"), "t-b is still in it");
    assert_eq!(asked(&mut cx, &rig), None);
    // The last one out takes it: t-a is archived and so is no one's.
    cx.update(|cx| rig.shell.update(cx, Shell::refresh_groups));
    archive(&mut cx, &rig, "t-b");
    wait_for(&mut cx, handle, "the worktree removed", |_| {
        !fixture.tree_exists("shared00")
    });
    assert!(fixture.branch_exists("shared00"), "the branch is kept");

    // Files not committed with a second session in it: nothing is asked, since
    // they may be that session's; with the last one out, it asks as ever.
    archive(&mut cx, &rig, "t-c");
    wait_for(&mut cx, handle, "the archive", |_| {
        fixture.meta("t-c").is_some_and(|meta| meta.archived)
    });
    assert_eq!(asked(&mut cx, &rig), None, "nothing to ask: t-d is in it");
    assert!(fixture.tree_exists("sharedd0"));
    cx.update(|cx| rig.shell.update(cx, Shell::refresh_groups));
    archive(&mut cx, &rig, "t-d");
    wait_for(&mut cx, handle, "the ask", |cx| asked(cx, &rig).is_some());
    click(&mut cx, handle, "close-ask-no");
    wait_for(&mut cx, handle, "the archive", |_| {
        fixture.meta("t-d").is_some_and(|meta| meta.archived)
    });
    assert!(fixture.tree_exists("sharedd0"), "Keep the files");

    // An open session not saved yet is in it too (`/clear` leaves one): the
    // saved session leaving does not take the worktree from under it.
    press(&mut cx, handle, "alt-cmd-n");
    wait_for(&mut cx, handle, "the session in a worktree", |cx| {
        open_count(cx, &rig) == 2
    });
    let fresh = agent::worktree::list(&fixture.repo)
        .into_iter()
        .find(|tree| tree.name != "sharedd0")
        .unwrap();
    fixture.save("t-x", "Left behind by a clear", &fresh.folder);
    cx.update(|cx| rig.shell.update(cx, Shell::refresh_groups));
    wait_for(&mut cx, handle, "the saved session in the list", |cx| {
        cx.update(|cx| {
            rig.shell.read(cx).lists().groups()[0]
                .saved
                .iter()
                .any(|row| row.id == "t-x")
        })
    });
    archive(&mut cx, &rig, "t-x");
    wait_for(&mut cx, handle, "the archive", |_| {
        fixture.meta("t-x").is_some_and(|meta| meta.archived)
    });
    assert!(
        fresh.folder.exists(),
        "the open session's agent still works in it"
    );
}

/// Archive all done: the worktrees with nothing uncommitted go, the others are
/// kept and counted in a notice of their own, and every branch stays.
pub(crate) fn archive_all_done_removes_the_clean_worktrees_and_counts_the_rest(
    mut cx: HeadlessAppContext,
) {
    let fixture = fixture("lulu-worktree-batch");
    let clean = agent::worktree::add(&fixture.repo, "clean000").unwrap();
    let dirty = agent::worktree::add(&fixture.repo, "dirty000").unwrap();
    std::fs::write(dirty.folder.join("new.txt"), "x").unwrap();
    fixture.save("t-clean", "Clean work", &clean.folder);
    fixture.save("t-dirty", "Dirty work", &dirty.folder);
    let rig = fixture.window(&mut cx);
    let handle = rig.handle;
    wait_for(&mut cx, handle, "both sessions", |cx| {
        cx.update(|cx| rig.shell.read(cx).lists().groups()[0].saved.len() == 2)
    });
    cx.update_window(handle.into(), |_, window, cx| {
        window.right_click(("group", 0_usize), cx);
        window.render_frame(cx);
    })
    .unwrap();
    // Archive all done is the menu's fifth item, after Edit project….
    click(&mut cx, handle, ("menu-item", 4_usize));
    wait_for(&mut cx, handle, "the ask", |cx| asked(cx, &rig).is_some());
    assert_eq!(
        asked(&mut cx, &rig).map(|(title, _)| title).as_deref(),
        Some("Archive 2 sessions?")
    );
    click(&mut cx, handle, "close-ask-yes");
    for id in ["t-clean", "t-dirty"] {
        wait_for(&mut cx, handle, "the archives", |_| {
            fixture.meta(id).is_some_and(|meta| meta.archived)
        });
    }
    wait_for(&mut cx, handle, "the clean worktree removed", |_| {
        !fixture.tree_exists("clean000")
    });
    wait_for(&mut cx, handle, "the count", |cx| {
        every_notice(cx, &rig).contains(&"1 worktree with uncommitted files kept".to_string())
    });
    assert!(fixture.tree_exists("dirty000"), "files not committed stay");
    assert!(fixture.branch_exists("clean000") && fixture.branch_exists("dirty000"));
    assert_eq!(
        asked(&mut cx, &rig),
        None,
        "a batch asks once, not for each"
    );
}

/// A session closed with nothing saved leaves its worktree nobody's: a clean
/// one goes with its branch, one the person put a file in stays and is said.
pub(crate) fn closing_a_session_that_saved_nothing_removes_its_worktree(
    mut cx: HeadlessAppContext,
) {
    let fixture = fixture("lulu-worktree-empty");
    let rig = fixture.window(&mut cx);
    let handle = rig.handle;
    let close_front = |cx: &mut HeadlessAppContext| {
        cx.update_window(handle.into(), |_, window, app| {
            rig.shell.update(app, |shell, cx| {
                let front = shell.sessions().front_index();
                shell.close_session(front, window, cx);
            });
        })
        .unwrap();
        render(cx, handle);
    };

    press(&mut cx, handle, "alt-cmd-n");
    wait_for(&mut cx, handle, "the session in a worktree", |cx| {
        open_count(cx, &rig) == 2
    });
    let made = agent::worktree::list(&fixture.repo).remove(0);
    close_front(&mut cx);
    // The folder goes first and the branch with a second git call after it
    // (`agent::worktree::abandon`): wait for both, not the folder alone.
    wait_for(
        &mut cx,
        handle,
        "the worktree and its empty branch removed",
        |_| !made.folder.exists() && !fixture.branch_exists(&made.name),
    );
    assert_eq!(open_count(&mut cx, &rig), 1);

    press(&mut cx, handle, "alt-cmd-n");
    wait_for(&mut cx, handle, "the second session", |cx| {
        open_count(cx, &rig) == 2
    });
    let touched = agent::worktree::list(&fixture.repo).remove(0);
    std::fs::write(touched.folder.join("mine.txt"), "x").unwrap();
    close_front(&mut cx);
    wait_for(&mut cx, handle, "the words", |cx| {
        every_notice(cx, &rig).contains(&"1 worktree with uncommitted files kept".to_string())
    });
    assert!(touched.folder.exists() && fixture.branch_exists(&touched.name));
}

/// The number of the row that says `title` in the column.
fn row_called(cx: &mut HeadlessAppContext, rig: &Rig, title: &str) -> usize {
    let found = (0..8_usize)
        .find(|at| label_of(cx, rig.handle, ("session", *at)).as_deref() == Some(title));
    assert!(found.is_some(), "no row says {title}");
    found.unwrap_or_default()
}

/// Archive N and Delete N… leave the worktrees as Archive all done does: a
/// clean one is removed, one with files not committed is kept and counted in a
/// notice of its own, a branch stays, and nothing is asked about a worktree.
pub(crate) fn the_selection_leaves_the_worktrees_as_archive_all_done_does(
    mut cx: HeadlessAppContext,
) {
    for deleting in [false, true] {
        let fixture = fixture(if deleting {
            "lulu-worktree-select-delete"
        } else {
            "lulu-worktree-select-archive"
        });
        let clean = agent::worktree::add(&fixture.repo, "clean000").unwrap();
        let dirty = agent::worktree::add(&fixture.repo, "dirty000").unwrap();
        std::fs::write(dirty.folder.join("new.txt"), "x").unwrap();
        fixture.save("t-clean", "Clean work", &clean.folder);
        fixture.save("t-dirty", "Dirty work", &dirty.folder);
        let rig = fixture.window(&mut cx);
        let handle = rig.handle;
        wait_for(&mut cx, handle, "both sessions", |cx| {
            cx.update(|cx| rig.shell.read(cx).lists().groups()[0].saved.len() == 2)
        });
        for title in ["Clean work", "Dirty work"] {
            let at = row_called(&mut cx, &rig, title);
            cmd_click(&mut cx, handle, ("session", at));
        }
        let at = row_called(&mut cx, &rig, "Clean work");
        cx.update_window(handle.into(), |_, window, cx| {
            window.right_click(("session", at), cx);
            window.render_frame(cx);
        })
        .unwrap();
        render(&mut cx, handle);
        let words = cx.update(|cx| rig.shell.read(cx).menus().words());
        if deleting {
            assert_eq!(words, ["Archive 2 sessions", "Delete 2 sessions…"]);
            click(&mut cx, handle, ("menu-item", 1_usize));
            wait_for(&mut cx, handle, "the ask", |cx| asked(cx, &rig).is_some());
            assert_eq!(
                asked(&mut cx, &rig),
                Some((
                    "Delete 2 sessions?".to_string(),
                    "Clean work, Dirty work".to_string()
                ))
            );
            click(&mut cx, handle, "close-ask-yes");
            for id in ["t-clean", "t-dirty"] {
                wait_for(&mut cx, handle, "the deletions", |_| {
                    fixture.meta(id).is_none()
                });
            }
        } else {
            click(&mut cx, handle, ("menu-item", 0_usize));
            for id in ["t-clean", "t-dirty"] {
                wait_for(&mut cx, handle, "the archives", |_| {
                    fixture.meta(id).is_some_and(|meta| meta.archived)
                });
            }
        }
        wait_for(&mut cx, handle, "the clean worktree removed", |_| {
            !fixture.tree_exists("clean000")
        });
        wait_for(&mut cx, handle, "the count", |cx| {
            every_notice(cx, &rig).contains(&"1 worktree with uncommitted files kept".to_string())
        });
        assert!(fixture.tree_exists("dirty000"), "files not committed stay");
        assert!(fixture.branch_exists("clean000") && fixture.branch_exists("dirty000"));
        assert_eq!(
            asked(&mut cx, &rig),
            None,
            "a batch asks once, not for each worktree"
        );
    }
}
