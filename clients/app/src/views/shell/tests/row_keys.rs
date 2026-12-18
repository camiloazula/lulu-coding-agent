//! Pins of the keys the sidebar's rows answer, pressed on a row that has
//! the keyboard: each key plain and with ⌘, ⇧, ⌃ and ⌥ held, and keys a row
//! does not know. What a key did is read from the window's state.

use gpui::{AppContext as _, TestAppContext};

use super::{settle, window_of, Opened};
use crate::directory::SidebarList;
use crate::views::shell::rows::{BACK, NEW_BUTTON, VIEW_MENU};

/// The saved sessions of the window's one workspace.
const SAVED: [(&str, &str); 3] = [("s1", "One"), ("s2", "Two"), ("s3", "Three")];

/// What a key did: the row with the keyboard, the rows selected, the
/// session renamed, whether a row's menu is up, whether the Close ask is up
/// (a deletion asks there), and how many rows are drawn.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Seen {
    focused: Option<String>,
    selected: Vec<String>,
    renaming: Option<String>,
    menu: bool,
    asked: bool,
    rows: usize,
}

/// A window over [`SAVED`], `s1` open, with the keyboard on the row `key`.
fn on_row(cx: &mut TestAppContext, key: &str) -> Opened {
    let opened = window_of(cx, &[&SAVED], &[(0, Some("s1"))]);
    let key = key.to_string();
    opened.update(cx, |shell, window, cx| {
        shell.sync_row_focus(window, cx);
        let handle = shell.rows.row_handle(&key).cloned().unwrap();
        window.focus(&handle, cx);
    });
    opened
}

fn seen(opened: &Opened, cx: &mut TestAppContext) -> Seen {
    opened.update(cx, |shell, window, cx| Seen {
        focused: shell
            .rows
            .order()
            .iter()
            .find(|key| shell.row_is_focused(key, window))
            .cloned(),
        selected: shell.rows().selection().ids().to_vec(),
        renaming: shell
            .rows()
            .renaming()
            .map(|renaming| renaming.id().to_string()),
        menu: shell.menus().is_open(),
        asked: shell.closing.is_up(),
        rows: shell.drawn_rows(&shell.sidebar(cx)).len(),
    })
}

/// Press `keys` (`"cmd-a"`) on a window whose row `key` has the keyboard,
/// and what it did.
fn pressed(cx: &mut TestAppContext, key: &str, keys: &str) -> Seen {
    let opened = on_row(cx, key);
    cx.update_window(opened.window.into(), |_, window, cx| {
        gpui_kit::test::TestWindowExt::press(window, keys, cx);
    })
    .unwrap();
    settle(cx);
    seen(&opened, cx)
}

/// Every modifier a pin holds a key with, and none.
const HELD: [&str; 5] = ["", "cmd-", "shift-", "ctrl-", "alt-"];

/// Each of `keys`, with each of [`HELD`] but those `known` lists, pressed
/// on the row `row`, changes nothing a pin reads.
fn idle(cx: &mut TestAppContext, row: &str, keys: &[&str], known: &[&str]) {
    let start = seen(&on_row(cx, row), cx);
    for key in keys {
        for held in HELD {
            let keys = format!("{held}{key}");
            if !known.contains(&keys.as_str()) {
                assert_eq!(pressed(cx, row, &keys), start, "{row}: {keys}");
            }
        }
    }
}

/// `keys` pressed on the row `row` changes what `then` says, from where the
/// window starts.
fn answers(cx: &mut TestAppContext, row: &str, keys: &str, then: impl FnOnce(&mut Seen)) {
    let mut expected = seen(&on_row(cx, row), cx);
    then(&mut expected);
    assert_eq!(pressed(cx, row, keys), expected, "{row}: {keys}");
}

/// The keys every row answers alike: `esc` plain leaves the rows, the menu
/// keys whatever is held and `⌘.` open the row's menu.
fn shared(cx: &mut TestAppContext, row: &str) {
    answers(cx, row, "escape", |seen| seen.focused = None);
    for keys in [
        "menu",
        "cmd-menu",
        "ctrl-menu",
        "f10",
        "shift-f10",
        "alt-f10",
        "cmd-.",
    ] {
        answers(cx, row, keys, |seen| seen.menu = true);
    }
}

#[gpui::test]
fn a_session_row_answers_its_keys(cx: &mut TestAppContext) {
    shared(cx, "s2");
    answers(cx, "s2", "up", |seen| seen.focused = Some("s1".into()));
    answers(cx, "s2", "down", |seen| seen.focused = Some("s3".into()));
    // `⇥` with ⌘, ⌃ or ⌥ held is `⇥` (a row's key whatever is held).
    answers(cx, "s2", "cmd-tab", |seen| seen.focused = Some("s3".into()));
    answers(cx, "s2", "f2", |seen| {
        seen.focused = None;
        seen.renaming = Some("s2".into());
    });
    for keys in ["cmd-backspace", "cmd-delete"] {
        answers(cx, "s2", keys, |seen| seen.asked = true);
    }
    // What selects comes first: `⇧↑`, `⇧↓` and `⌘A`.
    answers(cx, "s2", "shift-up", |seen| {
        seen.focused = Some("s1".into());
        seen.selected = vec!["s1".into(), "s2".into()];
    });
    answers(cx, "s2", "shift-down", |seen| {
        seen.focused = Some("s3".into());
        seen.selected = vec!["s2".into(), "s3".into()];
    });
    answers(cx, "s2", "cmd-a", |seen| {
        seen.selected = vec!["s1".into(), "s2".into(), "s3".into()];
    });
    let known = [
        "escape",
        "up",
        "down",
        "f2",
        "cmd-backspace",
        "shift-up",
        "shift-down",
        "cmd-a",
        "cmd-.",
    ];
    let keys = ["up", "down", "escape", "f2", "backspace", ".", "a", "x"];
    idle(cx, "s2", &keys, &known);
}

#[gpui::test]
fn the_open_sessions_row_asks_too_and_its_header_folds(cx: &mut TestAppContext) {
    // The open session asks too: only a turn that runs or waits refuses.
    answers(cx, "s1", "cmd-backspace", |seen| seen.asked = true);
    shared(cx, "group-0");
    answers(cx, "group-0", "down", |seen| {
        seen.focused = Some("s1".into());
    });
    answers(cx, "group-0", "up", |seen| {
        seen.focused = Some("view-menu".into());
    });
    answers(cx, "group-0", "left", |seen| seen.rows = 0);
    // `⇥` with ⌘, ⌃ or ⌥ held is `⇥` (a row's key whatever is held).
    for keys in ["cmd-tab", "ctrl-tab", "alt-tab"] {
        answers(cx, "group-0", keys, |seen| seen.focused = Some("s1".into()));
    }
    let known = [
        "tab",
        "shift-tab",
        "cmd-tab",
        "ctrl-tab",
        "alt-tab",
        "down",
        "left",
    ];
    idle(cx, "group-0", &["down", "tab", "left", "right"], &known);
}

#[gpui::test]
fn the_view_buttons_row_answers_its_keys(cx: &mut TestAppContext) {
    shared(cx, "view-menu");
    answers(cx, "view-menu", "up", |seen| seen.focused = None);
    answers(cx, "view-menu", "down", |seen| {
        seen.focused = Some("group-0".into());
    });
    idle(cx, "view-menu", &["up", "down"], &["up", "down"]);
}

/// `⇥` and `⇧⇥` on a row, with the app's keymap bound over the library's
/// (the rigs bind only the library's): along the rows, as `↓` and `↑`; past
/// the last row the keyboard leaves them, before the first it goes to the
/// search field.
#[gpui::test]
fn tab_moves_along_the_rows_with_the_keymap_bound(cx: &mut TestAppContext) {
    cx.update(crate::keymap::bind);
    answers(cx, "s2", "tab", |seen| seen.focused = Some("s3".into()));
    answers(cx, "s2", "shift-tab", |seen| {
        seen.focused = Some("s1".into());
    });
    answers(cx, "s3", "tab", |seen| seen.focused = None);
    answers(cx, "group-0", "tab", |seen| {
        seen.focused = Some("s1".into());
    });
    answers(cx, "view-menu", "shift-tab", |seen| seen.focused = None);
    // A text box under the sidebar keeps the keyboard: `⇥` and `⇧⇥` in a
    // rename, and `⇧⇥` in the search field (its `⇥` goes on to the rows).
    for keys in ["tab", "shift-tab"] {
        let opened = on_row(cx, "s2");
        for keys in ["f2", keys] {
            cx.update_window(opened.window.into(), |_, window, cx| {
                gpui_kit::test::TestWindowExt::press(window, keys, cx);
            })
            .unwrap();
            settle(cx);
        }
        let field = opened.update(cx, |shell, window, cx| {
            shell.rows().renaming().map(|renaming| {
                gpui_kit::Focusable::focus_handle(renaming.input.read(cx), cx).is_focused(window)
            })
        });
        assert_eq!(field, Some(true), "a rename: {keys}");
    }
    let opened = on_row(cx, "s2");
    opened.update(cx, |shell, window, cx| shell.search.focus(window, cx));
    cx.update_window(opened.window.into(), |_, window, cx| {
        gpui_kit::test::TestWindowExt::press(window, "shift-tab", cx);
    })
    .unwrap();
    settle(cx);
    let field = opened.update(cx, |shell, window, cx| {
        gpui_kit::Focusable::focus_handle(shell.search.input().read(cx), cx).is_focused(window)
    });
    assert!(field, "the search field: shift-tab");
}

/// A window over [`SAVED`], `s1` open, in the sidebar's view `view`, with
/// the app's keymap bound, the keyboard on the row `key`, and `keys` pressed
/// there.
fn pressed_in(cx: &mut TestAppContext, view: SidebarList, key: &str, keys: &str) -> Opened {
    cx.update(crate::keymap::bind);
    let opened = window_of(cx, &[&SAVED], &[(0, Some("s1"))]);
    let key = key.to_string();
    opened.update(cx, |shell, window, cx| shell.show_view(view, window, cx));
    opened.update(cx, |shell, window, cx| {
        shell.sync_row_focus(window, cx);
        let handle = shell.rows.row_handle(&key).cloned().unwrap();
        window.focus(&handle, cx);
    });
    assert_eq!(seen(&opened, cx).focused.as_deref(), Some(key.as_str()));
    cx.update_window(opened.window.into(), |_, window, cx| {
        gpui_kit::test::TestWindowExt::press(window, keys, cx);
    })
    .unwrap();
    settle(cx);
    opened
}

/// `⇥` and `⇧⇥` on the rows of the other views' heads: By time's `+` is the
/// first row, so `⇥` goes on to the view menu and `⇧⇥` to the search field;
/// the Archived view's Back, its only row here, hands `⇥` on out of the rows,
/// to the composer.
#[gpui::test]
fn tab_moves_along_the_rows_of_the_other_views(cx: &mut TestAppContext) {
    let opened = pressed_in(cx, SidebarList::Time, NEW_BUTTON, "tab");
    assert_eq!(seen(&opened, cx).focused.as_deref(), Some(VIEW_MENU));
    let opened = pressed_in(cx, SidebarList::Time, NEW_BUTTON, "shift-tab");
    assert_eq!(seen(&opened, cx).focused, None);
    let field = opened.update(cx, |shell, window, cx| {
        gpui_kit::Focusable::focus_handle(shell.search.input().read(cx), cx).is_focused(window)
    });
    assert!(field, "the search field: shift-tab");
    let opened = pressed_in(cx, SidebarList::Archived, BACK, "tab");
    assert_eq!(seen(&opened, cx).focused, None);
    let front = opened.sessions[0].clone();
    let composer = opened.update(cx, |_, window, cx| {
        let editor = front.read(cx).composer.editor.clone();
        gpui_kit::Focusable::focus_handle(editor.read(cx), cx).is_focused(window)
    });
    assert!(composer, "the composer: tab past the last row");
}
