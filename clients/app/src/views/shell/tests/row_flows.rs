//! Pins of what the rows' flows do, on a window with no agents unless a pin
//! says: a rename dropped with its row (with agents), what a selection hands
//! a menu, and the delete of a row or of a selection: what it asks, what an
//! answer leaves, and that a session in use stays. The rename's keys and
//! field, and the selection's clicks and keys, are `sidebar.rs`'s.

use gpui::TestAppContext;

use super::archive::stored_window;
use super::{settle, window_of, Opened};
use crate::views::test_support::question;

/// The saved sessions of the window's one workspace.
const SAVED: [(&str, &str); 4] = [
    ("s1", "One"),
    ("s2", "Two"),
    ("s3", "Three"),
    ("s4", "Four"),
];

/// A window over [`SAVED`], `s2` open and waiting on a question, so that it
/// is in use, and in front.
fn busy_window(cx: &mut TestAppContext) -> Opened {
    let opened = window_of(cx, &[&SAVED], &[(0, Some("s2"))]);
    cx.update(|cx| {
        opened.sessions[0].update(cx, |session_view, cx| {
            session_view.begin_turn("Two", cx);
            session_view.apply_events(vec![question(7, "rm -r target")], cx);
        });
    });
    settle(cx);
    opened
}

/// What the Close ask's card says, title and body, when it is up.
fn asked(opened: &Opened, cx: &mut TestAppContext) -> Option<(String, String)> {
    opened.read(cx, |shell, _| {
        shell
            .closing
            .asked()
            .map(|(title, body)| (title.to_string(), body.to_string()))
    })
}

/// The notices the session in front shows: where the window says things.
fn notices(opened: &Opened, cx: &mut TestAppContext) -> Vec<String> {
    let front = opened.sessions[0].clone();
    cx.update(|cx| front.read(cx).notices.clone())
}

/// The ids the workspace lists, in order.
fn listed(opened: &Opened, cx: &mut TestAppContext) -> Vec<String> {
    opened.read(cx, |shell, _| {
        shell.lists().groups()[0]
            .saved
            .iter()
            .map(|row| row.id.clone())
            .collect()
    })
}

/// With no agents a Delete answered changes nothing: the card goes, the
/// row's edit and the row stay.
#[gpui::test]
fn a_delete_with_no_agents_changes_nothing(cx: &mut TestAppContext) {
    let opened = busy_window(cx);
    opened.update(cx, |shell, window, cx| {
        shell.rename_session("s3", window, cx);
    });
    opened.update(cx, |shell, window, cx| {
        shell.delete_session("s3", window, cx);
    });
    assert_eq!(
        asked(&opened, cx),
        Some((
            format!("{}?", agent::present::delete_session("s3")),
            "Three".to_string()
        ))
    );
    assert!(
        opened.read(cx, |shell, _| shell.rows().renaming().is_some()),
        "the ask leaves the edit"
    );
    opened.update(cx, |shell, window, cx| shell.answer_close(true, window, cx));
    assert_eq!(asked(&opened, cx), None);
    assert!(
        opened.read(cx, |shell, _| shell.rows().renaming().is_some()),
        "no agents: the edit is kept"
    );
    assert!(
        !opened.read(cx, |shell, _| shell.lists().moving().holds("s3")),
        "no agents: nothing is on its way"
    );
    assert_eq!(listed(&opened, cx), ["s1", "s2", "s3", "s4"]);
}

/// With agents, a Delete answered drops the row's edit at once, and the row
/// leaves the lists; a delete of another row leaves an edit where it is.
#[gpui::test]
fn a_rename_is_dropped_when_its_session_is_deleted(cx: &mut TestAppContext) {
    let (opened, ids) = stored_window(cx, &["One", "Two", "Three"]);
    let (kept, gone, other) = (&ids[0], &ids[1], &ids[2]);
    opened.update(cx, |shell, window, cx| {
        shell.rename_session(gone, window, cx);
        shell.delete_session(gone, window, cx);
    });
    assert!(asked(&opened, cx).is_some());
    assert!(
        opened.read(cx, |shell, _| shell.rows().renaming().is_some()),
        "the ask leaves the edit"
    );
    let at_once = opened.update(cx, |shell, window, cx| {
        shell.answer_close(true, window, cx);
        (
            shell.rows().renaming().is_none(),
            shell.lists().moving().holds(gone),
        )
    });
    assert_eq!(
        at_once,
        (true, true),
        "the edit goes, the row is on its way"
    );
    opened.wait(cx, "the delete", |shell, _| {
        shell.lists().moving().is_empty() && shell.lists().groups()[0].saved.len() == 2
    });
    assert!(!opened.read(cx, |shell, _| shell.lists().is_listed(gone)));
    // Another row's edit is not dropped by a delete.
    opened.update(cx, |shell, window, cx| {
        shell.rename_session(kept, window, cx);
        shell.delete_session(other, window, cx);
    });
    opened.update(cx, |shell, window, cx| shell.answer_close(true, window, cx));
    opened.wait(cx, "the second delete", |shell, _| {
        shell.lists().moving().is_empty() && shell.lists().groups()[0].saved.len() == 1
    });
    let renaming = opened.read(cx, |shell, _| {
        shell
            .rows()
            .renaming()
            .map(|renaming| renaming.id().to_string())
    });
    assert_eq!(renaming.as_ref(), Some(kept));
}

#[gpui::test]
fn keep_leaves_the_session_where_it_was(cx: &mut TestAppContext) {
    let opened = busy_window(cx);
    opened.update(cx, |shell, window, cx| {
        shell.delete_session("s3", window, cx);
    });
    opened.update(cx, |shell, window, cx| {
        shell.answer_close(false, window, cx);
    });
    assert_eq!(asked(&opened, cx), None);
    assert_eq!(listed(&opened, cx), ["s1", "s2", "s3", "s4"]);
    assert!(opened.read(cx, |shell, _| shell.lists().moving().is_empty()));
}

#[gpui::test]
fn a_session_in_use_is_not_deleted(cx: &mut TestAppContext) {
    let opened = busy_window(cx);
    opened.update(cx, |shell, window, cx| {
        shell.delete_session("s2", window, cx);
    });
    assert_eq!(asked(&opened, cx), None, "refused without asking");
    assert_eq!(
        notices(&opened, cx).last(),
        Some(&agent::present::session_in_use("s2"))
    );
    assert_eq!(listed(&opened, cx), ["s1", "s2", "s3", "s4"]);
}

#[gpui::test]
fn a_selection_hands_its_menu_the_ids_and_how_many_are_open(cx: &mut TestAppContext) {
    let opened = busy_window(cx);
    let picked = |opened: &Opened, cx: &mut TestAppContext, id: &str| {
        opened.read(cx, |shell, cx| {
            shell
                .picked_for(Some(id), cx)
                .map(|picked| (picked.ids, picked.open))
        })
    };
    // One row selected is no selection to act on.
    opened.update(cx, |shell, _, cx| shell.toggle_selected("s1", "s1", cx));
    assert_eq!(picked(&opened, cx, "s1"), None);
    opened.update(cx, |shell, _, cx| shell.toggle_selected("s2", "s2", cx));
    assert_eq!(
        picked(&opened, cx, "s2"),
        Some((vec!["s1".to_string(), "s2".to_string()], 1))
    );
    // A row outside it acts on itself.
    assert_eq!(picked(&opened, cx, "s3"), None);
    // Needs you's mirror of `s2` selects `s2`, once.
    opened.update(cx, |shell, _, cx| {
        shell.toggle_selected("needs-s2", "s2", cx);
    });
    assert_eq!(
        opened.read(cx, |shell, _| shell.rows().selection().ids().to_vec()),
        ["s1"]
    );
    opened.update(cx, |shell, _, cx| {
        shell.toggle_selected("needs-s2", "s2", cx);
    });
    assert_eq!(
        opened.read(cx, |shell, _| shell.rows().selection().ids().to_vec()),
        ["s1", "s2"]
    );
}

#[gpui::test]
fn a_selection_s_delete_asks_once_and_leaves_out_what_is_in_use(cx: &mut TestAppContext) {
    let opened = busy_window(cx);
    for id in ["s1", "s2", "s3"] {
        opened.update(cx, |shell, _, cx| shell.toggle_selected(id, id, cx));
    }
    // `⌘⌫` on a selected row: the selection's delete. `s2` is in use.
    opened.update(cx, |shell, window, cx| shell.delete_row("s3", window, cx));
    let (title, body) = asked(&opened, cx).unwrap();
    assert_eq!(title, "Delete 2 sessions?");
    assert!(body.contains("One") && body.contains("Three") && !body.contains("Two"));
    assert!(
        opened.read(cx, |shell, _| shell.rows().selection().ids().is_empty()),
        "the ask clears the selection"
    );
    // With no agents, Delete takes the card down and leaves the lists.
    opened.update(cx, |shell, window, cx| shell.answer_close(true, window, cx));
    assert_eq!(asked(&opened, cx), None);
    assert_eq!(listed(&opened, cx), ["s1", "s2", "s3", "s4"]);
    // A selection of only what is in use asks nothing and says why.
    opened.update(cx, |shell, _, cx| {
        shell.toggle_selected("s2", "s2", cx);
        shell.toggle_selected("needs-s2", "s2", cx);
    });
    opened.update(cx, |shell, window, cx| {
        shell.delete_many(vec!["s2".to_string()], window, cx);
    });
    assert_eq!(asked(&opened, cx), None);
    assert_eq!(
        notices(&opened, cx).last().map(String::as_str),
        Some(super::super::closing::in_use_stay(1).as_str())
    );
    // A row not in the selection deletes itself.
    opened.update(cx, |shell, _, cx| {
        shell.toggle_selected("s1", "s1", cx);
        shell.toggle_selected("s3", "s3", cx);
    });
    opened.update(cx, |shell, window, cx| shell.delete_row("s4", window, cx));
    assert_eq!(
        asked(&opened, cx).map(|(_, body)| body).as_deref(),
        Some("Four")
    );
}
