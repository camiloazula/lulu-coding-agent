//! A session in a worktree: listed under its workspace, started in its own, opened again.

use super::*;

// -- a scripted window ------------------------------------------------------------

/// The titles and metas of the sidebar's rows, in order, as far as `count`.
fn rows(cx: &mut HeadlessAppContext, rig: &Rig, count: usize) -> Vec<(String, String)> {
    (0..count).map(|at| rig.row(cx, at)).collect()
}

/// A session that ran in a worktree is listed under its workspace with the git
/// icon of its own folder in its slot (a state that needs you wins the slot,
/// a running one does not) and its whole branch after the state or the time in
/// its tooltip, not as a workspace of its own; the strip shows its branch while
/// the workspace's header keeps the folder's.
pub(crate) fn a_worktree_session_is_listed_under_its_workspace(mut cx: HeadlessAppContext) {
    let lulu = crate::boards::repo();
    let _ = folder("coco-mcp-inspector");
    let tree = lulu.join(".lulu/worktrees/ab12cd34");
    std::fs::create_dir_all(&tree).unwrap();
    let rig = rig(&mut cx, 1440., 0, true, None, |window, cx| {
        vec![
            session(window, cx, &lulu, Some("s-run"), None),
            session(window, cx, &tree, Some("s-tree"), None),
        ]
    });
    let handle = rig.handle;
    let mut list = saved(&[
        ("s-run", "Shell card says esc skip", "5m ago"),
        ("s-tree", "Chips wrap under 760", "2h ago"),
        ("s-1", "Chips take syn_* colours", "yesterday"),
    ]);
    list[1].tree = Some(Tree {
        folder: tree.clone(),
        branch: Some("lulu/chips-wrap".to_string()),
    });
    cx.update(|cx| {
        rig.shell.update(cx, |shell, _| {
            shell.set_saved(&lulu, list, Some("main".into()));
            // The worktree is a clean checkout on its branch.
            shell.set_git(
                &tree,
                Some(agent::worktree::WorktreeStatus {
                    branch: Some("lulu/chips-wrap".to_string()),
                    changed: 0,
                    ahead: 0,
                }),
            );
        });
    });
    render(&mut cx, handle);

    listed_under_its_workspace(&mut cx, &rig, &tree);
    the_strip_names_the_branch(&mut cx, &rig);
    a_turn_and_the_headers_menu(&mut cx, &rig);
}

/// Two workspaces, not three: the worktree's session is the first one's,
/// with the git icon of its folder and its whole branch in the tooltip.
fn listed_under_its_workspace(cx: &mut HeadlessAppContext, rig: &Rig, tree: &Path) {
    let handle = rig.handle;
    // Two workspaces, not three: the worktree's session is the first one's.
    let names: Vec<String> = cx.update(|cx| {
        rig.shell
            .read(cx)
            .lists()
            .groups()
            .iter()
            .map(|group| group.name.clone())
            .collect()
    });
    assert_eq!(names, ["lulu-coding-agent", "coco-mcp-inspector"]);
    assert_eq!(cx.update(|cx| rig.shell.read(cx).sessions().count()), 2);
    let listed = rows(cx, rig, 3);
    assert_eq!(
        listed[1],
        (
            "Chips wrap under 760".to_string(),
            "2h ago · lulu/chips-wrap".to_string()
        ),
        "{listed:?}"
    );
    assert_eq!(listed[0].1, "5m ago", "a session in the folder: the time");
    assert_eq!(listed[2].1, "yesterday");
    // Its slot has the git icon of the worktree's folder, which the others
    // (in the workspace's folder, not read) have not.
    assert!(has(cx, handle, ("session-git", 1_usize)));
    assert!(!has(cx, handle, ("session-git", 0_usize)));
    // The whole branch is in the tooltip, however long.
    cx.update(|cx| {
        rig.shell.update(cx, |shell, cx| {
            shell.set_tree_branch(tree, Some("lulu/a-long-branch-from-a-title".into()), cx);
        });
    });
    render(cx, handle);
    assert_eq!(
        rows(cx, rig, 2)[1].1,
        "2h ago · lulu/a-long-branch-from-a-title"
    );
}

/// The strip names the folder's branch, or the worktree's own, and the
/// workspace, not the worktree's folder.
fn the_strip_names_the_branch(cx: &mut HeadlessAppContext, rig: &Rig) {
    let handle = rig.handle;
    // The strip: the folder's branch for the session in the folder, the
    // worktree's own for the session in it; the header keeps the folder's.
    assert_eq!(
        label_of(cx, handle, "strip-branch").as_deref(),
        Some("main")
    );
    cx.update_window(handle.into(), |_, window, cx| {
        rig.shell
            .update(cx, |shell, cx| shell.switch_to(1, window, cx));
    })
    .unwrap();
    render(cx, handle);
    assert_eq!(
        label_of(cx, handle, "strip-branch").as_deref(),
        Some("lulu/a-long-branch-from-a-title")
    );
    assert_eq!(
        cx.update(|cx| rig.shell.read(cx).lists().groups()[0].branch.clone())
            .as_deref(),
        Some("main"),
        "the workspace's header stays on the folder's branch"
    );
    // The strip names the workspace, not the worktree's folder.
    assert_eq!(
        label_of(cx, handle, "strip-project").as_deref(),
        Some("lulu-coding-agent")
    );
}

/// A turn that runs puts no ring in the slot; the header's menu offers a
/// session in a worktree, without its key.
fn a_turn_and_the_headers_menu(cx: &mut HeadlessAppContext, rig: &Rig) {
    let handle = rig.handle;
    // A turn that runs puts no ring in the slot: the git icon stays, and the
    // tooltip says the state before the branch.
    rig.begin(cx, 1, "wrap the chips");
    assert_eq!(
        rig.row(cx, 0).1,
        "running · lulu/a-long-branch-from-a-title"
    );
    assert!(has(cx, handle, ("session-git", 0_usize)));
    assert!(!has(cx, handle, ("session-state", 0_usize)));
    // The menu of the workspace's header offers a session in a worktree.
    cx.update_window(handle.into(), |_, window, cx| {
        window.right_click(("group", 0_usize), cx);
        window.render_frame(cx);
    })
    .unwrap();
    render(cx, handle);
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
    // The key is not in this menu (it would not fit in the sidebar); the File
    // menu, Help and the palette show it.
    assert!(has(cx, handle, ("menu-item", 1_usize)));
    assert_eq!(
        lulu_app::keymap::for_act(lulu_app::keymap::Act::NewWorktreeSession)
            .map(lulu_app::keymap::Binding::label)
            .as_deref(),
        Some("⌥⌘N")
    );
}

/// The one worktree of `repo`, its name and its folder: a checkout of HEAD
/// on a branch `lulu/<name>`, kept out of the workspace's own status.
fn the_one_worktree(repo: &Path) -> (String, PathBuf) {
    let trees = agent::worktree::list(repo);
    assert_eq!(trees.len(), 1, "{trees:?}");
    let (name, tree) = (trees[0].name.clone(), trees[0].folder.clone());
    assert_eq!(name.len(), 8, "a short id of its own");
    assert_eq!(
        trees[0].branch.as_deref(),
        Some(format!("lulu/{name}").as_str())
    );
    assert!(tree.join("a.txt").is_file(), "a checkout of HEAD");
    assert!(
        std::fs::read_to_string(repo.join(".git/info/exclude"))
            .unwrap()
            .contains(".lulu/"),
        "the worktrees are never untracked files of the workspace"
    );
    assert_eq!(git(repo, &["status", "--porcelain"]), "");
    (name, tree)
}

/// `⌥⌘N` on a real repository: a worktree under `.lulu/worktrees/<name>` on a
/// branch `lulu/<name>`, a session started in it (its folder, its branch on
/// the strip and on its row), listed under the one workspace; a second one
/// beside it, and the two edit the same file apart; the title renames the
/// branch while it has no commit of its own.
pub(crate) fn alt_cmd_n_starts_a_session_in_its_own_worktree(mut cx: HeadlessAppContext) {
    let fixture = fixture("lulu-worktree-repo");
    let rig = fixture.window(&mut cx);
    let handle = rig.handle;
    press(&mut cx, handle, "alt-cmd-n");
    wait_for(&mut cx, handle, "the session in a worktree", |cx| {
        open_count(cx, &rig) == 2
    });

    let (name, tree) = the_one_worktree(&fixture.repo);

    // The new session runs in the worktree and is in front; it is listed under
    // the workspace it was made from, which is still the only one.
    let (front, folder_of_front, groups) = cx.update(|cx| {
        let shell = rig.shell.read(cx);
        (
            shell.sessions().front_index(),
            shell
                .sessions()
                .front()
                .map(|session_view| session_view.read(cx).folder().to_path_buf()),
            shell.lists().groups().len(),
        )
    });
    assert_eq!(front, 1);
    assert_eq!(groups, 1, "a worktree is not a workspace of its own");
    assert_eq!(
        folder_of_front.map(|path| lulu_app::directory::resolve(&path)),
        Some(lulu_app::directory::resolve(&tree)),
        "its io, shell and branch are the worktree's"
    );
    // Its branch is read from the worktree: on the strip and on its row.
    let branch = format!("lulu/{name}");
    wait_for(&mut cx, handle, "the branch on the strip", |cx| {
        label_of(cx, handle, "strip-branch").as_deref() == Some(branch.as_str())
    });
    wait_for(&mut cx, handle, "the branch on its row", |cx| {
        (0..4).any(|at| rig.row(cx, at).1 == format!("now · {branch}"))
    });
    assert_eq!(
        cx.update(|cx| rig.shell.read(cx).lists().groups()[0].branch.clone())
            .as_deref(),
        Some("main"),
        "the header keeps the folder's branch"
    );

    // A second one beside it; each has its own copy of a.txt.
    press(&mut cx, handle, "alt-cmd-n");
    wait_for(&mut cx, handle, "the second worktree", |cx| {
        open_count(cx, &rig) == 3
    });
    let trees = agent::worktree::list(&fixture.repo);
    assert_eq!(trees.len(), 2, "{trees:?}");
    std::fs::write(trees[0].folder.join("a.txt"), "from the first\n").unwrap();
    std::fs::write(trees[1].folder.join("a.txt"), "from the second\n").unwrap();
    assert_eq!(
        std::fs::read_to_string(fixture.repo.join("a.txt")).unwrap(),
        "one\n"
    );
    assert_eq!(
        std::fs::read_to_string(trees[0].folder.join("a.txt")).unwrap(),
        "from the first\n"
    );
    git(&trees[0].folder, &["checkout", "--", "a.txt"]);
    git(&trees[1].folder, &["checkout", "--", "a.txt"]);

    // Titled, the branch is named from the title while it may be: the session
    // is saved in its worktree first, as its first message would.
    let second = trees[1].clone();
    fixture.save("tree-1", "wrap the chips", &second.folder);
    cx.update(|cx| rig.shell.update(cx, Shell::refresh_groups));
    wait_for(&mut cx, handle, "the saved session in the list", |cx| {
        cx.update(|cx| {
            let shell = rig.shell.read(cx);
            shell.lists().groups().len() == 1 && shell.lists().groups()[0].saved.len() == 1
        })
    });
    cx.update(|cx| {
        rig.shell.update(cx, |shell, cx| {
            shell.save_title("tree-1", "Chips wrap under 760", cx);
        });
    });
    let renamed = "lulu/chips-wrap-under-760";
    wait_for(&mut cx, handle, "the branch renamed", |_| {
        git(&second.folder, &["branch", "--show-current"]) == renamed
    });
    wait_for(&mut cx, handle, "the row says the new branch", |cx| {
        (0..5).any(|at| {
            let (title, meta) = rig.row(cx, at);
            title == "Chips wrap under 760" && meta.ends_with(&format!(" · {renamed}"))
        })
    });
    assert_eq!(
        git(
            &fixture.repo,
            &["branch", "--list", "--format=%(refname:short)", renamed]
        ),
        renamed,
        "the branch is the workspace's repository's"
    );
    // With a commit of its own it keeps its name through the next title.
    git(
        &second.folder,
        &["commit", "-q", "--allow-empty", "-m", "work"],
    );
    cx.update(|cx| {
        rig.shell.update(cx, |shell, cx| {
            shell.save_title("tree-1", "Another name", cx);
        });
    });
    wait_for(&mut cx, handle, "the title", |_| {
        fixture
            .meta("tree-1")
            .and_then(|meta| meta.title)
            .as_deref()
            == Some("Another name")
    });
    assert_eq!(git(&second.folder, &["branch", "--show-current"]), renamed);
}

/// Outside a repository the ask is refused with a notice: no session, no
/// folder, no model call.
pub(crate) fn outside_a_repository_the_ask_is_refused(mut cx: HeadlessAppContext) {
    let fixture = fixture("lulu-worktree-plain");
    // Not a repository: the fixture's, undone.
    std::fs::remove_dir_all(fixture.repo.join(".git")).unwrap();
    let rig = fixture.window(&mut cx);
    let handle = rig.handle;
    press(&mut cx, handle, "alt-cmd-n");
    wait_for(&mut cx, handle, "the refusal", |cx| {
        notices(cx, &rig, 0).contains(&agent::present::WORKTREE_NOT_A_REPOSITORY.to_string())
    });
    assert_eq!(open_count(&mut cx, &rig), 1);
    assert!(!fixture.repo.join(".lulu").exists());
}

/// A saved session whose worktree folder is gone says so in a notice when it
/// is opened and runs in the workspace's folder; one whose worktree is there
/// runs in it, with its branch on the strip.
pub(crate) fn opening_a_saved_session_in_a_worktree(mut cx: HeadlessAppContext) {
    let fixture = fixture("lulu-worktree-opening");
    let live = agent::worktree::add(&fixture.repo, "live0000").unwrap();
    let gone = agent::worktree::folder_of(&fixture.repo, "gone0000");
    fixture.save("t-live", "Live work", &live.folder);
    fixture.save("t-gone", "Gone work", &gone);
    let rig = fixture.window(&mut cx);
    let handle = rig.handle;
    wait_for(&mut cx, handle, "both in the workspace's list", |cx| {
        cx.update(|cx| {
            let shell = rig.shell.read(cx);
            shell.lists().groups().len() == 1
                && shell.lists().groups()[0]
                    .saved
                    .iter()
                    .all(|row| row.tree.is_some())
                && shell.lists().groups()[0].saved.len() == 2
        })
    });
    let open = |cx: &mut HeadlessAppContext, id: &'static str| {
        cx.update_window(handle.into(), |_, window, app| {
            rig.shell
                .update(app, |shell, cx| shell.open_session(id, None, window, cx));
        })
        .unwrap();
        render(cx, handle);
    };

    open(&mut cx, "t-live");
    wait_for(&mut cx, handle, "the session in its worktree", |cx| {
        open_count(cx, &rig) == 2
    });
    let folder_of_front = cx.update(|cx| {
        rig.shell
            .read(cx)
            .sessions()
            .front()
            .map(|session_view| lulu_app::directory::resolve(session_view.read(cx).folder()))
    });
    assert_eq!(
        folder_of_front,
        Some(lulu_app::directory::resolve(&live.folder))
    );
    wait_for(&mut cx, handle, "its branch on the strip", |cx| {
        label_of(cx, handle, "strip-branch").as_deref() == Some("lulu/live0000")
    });
    assert!(notices(&mut cx, &rig, 1).is_empty(), "nothing is wrong");

    open(&mut cx, "t-gone");
    wait_for(&mut cx, handle, "the session opened", |cx| {
        open_count(cx, &rig) == 3
    });
    let said = agent::present::worktree_gone(&gone.to_string_lossy());
    assert_eq!(notices(&mut cx, &rig, 2), [said]);
    let folder_of_front = cx.update(|cx| {
        rig.shell
            .read(cx)
            .sessions()
            .front()
            .map(|session_view| lulu_app::directory::resolve(session_view.read(cx).folder()))
    });
    assert_eq!(
        folder_of_front,
        Some(lulu_app::directory::resolve(&fixture.repo)),
        "it runs in the workspace's folder"
    );
    assert_eq!(
        cx.update(|cx| rig.shell.read(cx).lists().groups().len()),
        1,
        "and no workspace of the gone worktree appears"
    );
}
