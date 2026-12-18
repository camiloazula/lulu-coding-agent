//! Pins of the menu each row opens, on a window: opened as the pointer and
//! as the key open it, what it lists and disables, which row it is for, and
//! what `↓` and `⏎` choose in it. The items of each kind of target alone are
//! `row_menu/tests.rs`'s; the words of a session's, a workspace's, the view
//! menu and a selection's on a window are `sidebar.rs`'s
//! (`the_menus_list_their_items`).

use gpui::{point, px, AppContext as _, TestAppContext};

use super::{saved, settle, window_of, Opened};
use crate::directory::SidebarList;
use crate::views::shell::row_menu::{MenuRow, SWITCH_AFTER_FIRST};
use crate::views::shell::rows::{archived_key, Mirror, STRIP_PROJECT, STRIP_TITLE, VIEW_MENU};
use crate::views::test_support::question;

/// The saved sessions of the window's one workspace.
const SAVED: [(&str, &str); 3] = [("s1", "One"), ("s2", "Two"), ("s3", "Three")];

/// A window over [`SAVED`], `s2` open and waiting on a question (so that
/// Needs you mirrors it) and in front, and one archived session, `a1`.
fn menus_window(cx: &mut TestAppContext) -> Opened {
    let opened = window_of(cx, &[&SAVED], &[(0, Some("s2"))]);
    let folder = opened.folders[0].clone();
    opened.update(cx, |shell, _, _| {
        shell.set_archived(&folder, saved(&[("a1", "Old")]));
    });
    cx.update(|cx| {
        opened.sessions[0].update(cx, |session_view, cx| {
            session_view.begin_turn("Two", cx);
            session_view.apply_events(vec![question(7, "rm -r target")], cx);
        });
    });
    settle(cx);
    opened
}

/// The open menu: its words, its disabled items with their reasons, and
/// whether it is open at all.
fn shown(opened: &Opened, cx: &mut TestAppContext) -> (Vec<String>, Vec<(String, String)>, bool) {
    opened.read(cx, |shell, _| {
        let menus = shell.menus();
        (menus.words(), menus.disabled(), menus.is_open())
    })
}

/// Whether the open menu is the one of the row drawn under `key`.
fn is_for(opened: &Opened, cx: &mut TestAppContext, key: &str) -> bool {
    opened.read(cx, |shell, _| shell.menus().is_for(key))
}

/// Press each of `keys` on the window, one after the other.
fn press(opened: &Opened, cx: &mut TestAppContext, keys: &[&str]) {
    for keys in keys {
        cx.update_window(opened.window.into(), |_, window, cx| {
            gpui_kit::test::TestWindowExt::press(window, keys, cx);
        })
        .unwrap();
        settle(cx);
    }
}

fn words(list: &[&str]) -> Vec<String> {
    list.iter().map(ToString::to_string).collect()
}

#[gpui::test]
fn a_session_row_and_its_mirror_open_their_own_menus(cx: &mut TestAppContext) {
    let opened = menus_window(cx);
    // As the key opens it: hung from the row's `…`.
    opened.update(cx, |shell, window, cx| shell.open_menu_of("s1", window, cx));
    assert!(is_for(&opened, cx, "s1") && !is_for(&opened, cx, "s2"));
    // As the pointer opens it: at the pointer, the same menu.
    let s1 = opened.read(cx, |shell, cx| {
        shell.find_entry(cx, |entry| entry.id.as_deref() == Some("s1"))
    });
    let (group, entry) = s1.unwrap();
    opened.update(cx, |shell, window, cx| {
        let row = MenuRow {
            group,
            entry: &entry,
            mirror: None,
        };
        shell.open_menu(row, Some(point(px(40.), px(90.))), window, cx);
    });
    assert!(is_for(&opened, cx, "s1"));
    assert_eq!(
        shown(&opened, cx),
        (
            words(&[
                "Rename",
                "Pin",
                "Reveal folder",
                "Copy session id",
                "Archive",
                "Delete…"
            ]),
            Vec::new(),
            true
        )
    );
    // Needs you's row of `s2` is not its workspace's row.
    let s2 = opened.read(cx, |shell, cx| {
        shell.find_entry(cx, |entry| entry.id.as_deref() == Some("s2"))
    });
    let (group, entry) = s2.unwrap();
    opened.update(cx, |shell, window, cx| {
        let row = MenuRow {
            group,
            entry: &entry,
            mirror: Some(Mirror::NeedsYou),
        };
        shell.open_menu(row, None, window, cx);
    });
    assert!(is_for(&opened, cx, "needs-s2") && !is_for(&opened, cx, "s2"));
    assert_eq!(
        shown(&opened, cx).0,
        words(&[
            "Pin",
            "Reveal folder",
            "Copy session id",
            "Archive",
            "Close",
            "Delete…"
        ])
    );
}

#[gpui::test]
fn a_pinned_row_offers_unpin_and_its_choice_takes_the_pin_off(cx: &mut TestAppContext) {
    let opened = menus_window(cx);
    opened.update(cx, |shell, _, cx| shell.pin_session("s1", true, cx));
    opened.update(cx, |shell, window, cx| shell.open_menu_of("s1", window, cx));
    assert!(is_for(&opened, cx, "s1"));
    assert_eq!(
        shown(&opened, cx).0,
        words(&[
            "Rename",
            "Unpin",
            "Reveal folder",
            "Copy session id",
            "Archive",
            "Delete…"
        ])
    );
    // `↓` to Unpin, `⏎`: the pin is off and the menu down.
    press(&opened, cx, &["down", "enter"]);
    assert!(!shown(&opened, cx).2);
    assert!(!opened.read(cx, |shell, _| shell.lists().is_pinned("s1")));
}

#[gpui::test]
fn the_keys_step_round_a_menu_and_choose_or_leave(cx: &mut TestAppContext) {
    let opened = menus_window(cx);
    // `↓ ↓ ⏎` on the view menu: Archived.
    opened.update(cx, |shell, window, cx| {
        shell.open_view_menu(None, window, cx);
    });
    assert!(opened.read(cx, |shell, _| shell.menus().is_for_view()));
    assert!(
        is_for(&opened, cx, VIEW_MENU),
        "its button is a row of the keyboard's"
    );
    press(&opened, cx, &["down", "down", "enter"]);
    assert!(!shown(&opened, cx).2);
    assert_eq!(
        opened.read(cx, |shell, _| shell.lists().view()),
        SidebarList::Archived
    );
    // `↑` from the first goes round to the last: By time, then `↑ ⏎` By
    // project.
    opened.update(cx, |shell, window, cx| {
        shell.open_view_menu(None, window, cx);
    });
    press(&opened, cx, &["up", "up", "enter"]);
    assert_eq!(
        opened.read(cx, |shell, _| shell.lists().view()),
        SidebarList::Time
    );
    // `↓ ⏎` on a saved session's menu: Pin.
    opened.update(cx, |shell, window, cx| shell.open_menu_of("s3", window, cx));
    press(&opened, cx, &["down", "enter"]);
    assert!(opened.read(cx, |shell, _| shell.lists().is_pinned("s3")));
    // `esc` leaves a menu and changes nothing else.
    opened.update(cx, |shell, window, cx| shell.open_menu_of("s1", window, cx));
    press(&opened, cx, &["escape"]);
    assert!(!shown(&opened, cx).2);
    assert!(!opened.read(cx, |shell, _| shell.lists().is_pinned("s1")));
    assert!(opened.read(cx, |shell, _| shell.rows().renaming().is_none()));
}

#[gpui::test]
fn an_archived_row_opens_its_menu_and_restores(cx: &mut TestAppContext) {
    let opened = menus_window(cx);
    opened.update(cx, |shell, window, cx| {
        shell.show_view(SidebarList::Archived, window, cx);
    });
    let rows = opened.read(cx, |shell, _| shell.lists().archived_view());
    let row = rows[0].1[0].clone();
    assert_eq!((row.id.as_str(), row.title.as_str()), ("a1", "Old"));
    opened.update(cx, |shell, window, cx| {
        shell.open_archived_menu(&row, None, window, cx);
    });
    assert!(is_for(&opened, cx, &archived_key(&row)));
    assert_eq!(
        shown(&opened, cx).0,
        words(&["Restore", "Reveal folder", "Copy session id", "Delete…"])
    );
    // `⏎` on Restore closes the menu; with no agents to restore it, the row
    // stays where it is (`archive.rs` pins the rest).
    press(&opened, cx, &["enter"]);
    assert!(!shown(&opened, cx).2);
    let archived = opened.read(cx, |shell, _| shell.lists().archived_view()[0].1.len());
    assert_eq!(archived, 1);
}

#[gpui::test]
fn the_strip_opens_the_front_sessions_menu_and_its_projects(cx: &mut TestAppContext) {
    let opened = menus_window(cx);
    opened.update(cx, super::super::Shell::open_front_menu);
    // No Reveal folder: the strip's project chip has it.
    assert_eq!(
        shown(&opened, cx).0,
        words(&[
            "Rename",
            "Pin",
            "Copy session id",
            "Archive",
            "Close",
            "Delete…"
        ])
    );
    assert!(
        !is_for(&opened, cx, STRIP_TITLE) && !is_for(&opened, cx, "s2"),
        "the strip's menu is no row's"
    );
    // Rename from the strip's menu edits the title in the strip.
    press(&opened, cx, &["enter"]);
    let renaming = opened.read(cx, |shell, _| {
        shell
            .rows()
            .renaming()
            .map(|renaming| (renaming.id().to_string(), renaming.in_strip()))
    });
    assert_eq!(renaming, Some(("s2".to_string(), true)));
    // The project chip's: Switch project is disabled once the session in
    // front has said something.
    opened.update(cx, super::super::Shell::open_project_menu);
    assert!(opened.read(cx, |shell, _| shell.menus().is_for_project()));
    assert!(
        is_for(&opened, cx, STRIP_PROJECT),
        "kept under the chip's key, as a row's is"
    );
    let (listed, disabled, _) = shown(&opened, cx);
    assert_eq!(
        listed,
        words(&["Switch project", "Edit project…", "Reveal folder"])
    );
    assert_eq!(
        disabled,
        [("Switch project".to_string(), SWITCH_AFTER_FIRST.to_string())]
    );
    // `⏎` on a disabled item leaves the menu up.
    press(&opened, cx, &["enter"]);
    assert!(shown(&opened, cx).2);
}

#[gpui::test]
fn an_empty_sessions_project_menu_disables_nothing(cx: &mut TestAppContext) {
    let opened = window_of(cx, &[&SAVED], &[(0, None)]);
    opened.update(cx, super::super::Shell::open_project_menu);
    let (listed, disabled, open) = shown(&opened, cx);
    assert!(open);
    assert_eq!(listed[0], "Switch project");
    assert!(disabled.is_empty());
    // A workspace's header, from its key: is_for is a row's only.
    opened.update(cx, |shell, window, cx| {
        shell.open_group_menu(0, None, window, cx);
    });
    let folder = opened.read(cx, |shell, _| shell.lists().groups()[0].key.clone());
    assert!(opened.read(cx, |shell, _| shell.menus().is_for_workspace(&folder)));
    assert!(!is_for(&opened, cx, "group-0"));
}
