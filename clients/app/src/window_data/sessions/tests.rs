//! The sidebar's sessions: this workspace's, worktrees, saved times, day groups, pins.

use super::*;

fn at(text: &str) -> chrono::DateTime<chrono::Utc> {
    chrono::DateTime::parse_from_rfc3339(text).unwrap().to_utc()
}

fn meta(id: &str, cwd: &str, timestamp: &str, title: Option<&str>) -> SessionMeta {
    SessionMeta {
        id: id.to_string(),
        timestamp: timestamp.to_string(),
        model: String::new(),
        cwd: cwd.to_string(),
        turns: 1,
        title: title.map(str::to_string),
        archived: false,
        pinned: None,
    }
}

#[test]
fn only_this_workspaces_sessions_are_listed_with_when_they_were_used() {
    let here = tempfile::tempdir().unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    let now = chrono::DateTime::parse_from_rfc3339("2026-10-17T12:00:00Z")
        .unwrap()
        .with_timezone(&chrono::Utc);
    let cwd = here.path().to_string_lossy().into_owned();
    let other = elsewhere.path().to_string_lossy().into_owned();
    let all = [
        meta(
            "a",
            &cwd,
            "2026-10-17T10:00:00Z",
            Some("map the shell card"),
        ),
        meta("b", &other, "2026-10-17T11:59:00Z", Some("elsewhere")),
        meta("c", &cwd, "2026-10-16T09:00:00Z", None),
    ];
    let listed = futures::executor::block_on(workspace_sessions(
        |n| std::future::ready(all.iter().take(n).cloned().collect()),
        here.path(),
    ));
    assert_eq!(
        rows(listed, now, Zone::Utc),
        [
            SessionRow {
                id: "a".to_string(),
                tree: None,
                title: "map the shell card".to_string(),
                when: "2h ago".to_string(),
                age: Age::Today,
                at: at("2026-10-17T10:00:00Z"),
                pinned: None,
            },
            SessionRow {
                id: "c".to_string(),
                tree: None,
                title: "New session".to_string(),
                when: "yesterday".to_string(),
                age: Age::Yesterday,
                at: at("2026-10-16T09:00:00Z"),
                pinned: None,
            },
        ]
    );
}

/// A session that ran in `<workspace>/.lulu/worktrees/<name>` is a session
/// of its workspace, listed with it and not as a workspace of its own (the
/// bug Codex had for months); another workspace's worktree is not.
#[test]
fn a_session_in_a_worktree_is_listed_under_its_workspace() {
    let here = tempfile::tempdir().unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    let tree = |root: &Path, name: &str| {
        root.join(".lulu/worktrees")
            .join(name)
            .to_string_lossy()
            .into_owned()
    };
    let cwd = here.path().to_string_lossy().into_owned();
    let all = [
        meta("a", &cwd, "2026-10-17T10:00:00Z", Some("in the folder")),
        meta(
            "b",
            &tree(here.path(), "ab12cd34"),
            "2026-10-17T11:00:00Z",
            Some("in a worktree"),
        ),
        meta(
            "c",
            &tree(elsewhere.path(), "ef56ab78"),
            "2026-10-17T11:30:00Z",
            Some("in another project's worktree"),
        ),
        meta(
            "d",
            &format!("{}/src", tree(here.path(), "gone0000")),
            "2026-10-17T09:00:00Z",
            None,
        ),
    ];
    let listed = futures::executor::block_on(workspace_sessions(
        |n| std::future::ready(all.iter().take(n).cloned().collect()),
        here.path(),
    ));
    let ids: Vec<&str> = listed.iter().map(|meta| meta.id.as_str()).collect();
    assert_eq!(ids, ["a", "b", "d"], "a worktree whose folder is gone too");
    let rows = rows(listed, at("2026-10-17T12:00:00Z"), Zone::Utc);
    assert_eq!(rows[0].tree, None);
    assert_eq!(
        rows[1].tree,
        Some(Tree {
            folder: PathBuf::from(tree(here.path(), "ab12cd34")),
            branch: None,
        })
    );
    assert!(rows[2].tree.is_some(), "a folder in the worktree is its");
    assert!(agent::sessions::same_directory(
        &tree(here.path(), "x"),
        here.path()
    ));
    assert!(!agent::sessions::same_directory(
        &tree(here.path(), "x"),
        elsewhere.path()
    ));
}

#[test]
fn a_row_carries_the_time_it_was_saved_and_an_unreadable_one_is_the_oldest() {
    let now = at("2026-10-17T12:00:00Z");
    let listed = rows(
        vec![
            meta("a", "/x", "2026-10-17T10:00:00Z", None),
            meta("b", "/x", "not a time", None),
        ],
        now,
        Zone::Utc,
    );
    assert_eq!(listed[0].at, at("2026-10-17T10:00:00Z"));
    assert_eq!(listed[1].at, chrono::DateTime::UNIX_EPOCH);
    assert_eq!(listed[1].age, Age::Older);
}

#[test]
fn a_session_falls_in_the_group_of_its_calendar_day_in_the_persons_zone() {
    let at = |text: &str| chrono::DateTime::parse_from_rfc3339(text).unwrap().to_utc();
    let utc = Zone::Utc;
    let now = at("2026-10-19T00:10:00Z");
    for (then, age) in [
        ("2026-10-19T00:05:00Z", Age::Today),
        ("2026-10-18T23:50:00Z", Age::Yesterday),
        ("2026-10-17T12:00:00Z", Age::Week),
        ("2026-10-12T12:00:00Z", Age::Week),
        ("2026-10-11T12:00:00Z", Age::Older),
        ("2026-10-19T09:00:00Z", Age::Today),
    ] {
        assert_eq!(Age::of(at(then), now, utc), age, "{then}");
    }
    // Ten minutes apart across midnight: two days.
    let (then, now) = (at("2026-10-18T23:55:00Z"), at("2026-10-19T00:05:00Z"));
    assert_eq!(Age::of(then, now, Zone::Utc), Age::Yesterday);
    assert_eq!(
        Age::ALL.map(Age::heading),
        ["Today", "Yesterday", "Last 7 days", "Older"]
    );
}
/// A folder whose sessions are all older than another folder's newest
/// [`LIST_LIMIT`] still lists them, and no more than the limit.
#[test]
fn sessions_older_than_another_folders_latest_are_still_found() {
    let here = tempfile::tempdir().unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    let cwd = here.path().to_string_lossy().into_owned();
    let other = elsewhere.path().to_string_lossy().into_owned();
    let mut all: Vec<SessionMeta> = (0..300)
        .map(|n| meta(&format!("other-{n}"), &other, "2026-10-17T10:00:00Z", None))
        .collect();
    all.extend((0..70).map(|n| meta(&format!("here-{n}"), &cwd, "2026-10-16T10:00:00Z", None)));
    let asked = std::cell::RefCell::new(Vec::new());
    let listed = futures::executor::block_on(workspace_sessions(
        |n| {
            asked.borrow_mut().push(n);
            std::future::ready(all.iter().take(n).cloned().collect())
        },
        here.path(),
    ));
    assert_eq!(listed.len(), LIST_LIMIT);
    assert_eq!(listed[0].id, "here-0", "newest first");
    assert_eq!(*asked.borrow(), [50, 200, 800]);

    let few = [meta("only", &other, "2026-10-17T10:00:00Z", None)];
    let none_here = futures::executor::block_on(workspace_sessions(
        |n| std::future::ready(few.iter().take(n).cloned().collect()),
        here.path(),
    ));
    assert!(none_here.is_empty(), "a store with no more ends the search");
}
/// A pin past the list's reach is listed after the rest, once, and only
/// in its own workspace.
#[test]
fn a_pin_the_list_did_not_reach_is_added_once_in_its_workspace() {
    let here = tempfile::tempdir().unwrap();
    let cwd = here.path().to_string_lossy().into_owned();
    let pinned = |id: &str, cwd: &str| SessionMeta {
        pinned: Some(1),
        ..meta(id, cwd, "2026-01-01T00:00:00Z", None)
    };
    let mut listed = vec![pinned("near", &cwd)];
    with_pins(
        &mut listed,
        &[
            pinned("old", &cwd),
            pinned("near", &cwd),
            pinned("away", "/elsewhere"),
        ],
        here.path(),
    );
    let ids: Vec<&str> = listed.iter().map(|meta| meta.id.as_str()).collect();
    assert_eq!(ids, ["near", "old"]);
}
