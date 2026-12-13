//! Pins of the workspaces' lists: the places of the open sessions as
//! workspaces move and close, which reads of the lists land, and what the
//! window keeps between launches.

use std::sync::Arc;

use gpui::{AppContext as _, TestAppContext};

use super::{settle, window_of, Opened};
use crate::directory::{GroupBy, View};
use crate::views::shell::{Env, Shell};
use crate::views::Tab;
use crate::window_state::WindowState;

/// The workspace each open session is listed under, by its place.
fn places(opened: &Opened, cx: &mut TestAppContext) -> Vec<usize> {
    opened.read(cx, |shell, _| {
        shell.open.iter().map(|slot| slot.group).collect()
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
    assert_eq!(opened.read(cx, |shell, _| shell.closes_of(&key)), 1);
}

#[gpui::test]
fn a_read_issued_before_a_change_does_not_land(cx: &mut TestAppContext) {
    let opened = window_of(cx, &[&[("s1", "One")]], &[(0, None)]);
    let folder = opened.folders[0].clone();
    let ids = ["s1".to_string()];
    opened.update(cx, |shell, _, _| {
        let before = shell.fence.issue();
        shell.begin_change(&ids);
        assert!(shell.moving.contains("s1"), "on its way between the lists");
        let during = shell.fence.issue();
        shell.end_change(&ids);
        assert!(shell.moving.is_empty());
        let after = shell.fence.issue();
        assert!(!shell.fence.lands(before, &folder, false));
        assert!(!shell.fence.lands(during, &folder, false));
        assert!(shell.fence.lands(after, &folder, false));
        // A read issued before one that landed does not land over it, on the
        // same list; the archived list is another.
        let newer = shell.fence.issue();
        let newest = shell.fence.issue();
        assert!(shell.fence.lands(newest, &folder, false));
        assert!(!shell.fence.lands(newer, &folder, false));
        assert!(shell.fence.lands(newer, &folder, true));
    });
}

#[gpui::test]
fn the_window_keeps_what_keep_now_writes(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap();
    let state_path = home.path().join(crate::window_state::FILE);
    let folder = home.path().join("alpha");
    std::fs::create_dir_all(&folder).unwrap();
    cx.update(|cx| {
        gpui_kit::init(cx);
        crate::theme::install(cx);
    });
    let bridge = crate::bridge::Bridge::new().unwrap();
    let memory = Arc::new(capability_memory::MemoryCapability::with_file_backend(
        home.path().join("sessions"),
    ));
    let saver = Arc::new(crate::settings::Saver::new(
        agent::Config::default(),
        agent::Config::default(),
        agent::config_writer::ConfigWriter::new(home.path().join("config.yaml")),
    ));
    let fleet = crate::fleet::Fleet::new(
        Arc::clone(&memory),
        capability_mcp::register(),
        Arc::clone(&saver),
        agent::StorageDirs::at(home.path()),
        &folder,
    );
    let env = Env {
        fleet,
        bridge,
        memory: memory.handle(),
        saver,
        state_path: Some(state_path),
    };
    let window = cx.add_window(|window, cx| {
        let mut shell = Shell::new(Some(env), WindowState::default(), window, cx);
        shell.hold_clock_still();
        let ws = cx.new(|cx| {
            let mut ws = crate::views::Workspace::new(
                None,
                None,
                super::facts(),
                folder.clone(),
                window,
                cx,
            );
            ws.hold_clock_still();
            ws
        });
        shell.adopt(ws, folder.clone(), window, cx);
        shell
    });
    settle(cx);
    window
        .update(cx, |shell, window, cx| {
            shell.set_collapsed(0, true, cx);
            shell.set_pinned_collapsed(true, cx);
            shell.show_view(View::Time, window, cx);
            shell.set_sidebar_drag_width(300., 1_000., cx);
            shell.toggle_sidebar();
            shell.keep_now(cx);
        })
        .unwrap();
    let kept = window.update(cx, |shell, _, _| shell.kept.clone()).unwrap();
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
    settle(cx);
}
