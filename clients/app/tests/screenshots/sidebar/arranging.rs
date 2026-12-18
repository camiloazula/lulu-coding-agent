//! The drag that arranges workspaces, the search, and a menu that stays in the window.

use super::*;

/// The sidebar over real memory: the branch of a worktree, the drag that
/// arranges workspaces and what the window keeps of it, and a
/// search whose words are marked in the quote. In dark it also checks the
/// flows; the board of the search is in both.
pub(crate) fn arranging_and_searching(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let memory = memory();
    let (worktree, repository) = (memory.worktree.clone(), memory.repository.clone());
    let rig = rig(
        &mut cx,
        1440.,
        0,
        true,
        Some(memory.env.clone()),
        |window, cx| {
            vec![
                session(window, cx, &worktree, Some("w-3"), None),
                session(window, cx, &repository, Some("p-2"), None),
            ]
        },
    );
    let handle = rig.handle;
    wait_for(&mut cx, handle, "the lists and the branches", |cx| {
        cx.update(|cx| {
            let shell = rig.shell.read(cx);
            shell.lists().groups().len() == 2
                && shell.lists().groups()[0].saved.len() == 3
                && shell.lists().groups()[1].saved.len() == 2
                && shell
                    .lists()
                    .groups()
                    .iter()
                    .all(|group| group.branch.is_some())
        })
    });
    // A worktree's `.git` is a file; its branch is the one it names, read as
    // the workspace-context capability reads it for every request.
    assert!(worktree.join(".git").is_file());
    let branches: Vec<_> = cx.update(|cx| {
        rig.shell
            .read(cx)
            .lists()
            .groups()
            .iter()
            .map(|group| group.branch.clone())
            .collect()
    });
    assert_eq!(
        branches,
        [Some("feat/sidebar".to_string()), Some("main".to_string())]
    );
    assert_eq!(
        lulu_sdk::capabilities::workspace_context::branch_of(&worktree).as_deref(),
        Some("feat/sidebar"),
        "the same reading the TUI's welcome shows"
    );
    assert!(has(&mut cx, handle, ("branch", 0_usize)), "and it is drawn");

    if dark {
        arrange(&mut cx, &rig, &memory);
    }
    search(&mut cx, &rig, out, dark);
}

/// Dragging a workspace, and what the window keeps. Nothing else is arranged
/// by hand: a session is not dragged, and the window keeps no order of them.
fn arrange(cx: &mut HeadlessAppContext, rig: &Rig, memory: &Memory) {
    // Each workspace's sessions in one list, newest activity first: the open
    // session of a workspace that has not done anything keeps its place (the
    // repository's `p-2` is the oldest), and is one row, not two.
    let before = titles(cx, rig, 5);
    assert_eq!(
        before,
        [
            "Read the gitdir pointer",
            "Count unread turns",
            "Plan the sidebar rail",
            "Refactor the bridge",
            "Headless screenshot flows",
        ]
    );
    a_session_is_not_dragged(cx, rig, &before);
    a_workspace_takes_anothers_place(cx, rig);
    the_order_is_kept(cx, rig, memory);
}

/// Drag `from` onto `to` in the window, and draw it.
fn drag(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    from: (&'static str, usize),
    to: (&'static str, usize),
) {
    cx.update_window(handle.into(), |_, window, cx| {
        window.drag_to(from, to, cx);
        window.render_frame(cx);
    })
    .unwrap();
    render(cx, handle);
}

/// A row dragged onto another, or onto a header, stays where it is, and a
/// click on it still opens its session.
fn a_session_is_not_dragged(cx: &mut HeadlessAppContext, rig: &Rig, before: &[String]) {
    let handle = rig.handle;
    // A row dragged onto another, or onto a header, stays where it is.
    drag(cx, handle, ("session", 2), ("session", 1));
    drag(cx, handle, ("session", 2), ("group", 0));
    drag(cx, handle, ("session", 1), ("session-end", 0));
    assert_eq!(titles(cx, rig, 5), before, "a session is not dragged");
    // The click on the open row still opens its session.
    click(cx, handle, ("session", 0_usize));
    assert_eq!(rig.front(cx), 0, "the open one is in front");
    assert_eq!(titles(cx, rig, 5), before, "and a click moves no row");
}

/// A workspace dragged onto another takes its place, and the sessions open
/// in them keep their agents and their rows.
fn a_workspace_takes_anothers_place(cx: &mut HeadlessAppContext, rig: &Rig) {
    let handle = rig.handle;
    // A workspace dragged onto another takes its place; the sessions open in
    // them keep their agents and their rows.
    let front = cx.update(|cx| rig.shell.read(cx).sessions().front().cloned().unwrap());
    drag(cx, handle, ("group", 1), ("group", 0));
    let names: Vec<_> = cx.update(|cx| {
        rig.shell
            .read(cx)
            .lists()
            .groups()
            .iter()
            .map(|group| group.name.clone())
            .collect()
    });
    assert_eq!(names, ["coco-sidebar-repo", "lulu-sidebar-wt"]);
    assert!(
        cx.update(|cx| rig
            .shell
            .read(cx)
            .lists()
            .groups()
            .iter()
            .all(|group| !group.collapsed)),
        "a drag of a header collapses nothing"
    );
    assert_eq!(
        titles(cx, rig, 5),
        [
            "Refactor the bridge",
            "Headless screenshot flows",
            "Read the gitdir pointer",
            "Count unread turns",
            "Plan the sidebar rail",
        ]
    );
    assert_eq!(
        cx.update(|cx| rig.shell.read(cx).sessions().front().cloned().unwrap()),
        front,
        "the same session is in front"
    );
    click(cx, handle, ("session", 1_usize));
    assert_eq!(
        rig.front(cx),
        1,
        "a click opens the open session its row names, after the move"
    );
}

/// The window keeps the order of the workspaces, and nothing of the
/// sessions; the next launch lists them in that order.
fn the_order_is_kept(cx: &mut HeadlessAppContext, rig: &Rig, memory: &Memory) {
    let handle = rig.handle;
    // Kept: the order of the workspaces, and nothing of the sessions.
    cx.update(|cx| rig.shell.update(cx, Shell::keep_now));
    let state = wait_for_state(cx, handle, &memory.state, |state| {
        state.workspaces == [memory.repository.clone(), memory.worktree.clone()]
    });
    let text = std::fs::read_to_string(&memory.state).unwrap();
    assert!(
        !text.contains("order") && !text.contains("show_all"),
        "the file keeps neither: {text}"
    );

    // The next launch lists them in that order.
    let lulu = memory.worktree.clone();
    let coco = memory.repository.clone();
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
                        ("w-2", "Count unread turns", "2m ago"),
                        ("w-1", "Plan the sidebar rail", "3m ago"),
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
    render(cx, reopened);
    let again = again.unwrap();
    let kept_names: Vec<_> = cx.update(|cx| {
        again
            .read(cx)
            .lists()
            .groups()
            .iter()
            .map(|group| group.name.clone())
            .collect()
    });
    assert_eq!(kept_names, ["coco-sidebar-repo", "lulu-sidebar-wt"]);
    let again_rig = Rig {
        handle: reopened,
        shell: again,
        sessions: Vec::new(),
        record: Rc::default(),
    };
    assert_eq!(
        titles(cx, &again_rig, 4),
        [
            "Headless",
            "Read the gitdir pointer",
            "Count unread turns",
            "Plan the sidebar rail"
        ],
        "the workspaces as they were left"
    );
}

/// A row menu open at the foot of the window, where it only just fits, when
/// the text size grows under it: the menu is taller, and is drawn inside the
/// window all the same, not past its edge.
pub(crate) fn an_open_menu_stays_in_the_window_when_the_text_grows(mut cx: HeadlessAppContext) {
    let rig = design_rig(&mut cx);
    let handle = rig.handle;
    let window = cx
        .update_window(handle.into(), |_, window, _| window.bounds().size)
        .unwrap();
    cx.update_window(handle.into(), |_, window, cx| {
        rig.shell.update(cx, |shell, cx| {
            // The pointer is at the window's foot: the menu is pushed up.
            let foot = gpui_kit::point(px(300.), window.bounds().size.height - px(4.));
            shell.open_group_menu(0, Some(foot), window, cx);
        });
    })
    .unwrap();
    render(&mut cx, handle);
    let sheet = bounds_of(&mut cx, handle, "row-menu");
    // The menu keeps 8 px from the window's edge, less its 2 px of border,
    // which its height does not count.
    assert!(
        sheet.bottom() <= window.height - px(4.),
        "the menu fits at 14: {sheet:?} in {window:?}"
    );
    assert!(
        sheet.bottom() >= window.height - px(10.),
        "the menu is pushed up to the window's edge: {sheet:?} in {window:?}"
    );

    cx.update(|cx| {
        let look = lulu_app::theme::look(cx)
            .clone()
            .with_size(lulu_app::theme::TextSize::MAX);
        lulu_app::theme::apply(look, None, cx);
        cx.refresh_windows();
    });
    render(&mut cx, handle);
    render(&mut cx, handle);
    let large = bounds_of(&mut cx, handle, "row-menu");
    assert!(
        large.size.height > sheet.size.height,
        "the menu is taller at 17: {sheet:?} then {large:?}"
    );
    assert!(
        large.bottom() <= window.height - px(4.),
        "the open menu is still inside the window at 17: {large:?} in {window:?}"
    );
    // It is wider too: every item's words, `New session in a worktree` the
    // longest, stay inside the sheet at the largest text size.
    assert!(
        large.size.width > sheet.size.width,
        "the menu is wider at 17: {sheet:?} then {large:?}"
    );
    let count = cx.update(|cx| rig.shell.read(cx).menus().words().len());
    assert!(count > 0);
    for at in 0..count {
        let words = bounds_of(&mut cx, handle, ("menu-words", at));
        // The sheet's border (1) and padding (5) and the item's padding (9).
        assert!(
            words.right() <= large.right() - px(14.5),
            "item {at}'s words fit inside the menu at 17: {words:?} in {large:?}"
        );
    }

    // A menu hung from a row's `…` by its right edge keeps that edge on the
    // button when the text grows under it: it widens to the left.
    let sized = |cx: &mut HeadlessAppContext, size| {
        cx.update(|cx| {
            let look = lulu_app::theme::look(cx).clone().with_size(size);
            lulu_app::theme::apply(look, None, cx);
            cx.refresh_windows();
        });
        render(cx, handle);
        render(cx, handle);
    };
    sized(&mut cx, lulu_app::theme::TextSize::DEFAULT);
    cx.update_window(handle.into(), |_, window, cx| {
        rig.shell.update(cx, |shell, cx| {
            shell.close_menu(cx);
            shell.open_menu_of("s-c1", window, cx);
        });
    })
    .unwrap();
    render(&mut cx, handle);
    let hung = bounds_of(&mut cx, handle, "row-menu");
    sized(&mut cx, lulu_app::theme::TextSize::MAX);
    let grown = bounds_of(&mut cx, handle, "row-menu");
    assert!(
        grown.size.width > hung.size.width,
        "wider at 17: {hung:?} then {grown:?}"
    );
    assert!(
        (grown.right() - hung.right()).abs() < px(0.5),
        "its right edge stays on the button: {hung:?} then {grown:?}"
    );
}
