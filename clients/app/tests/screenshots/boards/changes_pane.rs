//! The Done board's pane: the Changes tab, its filter, Revert and Commit.

use super::*;

/// The Done board's pane (§14): the footer's `2
/// files changed` opens the Changes tab on the first file, its diff against
/// the base under the rows, and Open in editor, Revert file and Commit 2
/// files…. Revert asks first; Commit opens its dialog with the files checked.
pub(crate) fn done_pane(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let mut beats = third_turn_to_the_run();
    beats.extend(answer_beats());
    let (handle, session_view) = session_at(&mut cx, 1440., repo(), beats, &[]);
    two_files_changed(&mut cx, handle, &session_view);
    the_footers_link_opens_changes(&mut cx, handle, &session_view, out, dark);
    a_press_on_a_row(&mut cx, handle, &session_view);
    the_arrows_choose_a_file(&mut cx, handle, &session_view);
    the_filter(&mut cx, handle, &session_view);
    revert_asks(&mut cx, handle, &session_view);
    the_commit_dialog(&mut cx, handle, &session_view, out, dark);
    the_pane_key(&mut cx, handle, &session_view);
}

/// Two files changed, the first with its sides.
fn two_files_changed(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    session_view: &Entity<SessionView>,
) {
    cx.update_window(handle.into(), |_, window, cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.set_changes(
                vec![
                    changed("clients/cli/src/tui/shell.rs", 1, 1),
                    changed("clients/cli/src/tui/tests.rs", 2, 2),
                ],
                cx,
            );
            session_view.set_sides(
                &agent::capabilities_core::FileSides {
                    path: "clients/cli/src/tui/shell.rs".to_string(),
                    base: Some(KEYS_BEFORE.as_bytes().to_vec()),
                    current: Some(KEYS_AFTER.as_bytes().to_vec()),
                    outside: agent::capabilities_core::Outside::default(),
                },
                cx,
            );
        });
        window.render_frame(cx);
        window.render_frame(cx);
    })
    .unwrap();
    assert!(!has(cx, handle, "pane"));
}

/// The footer's link opens the Changes tab on the first file's diff.
fn the_footers_link_opens_changes(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    session_view: &Entity<SessionView>,
    out: &Path,
    dark: bool,
) {
    click_on(cx, handle, "files-changed");
    assert!(
        cx.update(|cx| session_view.read(cx).pane_open()),
        "the footer's link opens the pane"
    );
    assert_eq!(
        cx.update(|cx| session_view.read(cx).pane_tab()),
        lulu_app::views::Tab::Changes
    );
    assert_eq!(value_of(cx, handle, "tab-changes"), "2");
    assert_eq!(value_of(cx, handle, ("change", 0usize)), "M +1 −1");
    assert_eq!(value_of(cx, handle, ("change", 1usize)), "M +2 −2");
    assert!(
        has(cx, handle, ("pane-diff", 0usize)),
        "the first file opens with its diff"
    );
    assert!(
        !has(cx, handle, ("pane-diff", 1usize)),
        "the others are shut"
    );
    // What is done to every file is on the toolbar; what is done to one, in
    // its row's `…` menu, shut until asked.
    assert!(has(cx, handle, "pane-toolbar"), "the Changes toolbar");
    for button in ["revert-all", "commit"] {
        assert!(has(cx, handle, button), "{button}");
    }
    assert!(has(cx, handle, ("change-menu", 1usize)));
    assert!(!has(cx, handle, "revert-file"), "no menu yet");
    render_twice(cx, handle);
    capture(
        cx,
        handle,
        out,
        if dark {
            "app-done-pane-dark"
        } else {
            "app-done-pane-light"
        },
    );
}

/// A press on a row opens its diff too; again, it shuts.
fn a_press_on_a_row(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    session_view: &Entity<SessionView>,
) {
    // A press on a row opens its diff too: two at once; again, it shuts.
    click_on(cx, handle, ("change", 1usize));
    assert!(has(cx, handle, ("change", 1usize)));
    assert!(cx.update(|cx| session_view
        .read(cx)
        .file_expanded("clients/cli/src/tui/tests.rs")));
    assert!(cx.update(|cx| session_view
        .read(cx)
        .file_expanded("clients/cli/src/tui/shell.rs")));
    click_on(cx, handle, ("change", 1usize));
    assert!(!cx.update(|cx| session_view
        .read(cx)
        .file_expanded("clients/cli/src/tui/tests.rs")));
}

/// `↓` chooses the next file for the keys and the menu.
fn the_arrows_choose_a_file(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    session_view: &Entity<SessionView>,
) {
    // ↓ chooses the next file for the keys and the menu.
    press(cx, handle, "down");
    assert_eq!(
        cx.update(|cx| session_view.read(cx).chosen_file().map(ToString::to_string)),
        Some("clients/cli/src/tui/tests.rs".to_string())
    );
    press(cx, handle, "up");
}

/// The filter narrows the files; `esc` gives every file back.
fn the_filter(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    session_view: &Entity<SessionView>,
) {
    // The filter, drawn as the sessions' search, narrows the files: `/` puts
    // the keyboard in it, `esc` clears it and gives every file back.
    assert!(has(cx, handle, "changes-filter"), "always there");
    assert!(!has(cx, handle, "changes-place"), "nothing counted yet");
    press(cx, handle, "/");
    cx.update_window(handle.into(), |_, window, cx| {
        window.input("TESTS", cx);
        window.render_frame(cx);
        window.render_frame(cx);
    })
    .unwrap();
    assert_eq!(value_of(cx, handle, "changes-place"), "1 of 2");
    assert!(!has(cx, handle, ("change", 0usize)), "shell.rs left out");
    assert!(has(cx, handle, ("change", 1usize)), "tests.rs kept");
    cx.update_window(handle.into(), |_, window, cx| {
        window.input("x", cx);
        window.render_frame(cx);
    })
    .unwrap();
    assert!(has(cx, handle, "changes-none"), "it says when none match");
    press(cx, handle, "escape");
    assert_eq!(value_of(cx, handle, "changes-filter"), "");
    assert!(has(cx, handle, ("change", 0usize)), "every file is back");
    assert!(
        cx.update(|cx| session_view.read(cx).pane_open()),
        "and the pane stays"
    );
}

/// The row's menu, and Revert and Revert all asking first.
fn revert_asks(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    session_view: &Entity<SessionView>,
) {
    // The `…` menu holds Open in editor, Revert file… and Copy path.
    click_on(cx, handle, ("change-menu", 0usize));
    for item in ["open-in-editor", "revert-file", "copy-path"] {
        assert!(has(cx, handle, item), "{item}");
    }
    // Revert asks before it does anything.
    click_on(cx, handle, "revert-file");
    assert!(has(cx, handle, "revert-confirm"), "it asks");
    assert!(!has(cx, handle, "revert-file"), "the menu shut");
    assert!(
        !has(cx, handle, "revert-discards"),
        "only the session's own changes are put back: nothing to warn of"
    );
    click_on(cx, handle, "revert-cancel");
    assert!(
        !has(cx, handle, "revert-ask"),
        "cancelled: nothing happened"
    );
    // A change made in an editor between the session's read and its first
    // write goes with the revert: the question says so before it asks.
    cx.update_window(handle.into(), |_, window, cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.set_sides(
                &agent::capabilities_core::FileSides {
                    path: "clients/cli/src/tui/shell.rs".to_string(),
                    base: Some(KEYS_BEFORE.as_bytes().to_vec()),
                    current: Some(KEYS_AFTER.as_bytes().to_vec()),
                    outside: agent::capabilities_core::Outside {
                        before_first_write: true,
                        since_last_write: false,
                    },
                },
                cx,
            );
        });
        window.render_frame(cx);
    })
    .unwrap();
    click_on(cx, handle, ("change-menu", 0usize));
    click_on(cx, handle, "revert-file");
    assert!(has(cx, handle, "revert-discards"), "it says what goes");
    assert!(has(cx, handle, "revert-confirm"));
    click_on(cx, handle, "revert-cancel");
    // Revert all asks too, and names what each file would also lose.
    click_on(cx, handle, "revert-all");
    assert!(has(cx, handle, "revert-confirm"), "it asks");
    assert!(has(cx, handle, "revert-discards"), "it says what goes");
    click_on(cx, handle, "revert-cancel");
}

/// Commit opens its dialog, every file checked.
fn the_commit_dialog(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    session_view: &Entity<SessionView>,
    out: &Path,
    dark: bool,
) {
    // Commit opens its dialog, every file checked.
    click_on(cx, handle, "commit");
    assert!(has(cx, handle, "commit-dialog"));
    assert_eq!(
        cx.update_window(handle.into(), |_, window, _| window
            .try_find(("commit-file", 1usize))
            .and_then(|found| found.expanded()))
            .unwrap(),
        Some(true)
    );
    click_on(cx, handle, ("commit-file", 1usize));
    assert_eq!(
        cx.update_window(handle.into(), |_, window, _| window
            .try_find(("commit-file", 1usize))
            .and_then(|found| found.expanded()))
            .unwrap(),
        Some(false),
        "a file can be left out"
    );
    // Without a message nothing is committed, and it says why.
    click_on(cx, handle, "commit-go");
    assert!(has(cx, handle, "commit-error"));
    capture(
        cx,
        handle,
        out,
        if dark {
            "app-commit-dialog-dark"
        } else {
            "app-commit-dialog-light"
        },
    );
    press(cx, handle, "escape");
    assert!(!has(cx, handle, "commit-dialog"), "esc cancels the dialog");
    assert!(
        cx.update(|cx| session_view.read(cx).pane_open()),
        "and leaves the pane"
    );
}

/// `⇧⌘O` closes the pane, and opens it again where it was.
fn the_pane_key(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    session_view: &Entity<SessionView>,
) {
    // ⇧⌘O closes the pane, and opens it again where it was.
    cx.update(lulu_app::keymap::bind);
    press(cx, handle, "cmd-shift-o");
    assert!(!cx.update(|cx| session_view.read(cx).pane_open()));
    press(cx, handle, "cmd-shift-o");
    assert_eq!(
        cx.update(|cx| session_view.read(cx).pane_tab()),
        lulu_app::views::Tab::Changes
    );
}
