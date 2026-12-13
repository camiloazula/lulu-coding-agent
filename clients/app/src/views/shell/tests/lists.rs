//! Pins of the workspaces' lists: the places of the open sessions as
//! workspaces move and close, which reads of the lists land, and what the
//! window keeps between launches.

use gpui::TestAppContext;

use super::{env_in, settle, window_of, window_with, Opened};
use crate::directory::{GroupBy, View};
use crate::views::Tab;
use crate::window_state::WindowState;

/// The workspace each open session is listed under, by its place.
fn places(opened: &Opened, cx: &mut TestAppContext) -> Vec<usize> {
    opened.read(cx, |shell, _| {
        shell.sessions.open.iter().map(|slot| slot.group).collect()
    })
}

#[gpui::test]
fn closing_a_workspace_moves_the_places_of_the_sessions_after_it(cx: &mut TestAppContext) {
    let opened = window_of(
        cx,
        &[&[], &[], &[]],
        &[(0, None), (1, None), (2, None), (1, None)],
    );
    assert_eq!(places(&opened, cx), [0, 1, 2, 1]);
    // The first workspace dragged to the end: the others move up.
    opened.update(cx, |shell, _, cx| shell.move_workspace(0, 2, cx));
    assert_eq!(places(&opened, cx), [2, 0, 1, 0]);
    let paths = |cx: &mut TestAppContext| {
        opened.read(cx, |shell, _| {
            shell
                .lists()
                .groups()
                .iter()
                .map(|group| group.path.clone())
                .collect::<Vec<_>>()
        })
    };
    let folders = &opened.folders;
    assert_eq!(
        paths(cx),
        [folders[1].clone(), folders[2].clone(), folders[0].clone()]
    );
    // The second workspace, now first, closes with its two sessions: the
    // places after it move up by one.
    opened.update(cx, |shell, window, cx| shell.close_workspace(0, window, cx));
    assert_eq!(opened.open(cx), [0, 2]);
    assert_eq!(places(&opened, cx), [1, 0]);
    assert_eq!(paths(cx), [folders[2].clone(), folders[0].clone()]);
    let key = crate::directory::resolve(&folders[1]);
    assert_eq!(
        opened.read(cx, |shell, _| shell.sessions.closes_of(&key)),
        1
    );
}

#[gpui::test]
fn a_read_issued_before_a_change_does_not_land(cx: &mut TestAppContext) {
    let opened = window_of(cx, &[&[("s1", "One")]], &[(0, None)]);
    let folder = opened.folders[0].clone();
    let ids = ["s1".to_string()];
    opened.update(cx, |shell, _, _| {
        let before = shell.lists.fence().issue();
        shell.lists.begin_change(&ids);
        assert!(
            shell.lists.moving().contains("s1"),
            "on its way between the lists"
        );
        let during = shell.lists.fence().issue();
        shell.lists.end_change(&ids);
        assert!(shell.lists.moving().is_empty());
        let after = shell.lists.fence().issue();
        assert!(!shell.lists.fence().lands(before, &folder, false));
        assert!(!shell.lists.fence().lands(during, &folder, false));
        assert!(shell.lists.fence().lands(after, &folder, false));
        // A read issued before one that landed does not land over it, on the
        // same list; the archived list is another.
        let newer = shell.lists.fence().issue();
        let newest = shell.lists.fence().issue();
        assert!(shell.lists.fence().lands(newest, &folder, false));
        assert!(!shell.lists.fence().lands(newer, &folder, false));
        assert!(shell.lists.fence().lands(newer, &folder, true));
    });
}

#[gpui::test]
fn the_window_keeps_what_keep_now_writes(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap();
    let env = env_in(home.path());
    let opened = window_with(cx, home, Some(env), &[&[]], &[(0, None)]);
    let folder = opened.folders[0].clone();
    let kept = opened.update(cx, |shell, window, cx| {
        shell.set_collapsed(0, true, cx);
        shell.set_pinned_collapsed(true, cx);
        shell.show_view(View::Time, window, cx);
        shell.set_sidebar_drag_width(300., 1_000., cx);
        shell.dock.toggle();
        shell.keep_now(cx);
        shell.keeper.kept().clone()
    });
    assert_eq!(
        kept,
        WindowState {
            size: kept.size,
            pane_width: Some(crate::views::pane::WIDTH),
            pane_open: false,
            pane_tab: Tab::Steps,
            sidebar_hidden: true,
            sidebar_width: Some(300.),
            workspaces: vec![folder.clone()],
            collapsed: vec![folder],
            pinned_collapsed: true,
            group_by: GroupBy::Time,
        }
    );
    // Written off the window's thread, to the same.
    let path = opened.home().join(crate::window_state::FILE);
    let start = std::time::Instant::now();
    while WindowState::load(&path) != kept {
        assert!(
            start.elapsed() < std::time::Duration::from_secs(5),
            "the file"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
        settle(cx);
    }
}
