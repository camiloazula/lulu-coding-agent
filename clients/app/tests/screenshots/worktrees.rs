//! A session in a worktree (`app.md` §7, §13), headless: its row and strip in
//! a scripted window, then the flows on a real repository and real memory:
//! `⌥⌘N` makes a worktree and starts a session in it, the session is listed
//! under its workspace and not as a workspace of its own, a title renames its
//! branch, archiving or deleting it asks only when the worktree has files not
//! committed, and a saved session whose worktree is gone says so and runs in
//! the workspace's folder.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::component::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{HeadlessAppContext, WindowHandle};
use lulu_app::bridge::Bridge;
use lulu_app::sessions::Tree;
use lulu_app::settings::Saver;
use lulu_app::views::{Env, Shell};

use super::boards::has;
use super::cards::{click, cmd_click, press, render, wait_for};
use super::sessions::{folder, rig, saved, session, Rig};

/// The text of the element `id`: its accessible label.
fn label_of(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    id: impl Into<gpui_kit::ElementId>,
) -> Option<String> {
    let id = id.into();
    cx.update_window(handle.into(), |_, window, _| {
        window
            .try_find(id)
            .and_then(|found| found.label().map(ToString::to_string))
    })
    .unwrap()
}

/// `git` in `dir`, which must succeed; what it printed.
pub(crate) fn git(dir: &Path, args: &[&str]) -> String {
    let output = std::process::Command::new("git")
        .current_dir(dir)
        .args(["-c", "user.email=t@example.com", "-c", "user.name=T"])
        .args(["-c", "commit.gpgsign=false"])
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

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
#[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
pub(crate) fn a_worktree_session_is_listed_under_its_workspace(mut cx: HeadlessAppContext) {
    let lulu = super::boards::repo();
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
                Some(agent::worktree::Status {
                    branch: Some("lulu/chips-wrap".to_string()),
                    changed: 0,
                    ahead: 0,
                }),
            );
        });
    });
    render(&mut cx, handle);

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
    let listed = rows(&mut cx, &rig, 3);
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
    assert!(has(&mut cx, handle, ("session-git", 1_usize)));
    assert!(!has(&mut cx, handle, ("session-git", 0_usize)));
    // The whole branch is in the tooltip, however long.
    cx.update(|cx| {
        rig.shell.update(cx, |shell, cx| {
            shell.set_tree_branch(&tree, Some("lulu/a-long-branch-from-a-title".into()), cx);
        });
    });
    render(&mut cx, handle);
    assert_eq!(
        rows(&mut cx, &rig, 2)[1].1,
        "2h ago · lulu/a-long-branch-from-a-title"
    );

    // The strip: the folder's branch for the session in the folder, the
    // worktree's own for the session in it; the header keeps the folder's.
    assert_eq!(
        label_of(&mut cx, handle, "strip-branch").as_deref(),
        Some("main")
    );
    cx.update_window(handle.into(), |_, window, cx| {
        rig.shell
            .update(cx, |shell, cx| shell.switch_to(1, window, cx));
    })
    .unwrap();
    render(&mut cx, handle);
    assert_eq!(
        label_of(&mut cx, handle, "strip-branch").as_deref(),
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
        label_of(&mut cx, handle, "strip-project").as_deref(),
        Some("lulu-coding-agent")
    );

    // A turn that runs puts no ring in the slot: the git icon stays, and the
    // tooltip says the state before the branch.
    rig.begin(&mut cx, 1, "wrap the chips");
    assert_eq!(
        rig.row(&mut cx, 0).1,
        "running · lulu/a-long-branch-from-a-title"
    );
    assert!(has(&mut cx, handle, ("session-git", 0_usize)));
    assert!(!has(&mut cx, handle, ("session-state", 0_usize)));
    // The menu of the workspace's header offers a session in a worktree.
    cx.update_window(handle.into(), |_, window, cx| {
        window.right_click(("group", 0_usize), cx);
        window.render_frame(cx);
    })
    .unwrap();
    render(&mut cx, handle);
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
    assert!(has(&mut cx, handle, ("menu-item", 1_usize)));
    assert_eq!(
        lulu_app::keymap::for_act(lulu_app::keymap::Act::NewWorktreeSession)
            .map(lulu_app::keymap::Binding::label)
            .as_deref(),
        Some("⌥⌘N")
    );
}

// -- a real repository -------------------------------------------------------------

/// A real repository, a store, and the window's environment over them.
pub(crate) struct Fixture {
    pub(crate) env: Env,
    pub(crate) repo: PathBuf,
    _store: tempfile::TempDir,
}

pub(crate) fn fixture(name: &str) -> Fixture {
    let repo = folder(name);
    git(&repo, &["init", "-q", "-b", "main"]);
    std::fs::write(repo.join("a.txt"), "one\n").unwrap();
    git(&repo, &["add", "a.txt"]);
    git(&repo, &["commit", "-q", "-m", "one"]);
    let store = tempfile::tempdir().unwrap();
    let capability = Arc::new(capability_memory::MemoryCapability::with_file_backend(
        store.path().join("sessions"),
    ));
    let memory = capability.handle();
    let saver = Arc::new(Saver::new(
        agent::Config::default(),
        agent::Config::default(),
        agent::config_writer::ConfigWriter::new(store.path().join("config.yaml")),
    ));
    let fleet = lulu_app::fleet::Fleet::new(
        capability,
        capability_mcp::register(),
        Arc::clone(&saver),
        agent::StorageDirs::at(store.path()),
        &repo,
    );
    Fixture {
        env: Env {
            fleet,
            bridge: Bridge::new().unwrap(),
            memory,
            saver,
            state_path: None,
        },
        repo,
        _store: store,
    }
}

impl Fixture {
    /// Save a session of one exchange in `cwd`, `ago` seconds apart so that
    /// the list is in the order they were saved.
    fn save(&self, id: &str, asked: &str, cwd: &Path) {
        let memory = Arc::clone(&self.env.memory);
        let (id, cwd) = (id.to_string(), cwd.to_string_lossy().into_owned());
        let messages = vec![
            agent::model::Message::user(asked.to_string()),
            agent::model::Message::assistant_text("Done.".to_string()),
        ];
        self.env
            .bridge
            .block_on_for(Duration::from_secs(30), async move {
                // Saved as another process would: nothing is left held.
                let saved = memory.save_transcript(&id, &messages, "fake", &cwd).await;
                memory.let_go_session(&id);
                saved
            })
            .unwrap()
            .unwrap();
        std::thread::sleep(Duration::from_millis(1100));
    }

    /// What the memory capability has for `id`.
    fn meta(&self, id: &str) -> Option<agent::capabilities_core::SessionMeta> {
        let memory = Arc::clone(&self.env.memory);
        let id = id.to_string();
        self.env
            .bridge
            .block_on_for(Duration::from_secs(10), async move {
                memory.session_meta(&id).await
            })
            .unwrap()
    }

    /// A window over the repository with one empty session in it.
    pub(crate) fn window(&self, cx: &mut HeadlessAppContext) -> Rig {
        let repo = self.repo.clone();
        rig(
            cx,
            1440.,
            0,
            true,
            Some(self.env.clone()),
            move |window, app| vec![session(window, app, &repo, None, None)],
        )
    }
}

fn open_count(cx: &mut HeadlessAppContext, rig: &Rig) -> usize {
    cx.update(|cx| rig.shell.read(cx).sessions().count())
}

/// The notices of the open session `at`.
fn notices(cx: &mut HeadlessAppContext, rig: &Rig, at: usize) -> Vec<String> {
    cx.update(|cx| {
        rig.shell
            .read(cx)
            .sessions()
            .session(at)
            .map(|ws| ws.read(cx).notices.clone())
            .unwrap_or_default()
    })
}

/// The ask up, if one is: its title and its words.
fn asked(cx: &mut HeadlessAppContext, rig: &Rig) -> Option<(String, String)> {
    cx.update(|cx| {
        rig.shell
            .read(cx)
            .closing()
            .asked()
            .map(|(title, body)| (title.to_string(), body.to_string()))
    })
}

/// `⌥⌘N` on a real repository: a worktree under `.lulu/worktrees/<name>` on a
/// branch `lulu/<name>`, a session started in it (its folder, its branch on
/// the strip and on its row), listed under the one workspace; a second one
/// beside it, and the two edit the same file apart; the title renames the
/// branch while it has no commit of its own.
pub(crate) fn alt_cmd_n_starts_a_session_in_its_own_worktree(mut cx: HeadlessAppContext) {
    let fx = fixture("lulu-worktree-repo");
    let rig = fx.window(&mut cx);
    let handle = rig.handle;
    press(&mut cx, handle, "alt-cmd-n");
    wait_for(&mut cx, handle, "the session in a worktree", |cx| {
        open_count(cx, &rig) == 2
    });

    let trees = agent::worktree::list(&fx.repo);
    assert_eq!(trees.len(), 1, "{trees:?}");
    let (name, tree) = (trees[0].name.clone(), trees[0].folder.clone());
    assert_eq!(name.len(), 8, "a short id of its own");
    assert_eq!(
        trees[0].branch.as_deref(),
        Some(format!("lulu/{name}").as_str())
    );
    assert!(tree.join("a.txt").is_file(), "a checkout of HEAD");
    assert!(
        std::fs::read_to_string(fx.repo.join(".git/info/exclude"))
            .unwrap()
            .contains(".lulu/"),
        "the worktrees are never untracked files of the workspace"
    );
    assert_eq!(git(&fx.repo, &["status", "--porcelain"]), "");

    // The new session runs in the worktree and is in front; it is listed under
    // the workspace it was made from, which is still the only one.
    let (front, folder_of_front, groups) = cx.update(|cx| {
        let shell = rig.shell.read(cx);
        (
            shell.sessions().front_index(),
            shell
                .sessions()
                .front()
                .map(|ws| ws.read(cx).folder().to_path_buf()),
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
    let trees = agent::worktree::list(&fx.repo);
    assert_eq!(trees.len(), 2, "{trees:?}");
    std::fs::write(trees[0].folder.join("a.txt"), "from the first\n").unwrap();
    std::fs::write(trees[1].folder.join("a.txt"), "from the second\n").unwrap();
    assert_eq!(
        std::fs::read_to_string(fx.repo.join("a.txt")).unwrap(),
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
    fx.save("tree-1", "wrap the chips", &second.folder);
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
            &fx.repo,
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
        fx.meta("tree-1").and_then(|meta| meta.title).as_deref() == Some("Another name")
    });
    assert_eq!(git(&second.folder, &["branch", "--show-current"]), renamed);
}

/// Outside a repository the ask is refused with a notice: no session, no
/// folder, no model call.
pub(crate) fn outside_a_repository_the_ask_is_refused(mut cx: HeadlessAppContext) {
    let fx = fixture("lulu-worktree-plain");
    // Not a repository: the fixture's, undone.
    std::fs::remove_dir_all(fx.repo.join(".git")).unwrap();
    let rig = fx.window(&mut cx);
    let handle = rig.handle;
    press(&mut cx, handle, "alt-cmd-n");
    wait_for(&mut cx, handle, "the refusal", |cx| {
        notices(cx, &rig, 0).contains(&agent::present::WORKTREE_NOT_A_REPOSITORY.to_string())
    });
    assert_eq!(open_count(&mut cx, &rig), 1);
    assert!(!fx.repo.join(".lulu").exists());
}

/// What leaving a session in a worktree asks. A clean worktree is removed
/// without a word, the branch kept; one with files not committed asks once on
/// the Close ask's card, Keep the files or Remove, and the session leaves
/// either way; deleting asks the TUI's question first.
#[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
pub(crate) fn leaving_a_worktree_asks_only_when_files_are_uncommitted(mut cx: HeadlessAppContext) {
    let fx = fixture("lulu-worktree-leaving");
    let mut made = Vec::new();
    for (name, id, asked) in [
        ("clean000", "t-clean", "Clean work"),
        ("kept0000", "t-kept", "Kept work"),
        ("dirty000", "t-dirty", "Dirty work"),
        ("delete00", "t-delete", "Delete work"),
    ] {
        let tree = agent::worktree::add(&fx.repo, name).unwrap();
        fx.save(id, asked, &tree.folder);
        made.push(tree);
    }
    // The last three have a file not committed.
    for tree in &made[1..] {
        std::fs::write(tree.folder.join("new.txt"), "x").unwrap();
    }
    let rig = fx.window(&mut cx);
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
    let folder_there = |name: &str| agent::worktree::folder_of(&fx.repo, name).exists();
    let branch_there =
        |name: &str| !git(&fx.repo, &["branch", "--list", &format!("lulu/{name}")]).is_empty();
    let archive = |cx: &mut HeadlessAppContext, id: &'static str| {
        cx.update_window(handle.into(), |_, window, app| {
            rig.shell
                .update(app, |shell, cx| shell.archive_session(id, window, cx));
        })
        .unwrap();
        render(cx, handle);
    };

    // Clean: no ask, the worktree goes, the branch stays.
    archive(&mut cx, "t-clean");
    wait_for(&mut cx, handle, "the archive", |_| {
        fx.meta("t-clean").is_some_and(|meta| meta.archived)
    });
    wait_for(&mut cx, handle, "the worktree removed", |_| {
        !folder_there("clean000")
    });
    assert_eq!(asked(&mut cx, &rig), None);
    assert!(branch_there("clean000"), "the branch is kept");

    // Not committed: asked once, and the files name themselves.
    archive(&mut cx, "t-kept");
    wait_for(&mut cx, handle, "the ask", |cx| asked(cx, &rig).is_some());
    let (title, body) = asked(&mut cx, &rig).unwrap();
    assert_eq!(title, "Remove the worktree of “Kept work”?");
    assert_eq!(
        body,
        "Uncommitted: new.txt. Remove deletes them; the branch is kept."
    );
    assert_eq!(
        label_of(&mut cx, handle, "close-ask-yes").as_deref(),
        Some("Remove")
    );
    assert_eq!(
        label_of(&mut cx, handle, "close-ask-no").as_deref(),
        Some("Keep the files")
    );
    assert!(
        !fx.meta("t-kept").unwrap().archived,
        "nothing happens until you answer"
    );
    // Keep the files: the session is archived, the folder stays.
    click(&mut cx, handle, "close-ask-no");
    wait_for(&mut cx, handle, "the archive", |_| {
        fx.meta("t-kept").is_some_and(|meta| meta.archived)
    });
    assert_eq!(asked(&mut cx, &rig), None);
    assert!(folder_there("kept0000"), "Keep the files keeps them");
    assert!(branch_there("kept0000"));

    // A close key keeps too (`⏎` and `esc` do the same): a key never removes
    // files.
    archive(&mut cx, "t-dirty");
    wait_for(&mut cx, handle, "the ask", |cx| asked(cx, &rig).is_some());
    press(&mut cx, handle, "cmd-w");
    wait_for(&mut cx, handle, "the archive", |_| {
        fx.meta("t-dirty").is_some_and(|meta| meta.archived)
    });
    assert!(folder_there("dirty000"), "⌘W keeps the files");

    // Remove: the files go with the worktree; the branch stays; it is said.
    cx.update(|cx| rig.shell.update(cx, Shell::refresh_groups));
    wait_for(&mut cx, handle, "the list", |cx| {
        cx.update(|cx| rig.shell.read(cx).lists().groups()[0].saved.len() == 1)
    });
    archive(&mut cx, "t-delete");
    wait_for(&mut cx, handle, "the ask", |cx| asked(cx, &rig).is_some());
    click(&mut cx, handle, "close-ask-yes");
    wait_for(&mut cx, handle, "the worktree removed", |_| {
        !folder_there("delete00")
    });
    assert!(branch_there("delete00"));
    wait_for(&mut cx, handle, "the words", |cx| {
        notices(cx, &rig, 0).contains(&"Removed the worktree; lulu/delete00 is kept.".to_string())
    });
    assert!(fx.meta("t-delete").is_some_and(|meta| meta.archived));

    // Deleting a session in a worktree: the TUI's question first, then the
    // worktree's when it has files not committed.
    let tree = agent::worktree::add(&fx.repo, "erase000").unwrap();
    fx.save("t-erase", "Erase work", &tree.folder);
    std::fs::write(tree.folder.join("new.txt"), "x").unwrap();
    cx.update(|cx| rig.shell.update(cx, Shell::refresh_groups));
    wait_for(&mut cx, handle, "the list", |cx| {
        cx.update(|cx| rig.shell.read(cx).lists().groups()[0].saved.len() == 1)
    });
    cx.update_window(handle.into(), |_, window, app| {
        rig.shell
            .update(app, |shell, cx| shell.delete_session("t-erase", window, cx));
    })
    .unwrap();
    render(&mut cx, handle);
    assert_eq!(
        asked(&mut cx, &rig).map(|(title, _)| title).as_deref(),
        Some("Delete session t-erase?")
    );
    click(&mut cx, handle, "close-ask-yes");
    wait_for(&mut cx, handle, "the worktree's ask", |cx| {
        asked(cx, &rig).is_some_and(|(title, _)| title.starts_with("Remove the worktree"))
    });
    click(&mut cx, handle, "close-ask-yes");
    wait_for(&mut cx, handle, "the session deleted", |_| {
        fx.meta("t-erase").is_none()
    });
    wait_for(&mut cx, handle, "the worktree removed", |_| {
        !folder_there("erase000")
    });
    assert!(branch_there("erase000"));

    // What the keys and the buttons left is still there.
    assert!(folder_there("dirty000") && folder_there("kept0000"));
}

/// A saved session whose worktree folder is gone says so in a notice when it
/// is opened and runs in the workspace's folder; one whose worktree is there
/// runs in it, with its branch on the strip.
pub(crate) fn opening_a_saved_session_in_a_worktree(mut cx: HeadlessAppContext) {
    let fx = fixture("lulu-worktree-opening");
    let live = agent::worktree::add(&fx.repo, "live0000").unwrap();
    let gone = agent::worktree::folder_of(&fx.repo, "gone0000");
    fx.save("t-live", "Live work", &live.folder);
    fx.save("t-gone", "Gone work", &gone);
    let rig = fx.window(&mut cx);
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
            .map(|ws| lulu_app::directory::resolve(ws.read(cx).folder()))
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
            .map(|ws| lulu_app::directory::resolve(ws.read(cx).folder()))
    });
    assert_eq!(
        folder_of_front,
        Some(lulu_app::directory::resolve(&fx.repo)),
        "it runs in the workspace's folder"
    );
    assert_eq!(
        cx.update(|cx| rig.shell.read(cx).lists().groups().len()),
        1,
        "and no workspace of the gone worktree appears"
    );
}

// -- the worktree is the unit --------------------------------------------------------

impl Fixture {
    fn tree_exists(&self, name: &str) -> bool {
        agent::worktree::folder_of(&self.repo, name).exists()
    }

    fn branch_exists(&self, name: &str) -> bool {
        !git(&self.repo, &["branch", "--list", &format!("lulu/{name}")]).is_empty()
    }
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
            .flat_map(|ws| ws.read(cx).notices.clone())
            .collect()
    })
}

/// A worktree holds sessions, not one: leaving leaves it alone while another
/// session is in it, whether that one is saved (and not archived) or open and
/// not saved yet (the case after `/clear`), and says so; nothing is asked of a
/// worktree another session may have written in. Once the last one leaves, it
/// goes (or asks) as ever.
pub(crate) fn a_worktree_another_session_is_in_is_never_removed(mut cx: HeadlessAppContext) {
    let fx = fixture("lulu-worktree-shared");
    let clean = agent::worktree::add(&fx.repo, "shared00").unwrap();
    fx.save("t-a", "First in it", &clean.folder);
    fx.save("t-b", "Second in it", &clean.folder);
    let dirty = agent::worktree::add(&fx.repo, "sharedd0").unwrap();
    std::fs::write(dirty.folder.join("new.txt"), "x").unwrap();
    fx.save("t-c", "Third in it", &dirty.folder);
    fx.save("t-d", "Fourth in it", &dirty.folder);
    let rig = fx.window(&mut cx);
    let handle = rig.handle;
    wait_for(&mut cx, handle, "the four sessions", |cx| {
        cx.update(|cx| rig.shell.read(cx).lists().groups()[0].saved.len() == 4)
    });

    // Two sessions in a clean worktree: archiving one leaves it, said.
    archive(&mut cx, &rig, "t-a");
    wait_for(&mut cx, handle, "the archive", |_| {
        fx.meta("t-a").is_some_and(|meta| meta.archived)
    });
    wait_for(&mut cx, handle, "the words", |cx| {
        every_notice(cx, &rig).contains(&agent::present::WORKTREE_IN_USE.to_string())
    });
    assert!(fx.tree_exists("shared00"), "t-b is still in it");
    assert_eq!(asked(&mut cx, &rig), None);
    // The last one out takes it: t-a is archived and so is no one's.
    cx.update(|cx| rig.shell.update(cx, Shell::refresh_groups));
    archive(&mut cx, &rig, "t-b");
    wait_for(&mut cx, handle, "the worktree removed", |_| {
        !fx.tree_exists("shared00")
    });
    assert!(fx.branch_exists("shared00"), "the branch is kept");

    // Files not committed with a second session in it: nothing is asked, since
    // they may be that session's; with the last one out, it asks as ever.
    archive(&mut cx, &rig, "t-c");
    wait_for(&mut cx, handle, "the archive", |_| {
        fx.meta("t-c").is_some_and(|meta| meta.archived)
    });
    assert_eq!(asked(&mut cx, &rig), None, "nothing to ask: t-d is in it");
    assert!(fx.tree_exists("sharedd0"));
    cx.update(|cx| rig.shell.update(cx, Shell::refresh_groups));
    archive(&mut cx, &rig, "t-d");
    wait_for(&mut cx, handle, "the ask", |cx| asked(cx, &rig).is_some());
    click(&mut cx, handle, "close-ask-no");
    wait_for(&mut cx, handle, "the archive", |_| {
        fx.meta("t-d").is_some_and(|meta| meta.archived)
    });
    assert!(fx.tree_exists("sharedd0"), "Keep the files");

    // An open session not saved yet is in it too (`/clear` leaves one): the
    // saved session leaving does not take the worktree from under it.
    press(&mut cx, handle, "alt-cmd-n");
    wait_for(&mut cx, handle, "the session in a worktree", |cx| {
        open_count(cx, &rig) == 2
    });
    let fresh = agent::worktree::list(&fx.repo)
        .into_iter()
        .find(|tree| tree.name != "sharedd0")
        .unwrap();
    fx.save("t-x", "Left behind by a clear", &fresh.folder);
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
        fx.meta("t-x").is_some_and(|meta| meta.archived)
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
    let fx = fixture("lulu-worktree-batch");
    let clean = agent::worktree::add(&fx.repo, "clean000").unwrap();
    let dirty = agent::worktree::add(&fx.repo, "dirty000").unwrap();
    std::fs::write(dirty.folder.join("new.txt"), "x").unwrap();
    fx.save("t-clean", "Clean work", &clean.folder);
    fx.save("t-dirty", "Dirty work", &dirty.folder);
    let rig = fx.window(&mut cx);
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
            fx.meta(id).is_some_and(|meta| meta.archived)
        });
    }
    wait_for(&mut cx, handle, "the clean worktree removed", |_| {
        !fx.tree_exists("clean000")
    });
    wait_for(&mut cx, handle, "the count", |cx| {
        every_notice(cx, &rig).contains(&"1 worktree with uncommitted files kept".to_string())
    });
    assert!(fx.tree_exists("dirty000"), "files not committed stay");
    assert!(fx.branch_exists("clean000") && fx.branch_exists("dirty000"));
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
    let fx = fixture("lulu-worktree-empty");
    let rig = fx.window(&mut cx);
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
    let made = agent::worktree::list(&fx.repo).remove(0);
    close_front(&mut cx);
    // The folder goes first and the branch with a second git call after it
    // (`agent::worktree::abandon`): wait for both, not the folder alone.
    wait_for(
        &mut cx,
        handle,
        "the worktree and its empty branch removed",
        |_| !made.folder.exists() && !fx.branch_exists(&made.name),
    );
    assert_eq!(open_count(&mut cx, &rig), 1);

    press(&mut cx, handle, "alt-cmd-n");
    wait_for(&mut cx, handle, "the second session", |cx| {
        open_count(cx, &rig) == 2
    });
    let touched = agent::worktree::list(&fx.repo).remove(0);
    std::fs::write(touched.folder.join("mine.txt"), "x").unwrap();
    close_front(&mut cx);
    wait_for(&mut cx, handle, "the words", |cx| {
        every_notice(cx, &rig).contains(&"1 worktree with uncommitted files kept".to_string())
    });
    assert!(touched.folder.exists() && fx.branch_exists(&touched.name));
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
        let fx = fixture(if deleting {
            "lulu-worktree-select-delete"
        } else {
            "lulu-worktree-select-archive"
        });
        let clean = agent::worktree::add(&fx.repo, "clean000").unwrap();
        let dirty = agent::worktree::add(&fx.repo, "dirty000").unwrap();
        std::fs::write(dirty.folder.join("new.txt"), "x").unwrap();
        fx.save("t-clean", "Clean work", &clean.folder);
        fx.save("t-dirty", "Dirty work", &dirty.folder);
        let rig = fx.window(&mut cx);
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
                wait_for(&mut cx, handle, "the deletions", |_| fx.meta(id).is_none());
            }
        } else {
            click(&mut cx, handle, ("menu-item", 0_usize));
            for id in ["t-clean", "t-dirty"] {
                wait_for(&mut cx, handle, "the archives", |_| {
                    fx.meta(id).is_some_and(|meta| meta.archived)
                });
            }
        }
        wait_for(&mut cx, handle, "the clean worktree removed", |_| {
            !fx.tree_exists("clean000")
        });
        wait_for(&mut cx, handle, "the count", |cx| {
            every_notice(cx, &rig).contains(&"1 worktree with uncommitted files kept".to_string())
        });
        assert!(fx.tree_exists("dirty000"), "files not committed stay");
        assert!(fx.branch_exists("clean000") && fx.branch_exists("dirty000"));
        assert_eq!(
            asked(&mut cx, &rig),
            None,
            "a batch asks once, not for each worktree"
        );
    }
}
