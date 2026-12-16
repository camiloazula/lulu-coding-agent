//! The empty session moved to another workspace or worktree, and what a move carries.

use super::*;

/// Choosing another workspace in the menu: on a real repository and store,
/// the empty session goes there with what was typed, the one left behind is
/// closed (no stray `New session`), and Open project… is the `⌘O` act.
pub(crate) fn choosing_another_workspace_moves_the_empty_session(mut cx: HeadlessAppContext) {
    let fixture = fixture("welcome-move");
    let other = folder("welcome-other");
    let rig = fixture.window(&mut cx);
    let handle = rig.handle;
    cx.update(|cx| {
        rig.shell
            .update(cx, |shell, _| shell.set_saved(&other, Vec::new(), None));
    });
    render(&mut cx, handle);
    cx.update_window(handle.into(), |_, window, cx| {
        window.input("fix the strip", cx);
    })
    .unwrap();
    render(&mut cx, handle);
    assert_eq!(
        cx.update(|cx| rig.sessions[0].read(cx).draft(cx)),
        "fix the strip"
    );

    click(&mut cx, handle, "setup-workspace");
    click(&mut cx, handle, row_of(&other));
    wait_for(
        &mut cx,
        handle,
        "the session in the other workspace",
        |cx| {
            cx.update(|cx| {
                let shell = rig.shell.read(cx);
                shell.sessions().count() == 1
                    && shell.sessions().front().is_some_and(|session_view| {
                        session_view.read(cx).folder() == other.as_path()
                    })
            })
        },
    );
    cx.update(|cx| {
        let shell = rig.shell.read(cx);
        let front = shell.sessions().front().unwrap().read(cx);
        assert_eq!(
            front.draft(cx),
            "fix the strip",
            "what was typed went along"
        );
        assert!(front.is_empty() && front.current.is_none());
        assert_eq!(
            shell.sessions().count(),
            1,
            "the empty session left behind is closed"
        );
    });
    // And back: the one in the first workspace is made again, with the text.
    wait_for(&mut cx, handle, "the row in the new place", |cx| {
        has(cx, handle, "setup-workspace")
    });
    click(&mut cx, handle, "setup-workspace");
    click(&mut cx, handle, row_of(&fixture.repo));
    wait_for(
        &mut cx,
        handle,
        "the session back in the repository",
        |cx| {
            cx.update(|cx| {
                let shell = rig.shell.read(cx);
                shell.sessions().count() == 1
                    && shell.sessions().front().is_some_and(|session_view| {
                        session_view.read(cx).folder() == fixture.repo.as_path()
                    })
            })
        },
    );
    assert_eq!(
        cx.update(|cx| rig
            .shell
            .read(cx)
            .sessions()
            .front()
            .unwrap()
            .read(cx)
            .draft(cx)),
        "fix the strip"
    );
}

/// Ticking Worktree: the session goes into a worktree of its own (with
/// what was typed, and no plain empty session left); unticking brings it back
/// to a plain session and the clean worktree, with its branch, is removed.
pub(crate) fn ticking_new_worktree_moves_the_session_into_one_and_back(mut cx: HeadlessAppContext) {
    let fixture = fixture("welcome-tree");
    let rig = fixture.window(&mut cx);
    let handle = rig.handle;
    // The workspace's branch is read off the window's thread.
    wait_for(&mut cx, handle, "the branch", |cx| {
        has(cx, handle, "setup-branch")
    });
    cx.update_window(handle.into(), |_, window, cx| {
        window.input("wrap the chips", cx);
    })
    .unwrap();
    render(&mut cx, handle);

    let in_tree = |cx: &mut HeadlessAppContext, rig: &crate::sessions::Rig| {
        cx.update(|cx| {
            let shell = rig.shell.read(cx);
            shell.sessions().front().is_some_and(|session_view| {
                agent::worktree::of_cwd(session_view.read(cx).folder()).is_some()
            })
        })
    };
    assert!(!in_tree(&mut cx, &rig));
    click(&mut cx, handle, "setup-worktree");
    wait_for(&mut cx, handle, "the session in a worktree", |cx| {
        in_tree(cx, &rig) && cx.update(|cx| rig.shell.read(cx).sessions().count()) == 1
    });
    let trees = agent::worktree::list(&fixture.repo);
    assert_eq!(trees.len(), 1, "{trees:?}");
    assert_eq!(
        cx.update(|cx| rig
            .shell
            .read(cx)
            .sessions()
            .front()
            .unwrap()
            .read(cx)
            .draft(cx)),
        "wrap the chips",
        "what was typed went along"
    );
    wait_for(&mut cx, handle, "the box ticked", |cx| {
        cx.update_window(handle.into(), |_, window, _| {
            window
                .try_find("setup-worktree")
                .and_then(|found| found.selected())
        })
        .unwrap()
            == Some(true)
    });

    click(&mut cx, handle, "setup-worktree");
    wait_for(&mut cx, handle, "the session in the folder again", |cx| {
        !in_tree(cx, &rig) && cx.update(|cx| rig.shell.read(cx).sessions().count()) == 1
    });
    assert_eq!(
        cx.update(|cx| rig
            .shell
            .read(cx)
            .sessions()
            .front()
            .unwrap()
            .read(cx)
            .draft(cx)),
        "wrap the chips"
    );
    // Closing the empty worktree session abandoned its clean worktree, and
    // then its branch (`worktree::abandon` removes one, then deletes the
    // other, so both are waited for).
    wait_for(
        &mut cx,
        handle,
        "the worktree removed, and its branch",
        |_| {
            agent::worktree::list(&fixture.repo).is_empty()
                && git(&fixture.repo, &["branch", "--list", "lulu/*"]).is_empty()
        },
    );
    std::thread::sleep(Duration::from_millis(50));
    cx.settle();
}

/// A folder that is not a repository cannot have a worktree: the box is
/// disabled (a press does nothing, nothing is made).
pub(crate) fn outside_a_repository_the_box_is_disabled(mut cx: HeadlessAppContext) {
    let fixture = fixture("welcome-plain");
    std::fs::remove_dir_all(fixture.repo.join(".git")).unwrap();
    let rig = fixture.window(&mut cx);
    let handle = rig.handle;
    assert!(has(&mut cx, handle, "setup-worktree"), "still drawn");
    click(&mut cx, handle, "setup-worktree");
    std::thread::sleep(Duration::from_millis(300));
    cx.settle();
    render(&mut cx, handle);
    assert_eq!(cx.update(|cx| rig.shell.read(cx).sessions().count()), 1);
    assert!(!fixture.repo.join(".lulu").exists(), "no worktree was made");
}

// -- moving the empty session: what goes along, and when -----------------------

/// The workspaces of a real window: the repository the session is in and
/// `name`, a second one open in the sidebar.
fn with_other(
    cx: &mut HeadlessAppContext,
    name: &str,
    other: &str,
) -> (crate::worktrees::Fixture, crate::sessions::Rig, PathBuf) {
    let fixture = fixture(name);
    let other = folder(other);
    let rig = fixture.window(cx);
    cx.update(|cx| {
        rig.shell
            .update(cx, |shell, _| shell.set_saved(&other, Vec::new(), None));
    });
    render(cx, rig.handle);
    (fixture, rig, other)
}

/// Choose the workspace in `folder` on the setup row's menu.
fn choose(cx: &mut HeadlessAppContext, handle: WindowHandle<Root>, folder: &Path) {
    click(cx, handle, "setup-workspace");
    click(cx, handle, row_of(folder));
}

/// The sessions open, as (folder, draft), in the window's order.
fn sessions_open(
    cx: &mut HeadlessAppContext,
    rig: &crate::sessions::Rig,
) -> Vec<(PathBuf, String)> {
    cx.update(|cx| {
        let shell = rig.shell.read(cx);
        (0..shell.sessions().count())
            .filter_map(|at| shell.sessions().session(at))
            .map(|session_view| {
                (
                    session_view.read(cx).folder().to_path_buf(),
                    session_view.read(cx).draft(cx),
                )
            })
            .collect()
    })
}

/// Wait until the session in front is in `folder`, and what is there then.
fn wait_in(
    cx: &mut HeadlessAppContext,
    rig: &crate::sessions::Rig,
    folder: &Path,
) -> Vec<(PathBuf, String)> {
    wait_for(cx, rig.handle, "the session in the folder", |cx| {
        cx.update(|cx| {
            rig.shell
                .read(cx)
                .sessions()
                .front()
                .is_some_and(|session_view| session_view.read(cx).folder() == folder)
        })
    });
    sessions_open(cx, rig)
}

/// Moving the empty session takes its images and its long pastes along under
/// the chips they had, and the caret ends where the text ends, however many
/// lines it has.
pub(crate) fn a_move_carries_the_images_and_pastes_and_the_caret_goes_to_the_end(
    mut cx: HeadlessAppContext,
) {
    let (_fx, rig, other) = with_other(&mut cx, "welcome-held", "welcome-held-other");
    let handle = rig.handle;
    let dir = tempfile::tempdir().unwrap();
    let shot = dir.path().join("shot.png");
    std::fs::write(
        &shot,
        crate::composer::png(32, 24, |x, y| [x as u8 * 8, y as u8 * 10, 99]),
    )
    .unwrap();
    let log = "error[E0599]: no method named `layout`\n".repeat(30);
    type_in(&mut cx, handle, "look\nat this ");
    cx.update_window(handle.into(), |_, window, cx| {
        rig.sessions[0].update(cx, |session_view, cx| {
            session_view.attach_paths(std::slice::from_ref(&shot), window, cx);
            assert!(
                session_view.paste_text(&log, window, cx),
                "a long paste is held"
            );
        });
    })
    .unwrap();
    render(&mut cx, handle);
    let typed = cx.update(|cx| rig.sessions[0].read(cx).draft(cx));
    assert!(typed.contains("[Image #1]") && typed.contains("[Pasted text #2"));
    for chip in ["attached-1", "pasted-2"] {
        assert!(has(&mut cx, handle, chip), "{chip} is under the text");
    }

    choose(&mut cx, handle, &other);
    let open = wait_in(&mut cx, &rig, &other);
    assert_eq!(open.len(), 1, "the one left behind is closed: {open:?}");
    assert_eq!(open[0].1, typed, "the words went along");
    render(&mut cx, handle);
    for chip in ["attached-1", "pasted-2"] {
        assert!(has(&mut cx, handle, chip), "{chip} went along too");
    }
    // The caret is at the end: what is typed next follows the text.
    type_in(&mut cx, handle, "!");
    assert_eq!(
        sessions_open(&mut cx, &rig)[0].1,
        format!("{typed}!"),
        "the caret is at the end of the text"
    );
}

/// What is typed while the new session is on its way goes along: the text is
/// read when the session is there, not when the move was asked for.
pub(crate) fn text_typed_while_the_start_is_pending_goes_along(mut cx: HeadlessAppContext) {
    let (_fx, rig, other) = with_other(&mut cx, "welcome-late", "welcome-late-other");
    let handle = rig.handle;
    type_in(&mut cx, handle, "fix the");
    choose(&mut cx, handle, &other);
    type_in(&mut cx, handle, " strip");
    let open = wait_in(&mut cx, &rig, &other);
    assert_eq!(open.len(), 1, "{open:?}");
    assert_eq!(open[0].1, "fix the strip", "what was typed meanwhile too");
}

/// A session that has said something while the new one started is left as it
/// is: nothing is taken from it, it is not closed, and the front stays with
/// the person, who is working in it. The new session stays empty beside it.
pub(crate) fn a_session_used_while_the_start_is_pending_is_left_as_it_is(
    mut cx: HeadlessAppContext,
) {
    let (_fx, rig, other) = with_other(&mut cx, "welcome-used", "welcome-used-other");
    let handle = rig.handle;
    type_in(&mut cx, handle, "draft");
    choose(&mut cx, handle, &other);
    cx.update(|cx| {
        rig.sessions[0].update(cx, |session_view, cx| session_view.begin_turn("hello", cx));
    });
    wait_for(&mut cx, handle, "the new session", |cx| {
        cx.update(|cx| rig.shell.read(cx).sessions().count()) == 2
    });
    cx.update(|cx| {
        let shell = rig.shell.read(cx);
        assert_eq!(
            shell.sessions().front(),
            Some(&rig.sessions[0]),
            "the person's session keeps the front"
        );
        let new = shell.sessions().session(1).unwrap().read(cx);
        assert!(new.folder() == other.as_path() && new.is_empty());
        assert_eq!(new.draft(cx), "", "nothing was taken from the used one");
    });
}

/// One move of a session is on its way at a time: while it is, the row is
/// busy (the workspace button opens no menu) and a second move asked of the
/// window is ignored, so no second session starts.
pub(crate) fn one_move_is_on_its_way_at_a_time(mut cx: HeadlessAppContext) {
    let (fixture, rig, other) = with_other(&mut cx, "welcome-once", "welcome-once-other");
    let handle = rig.handle;
    wait_for(&mut cx, handle, "the branch", |cx| {
        has(cx, handle, "setup-branch")
    });
    click(&mut cx, handle, "setup-worktree");
    // Busy: the button does not open its menu...
    click(&mut cx, handle, "setup-workspace");
    assert!(!has(&mut cx, handle, "popover"), "the row is busy");
    // ...and the window ignores a second move of that session.
    let (shell, session_view) = (rig.shell.clone(), rig.sessions[0].clone());
    cx.update_window(handle.into(), |_, window, cx| {
        shell.update(cx, |shell, cx| {
            shell.move_empty(&session_view, other.clone(), false, window, cx);
        });
    })
    .unwrap();
    wait_for(&mut cx, handle, "the session in a worktree", |cx| {
        cx.update(|cx| {
            rig.shell
                .read(cx)
                .sessions()
                .front()
                .is_some_and(|session_view| {
                    agent::worktree::of_cwd(session_view.read(cx).folder()).is_some()
                })
        })
    });
    // Give a second start every chance to land.
    std::thread::sleep(Duration::from_millis(400));
    cx.settle();
    render(&mut cx, handle);
    let open = sessions_open(&mut cx, &rig);
    assert_eq!(open.len(), 1, "no second session came: {open:?}");
    assert_eq!(agent::worktree::list(&fixture.repo).len(), 1);
    // Landed: the row is free again.
    wait_for(&mut cx, handle, "the row free", |cx| {
        cx.update(|cx| {
            rig.shell
                .read(cx)
                .sessions()
                .front()
                .is_some_and(|session_view| session_view.read(cx).draft(cx).is_empty())
        })
    });
    click(&mut cx, handle, "setup-workspace");
    assert!(has(&mut cx, handle, "popover"), "its menu opens again");
}

/// A workspace that has an empty session with a draft of its own keeps it:
/// the move starts a session instead of writing over the draft.
pub(crate) fn an_empty_session_with_a_draft_is_not_reused(mut cx: HeadlessAppContext) {
    let (_fx, rig, other) = with_other(&mut cx, "welcome-draft", "welcome-draft-other");
    let handle = rig.handle;
    cx.update_window(handle.into(), |_, window, cx| {
        rig.shell
            .update(cx, |shell, cx| shell.new_session(other.clone(), window, cx));
    })
    .unwrap();
    wait_in(&mut cx, &rig, &other);
    type_in(&mut cx, handle, "keep me");
    cx.update_window(handle.into(), |_, window, cx| {
        rig.shell
            .update(cx, |shell, cx| shell.switch_to(0, window, cx));
    })
    .unwrap();
    render(&mut cx, handle);
    type_in(&mut cx, handle, "mine");

    choose(&mut cx, handle, &other);
    wait_for(&mut cx, handle, "the move", |cx| {
        sessions_open(cx, &rig)
            .iter()
            .any(|(_, draft)| draft == "mine")
            && cx.update(|cx| rig.shell.read(cx).sessions().count()) == 2
    });
    let mut drafts: Vec<String> = sessions_open(&mut cx, &rig)
        .into_iter()
        .map(|(_, draft)| draft)
        .collect();
    drafts.sort();
    assert_eq!(
        drafts,
        ["keep me", "mine"],
        "the draft was not written over"
    );
}

/// A start already on its way for the place (`⌘N` in it) takes the empty
/// session's words and closes it, as one started for the move would.
pub(crate) fn a_start_already_on_its_way_takes_the_carry(mut cx: HeadlessAppContext) {
    let (_fx, rig, other) = with_other(&mut cx, "welcome-busy", "welcome-busy-other");
    let handle = rig.handle;
    type_in(&mut cx, handle, "carry me");
    cx.update_window(handle.into(), |_, window, cx| {
        rig.shell
            .update(cx, |shell, cx| shell.new_session(other.clone(), window, cx));
    })
    .unwrap();
    choose(&mut cx, handle, &other);
    let open = wait_in(&mut cx, &rig, &other);
    assert_eq!(open.len(), 1, "the empty one is closed: {open:?}");
    assert_eq!(open[0].1, "carry me");
}
