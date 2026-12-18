//! Needs you: the sessions that wait on you, mirrored across the
//! workspaces, and the badge that counts them.

use super::*;

/// Needs you names the workspace in the row's `workspace`, and keeps the
/// worktree and its branch in the meta; a row of the workspace's own list
/// names none.
#[test]
fn needs_you_names_the_workspace_apart_from_the_meta_and_keeps_the_worktree() {
    let mut row = saved_row("a", "chips", "2h ago");
    row.tree = Some(tree(Some("lulu/chips")));
    let mut done = open(0, Some("a"), "chips", SessionActivity::Done);
    done.tree = Some(tree(Some("lulu/chips")));
    let rows = entries(&[row], &[done], None);
    assert_eq!(rows[0].workspace, None);
    let needs = needs_you([(0, "lulu", rows.as_slice())]);
    assert_eq!(needs[0].1.meta, "done · lulu/chips");
    assert_eq!(needs[0].1.workspace.as_deref(), Some("lulu"));
    assert!(needs[0].1.tree.is_some());
    let plain = entries(
        &[saved_row("b", "plain", "1h ago")],
        &[open(0, Some("b"), "plain", SessionActivity::Done)],
        None,
    );
    let needs = needs_you([(0, "lulu", plain.as_slice())]);
    assert_eq!(needs[0].1.meta, "done");
    assert_eq!(needs[0].1.workspace.as_deref(), Some("lulu"));
}

#[test]
fn needs_you_mirrors_what_waits_across_workspaces_newest_first() {
    let lulu = group_entries(&[
        ("running", SessionActivity::Running, "2026-10-20T12:00:00Z"),
        ("done", SessionActivity::Done, "2026-10-20T09:00:00Z"),
        ("idle", SessionActivity::Idle, "2026-10-20T11:00:00Z"),
    ]);
    let coco = group_entries(&[
        ("waiting", SessionActivity::Waiting, "2026-10-20T10:00:00Z"),
        ("stopped", SessionActivity::Stopped, "2026-10-20T08:00:00Z"),
    ]);
    let mirror = needs_you([
        (0, "lulu-coding-agent", lulu.as_slice()),
        (1, "coco-mcp", coco.as_slice()),
    ]);
    let seen: Vec<_> = mirror
        .iter()
        .map(|(at, entry)| {
            (
                *at,
                entry.title.as_str(),
                entry.meta.as_str(),
                entry.workspace.as_deref().unwrap_or_default(),
            )
        })
        .collect();
    assert_eq!(
        seen,
        [
            (1, "waiting", "waiting on you", "coco-mcp"),
            (0, "done", "done", "lulu-coding-agent"),
            (1, "stopped", "stopped early", "coco-mcp"),
        ],
        "a running or idle session is not mirrored"
    );
    // A mirror: the rows keep their place and their own meta, and name no
    // workspace in their own list.
    assert_eq!(lulu[0].meta, "running");
    assert_eq!(coco[0].meta, "waiting on you");
    assert_eq!(coco[0].workspace, None);
    assert_eq!(mirror[0].1.id.as_deref(), Some("waiting"));
    assert_eq!(mirror[0].1.slot, coco[0].slot);
}

#[test]
fn a_mirror_is_never_the_row_in_front() {
    let saved = [saved_row("a", "waits", "1h ago")];
    let rows = entries(
        &saved,
        &[open(0, Some("a"), "waits", SessionActivity::Waiting)],
        Some(0),
    );
    assert!(
        rows[0].current,
        "in its workspace the session in front is current"
    );
    let mirror = needs_you([(0, "lulu", rows.as_slice())]);
    assert!(!mirror[0].1.current, "its mirror is not");
}

#[test]
fn needs_you_lists_a_session_the_fold_hides_and_is_empty_with_nothing_waiting() {
    let mut states: Vec<(String, SessionActivity, String)> = (0..8)
        .map(|n| {
            (
                format!("s-{n}"),
                SessionActivity::Idle,
                format!("2026-10-20T{:02}:00:00Z", 20 - n),
            )
        })
        .collect();
    let rows = |states: &[(String, SessionActivity, String)]| {
        let borrowed: Vec<(&str, SessionActivity, &str)> = states
            .iter()
            .map(|(title, state, saved)| (title.as_str(), *state, saved.as_str()))
            .collect();
        group_entries(&borrowed)
    };
    assert!(needs_you([(0, "lulu", rows(&states).as_slice())]).is_empty());
    states[7].1 = SessionActivity::Waiting;
    let all = rows(&states);
    assert!(listing(all.clone(), false).hides("s-7"));
    let mirror = needs_you([(0, "lulu", all.as_slice())]);
    assert_eq!(mirror.len(), 1);
    assert_eq!(mirror[0].1.title, "s-7");
}

#[test]
fn the_badge_counts_the_sessions_waiting_on_you_and_nothing_else() {
    let sessions = [
        open(0, Some("a"), "a", SessionActivity::Waiting),
        open(1, Some("b"), "b", SessionActivity::Running),
        open(2, Some("c"), "c", SessionActivity::Waiting),
        open(3, Some("d"), "d", SessionActivity::Stopped),
    ];
    assert_eq!(waiting(&sessions), 2);
    assert_eq!(waiting(&[]), 0);
}
