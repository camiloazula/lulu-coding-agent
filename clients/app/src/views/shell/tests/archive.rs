//! Pins of an archive and a restore, of one session and of many, on a window
//! whose lists are read from a memory store in a folder of the test's: the
//! row leaves at once, the session is on its way between the lists until the
//! change is made, and the lists read after it say where it went. The
//! worktrees an archive leaves are the flows' (`tests/screenshots/sidebar/
//! archiving.rs`).

use std::sync::Arc;
use std::time::Duration;

use gpui::TestAppContext;

use super::{env_in, window_with, Opened};
use crate::directory::SidebarList;

/// A window over one workspace with nothing open in it but a new session,
/// its lists read from the memory store of its world, and the sessions
/// `titles` saved in it, oldest first: their ids, in that order.
pub(super) fn stored_window(cx: &mut TestAppContext, titles: &[&str]) -> (Opened, Vec<String>) {
    let home = tempfile::tempdir().unwrap();
    let env = env_in(home.path());
    let (memory, bridge) = (Arc::clone(&env.memory), env.bridge.clone());
    let opened = window_with(cx, home, Some(env), &[&[]], &[(0, None)]);
    let cwd = opened.folders[0].clone();
    let mut ids = Vec::new();
    for title in titles {
        let (memory, cwd, title) = (Arc::clone(&memory), cwd.clone(), (*title).to_string());
        let messages = vec![
            agent::model::Message::user("What is there?"),
            agent::model::Message::assistant_text("Nothing yet."),
        ];
        let id = bridge
            .block_on_for(Duration::from_secs(10), async move {
                let id = memory.reserve_session_id(&cwd).await.unwrap();
                let folder = cwd.to_string_lossy().into_owned();
                memory
                    .save_transcript(&id, &messages, "fake", &folder)
                    .await
                    .unwrap();
                agent::title::set(memory.as_ref(), Some(&id), &title)
                    .await
                    .unwrap();
                memory.let_go_session(&id);
                id
            })
            .unwrap();
        ids.push(id);
    }
    opened.update(cx, |shell, _, cx| shell.refresh_groups(cx));
    let count = titles.len();
    opened.wait(cx, "the saved sessions", |shell, _| {
        shell.lists().groups()[0].saved.len() == count
    });
    (opened, ids)
}

/// The ids the workspace lists as saved, and as archived.
fn lists(opened: &Opened, cx: &mut TestAppContext) -> (Vec<String>, Vec<String>) {
    opened.read(cx, |shell, _| {
        let group = &shell.lists().groups()[0];
        let ids = |rows: &[crate::sessions::SessionRow]| {
            let mut ids: Vec<String> = rows.iter().map(|row| row.id.clone()).collect();
            ids.sort();
            ids
        };
        (ids(&group.saved), ids(&group.archived))
    })
}

/// The notices the session in front shows: where the window says things.
fn notices(opened: &Opened, cx: &mut TestAppContext) -> Vec<String> {
    let front = opened.sessions[0].clone();
    cx.update(|cx| front.read(cx).notices.clone())
}

fn sorted(ids: &[&String]) -> Vec<String> {
    let mut ids: Vec<String> = ids.iter().map(|id| (*id).clone()).collect();
    ids.sort();
    ids
}

#[gpui::test]
fn an_archive_takes_the_row_at_once_and_a_restore_brings_it_back(cx: &mut TestAppContext) {
    let (opened, ids) = stored_window(cx, &["Kept", "Put away"]);
    let (kept, away) = (&ids[0], &ids[1]);
    // At once, before the change is made: out of the column, and on its way.
    let at_once = opened.update(cx, |shell, window, cx| {
        shell.archive_session(away, window, cx);
        (
            shell.lists().is_listed(away),
            shell.lists().moving().holds(away),
        )
    });
    assert_eq!(at_once, (false, true));
    opened.wait(cx, "the archive", |shell, _| {
        shell.lists().moving().is_empty()
    });
    assert_eq!(
        lists(&opened, cx),
        (sorted(&[kept]), Vec::new()),
        "read again after the change; the archived only in their view"
    );
    assert_eq!(
        notices(&opened, cx).last().map(String::as_str),
        Some("Archived Put away")
    );
    // The Archived view reads and lists it; Back leaves the view as it was
    // grouped.
    opened.update(cx, |shell, window, cx| {
        shell.show_view(SidebarList::Archived, window, cx);
    });
    opened.wait(cx, "the archived list", |shell, _| {
        !shell.lists().groups()[0].archived.is_empty()
    });
    assert_eq!(lists(&opened, cx), (sorted(&[kept]), sorted(&[away])));
    let view = opened.read(cx, |shell, _| shell.lists().archived_view());
    assert_eq!(view.len(), 1);
    assert_eq!(view[0].1[0].title, "Put away");
    opened.update(cx, |shell, _, cx| shell.leave_archived(cx));
    assert_eq!(
        opened.read(cx, |shell, _| shell.lists().view()),
        SidebarList::Workspaces
    );
    // Restore: out of the archived list at once, back in the saved one after.
    let at_once = opened.update(cx, |shell, _, cx| {
        shell.restore_session(away, cx);
        (
            shell.lists().groups()[0].archived.is_empty(),
            shell.lists().moving().holds(away),
        )
    });
    assert_eq!(at_once, (true, true));
    opened.wait(cx, "the restore", |shell, _| {
        shell.lists().moving().is_empty() && shell.lists().groups()[0].saved.len() == 2
    });
    assert_eq!(lists(&opened, cx), (sorted(&[kept, away]), Vec::new()));
}

#[gpui::test]
fn a_selection_is_archived_and_restored_together(cx: &mut TestAppContext) {
    let (opened, ids) = stored_window(cx, &["One", "Two", "Three"]);
    let picked = vec![ids[0].clone(), ids[2].clone()];
    let ask = picked.clone();
    let at_once = opened.update(cx, |shell, window, cx| {
        shell.archive_many(ask, window, cx);
        (
            shell.lists().is_listed(&picked[0]),
            shell.lists().moving().len(),
        )
    });
    assert_eq!(at_once, (false, 2));
    opened.wait(cx, "the batch", |shell, _| {
        shell.lists().moving().is_empty() && shell.lists().groups()[0].saved.len() == 1
    });
    opened.update(cx, |shell, window, cx| {
        shell.show_view(SidebarList::Archived, window, cx);
    });
    opened.wait(cx, "the archived list", |shell, _| {
        shell.lists().groups()[0].archived.len() == 2
    });
    assert_eq!(
        lists(&opened, cx),
        (sorted(&[&ids[1]]), sorted(&[&ids[0], &ids[2]]))
    );
    assert_eq!(
        notices(&opened, cx).last().map(String::as_str),
        Some("Archived 2 sessions")
    );
    let back = picked.clone();
    opened.update(cx, |shell, _, cx| shell.restore_many(&back, cx));
    opened.wait(cx, "the restore", |shell, _| {
        shell.lists().moving().is_empty() && shell.lists().groups()[0].saved.len() == 3
    });
    assert_eq!(
        notices(&opened, cx).last().map(String::as_str),
        Some("Restored 2 sessions")
    );
}

#[gpui::test]
fn archive_all_done_asks_first_and_names_where_they_go(cx: &mut TestAppContext) {
    let (opened, _) = stored_window(cx, &["One", "Two"]);
    opened.update(cx, |shell, window, cx| {
        shell.archive_all_done(0, window, cx);
    });
    opened.wait(cx, "the ask", |shell, _| shell.closing.is_up());
    let asked = opened.read(cx, |shell, _| {
        shell
            .closing
            .asked()
            .map(|(title, body)| (title.to_string(), body.to_string()))
    });
    let (title, body) = asked.unwrap();
    assert_eq!(title, "Archive 2 sessions?");
    assert_eq!(
        body,
        "They leave the sidebar and stay saved: search finds them and Archived brings them back."
    );
    opened.update(cx, |shell, window, cx| shell.answer_close(true, window, cx));
    opened.wait(cx, "the archive", |shell, _| {
        shell.lists().moving().is_empty() && shell.lists().groups()[0].saved.is_empty()
    });
}

#[gpui::test]
fn with_no_agents_an_archive_changes_nothing(cx: &mut TestAppContext) {
    let opened = super::window_of(cx, &[&[("s1", "One"), ("s2", "Two")]], &[(0, None)]);
    opened.update(cx, |shell, window, cx| {
        shell.archive_session("s2", window, cx);
    });
    assert!(opened.read(cx, |shell, _| shell.lists().is_listed("s2")));
    assert!(opened.read(cx, |shell, _| shell.lists().moving().is_empty()));
}
