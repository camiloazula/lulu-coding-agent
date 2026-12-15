//! The directory's tests: rows, their order, the fold, needs-you, archived and groups.

use super::*;

mod by_time;

/// [`super::entries`] of a workspace whose folders have not been read.
fn entries(
    saved: &[SessionRow],
    open: &[LiveSession],
    front: Option<usize>,
) -> Vec<DirectoryEntry> {
    super::entries(Path::new("/w"), &GitMap::new(), saved, open, front)
}

/// Where a folder stands with git, as the shell's read leaves it.
fn status(branch: &str, changed: usize, ahead: usize) -> WorktreeStatus {
    WorktreeStatus {
        branch: Some(branch.to_string()),
        changed,
        ahead,
    }
}

fn at(text: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(text).unwrap().to_utc()
}

fn row(id: &str, title: &str, when: &str, saved: &str) -> SessionRow {
    SessionRow {
        id: id.to_string(),
        tree: None,
        title: title.to_string(),
        when: when.to_string(),
        age: Age::Today,
        at: at(saved),
        pinned: None,
    }
}

/// A row saved at 10:00 on the day the tests read.
fn saved_row(id: &str, title: &str, when: &str) -> SessionRow {
    row(id, title, when, "2026-10-20T10:00:00Z")
}

fn open(slot: usize, id: Option<&str>, title: &str, state: SessionActivity) -> LiveSession {
    LiveSession {
        slot,
        id: id.map(str::to_string),
        title: title.to_string(),
        state,
        active: None,
        tree: None,
    }
}

fn titles(rows: &[DirectoryEntry]) -> Vec<&str> {
    rows.iter().map(|row| row.title.as_str()).collect()
}

fn tree(branch: Option<&str>) -> Tree {
    Tree {
        folder: PathBuf::from("/w/.lulu/worktrees/ab12cd34"),
        branch: branch.map(str::to_string),
    }
}

/// A worktree session's meta, the words of its tooltip, is its state or
/// its time and then its whole branch; one with no branch read yet shows
/// the state or the time only.
#[test]
fn a_session_in_a_worktree_names_its_whole_branch_after_the_state_or_the_time() {
    let mut in_tree = saved_row("a", "chips", "2h ago");
    in_tree.tree = Some(tree(Some("lulu/chips-wrap")));
    let mut unread = saved_row("b", "unread", "3h ago");
    unread.tree = Some(tree(None));
    let rows = entries(&[in_tree.clone(), unread], &[], None);
    let chips = rows.iter().find(|row| row.title == "chips").unwrap();
    assert_eq!(chips.meta, "2h ago · lulu/chips-wrap");
    assert!(chips.tree.is_some(), "the slot needs no branch");
    let unread = rows.iter().find(|row| row.title == "unread").unwrap();
    assert_eq!(unread.meta, "3h ago");
    assert!(unread.tree.is_some());

    // Open and running: the state, then the branch of the agent's folder,
    // fresher than the row's, which is the one kept.
    let mut running = open(0, Some("a"), "chips", SessionActivity::Running);
    running.tree = Some(tree(Some("lulu/renamed")));
    let rows = entries(&[in_tree], &[running], None);
    assert_eq!(rows[0].meta, "running · lulu/renamed");
    assert_eq!(
        rows[0]
            .tree
            .as_ref()
            .and_then(|tree| tree.branch.as_deref()),
        Some("lulu/renamed")
    );

    // Not saved yet: as new as it is.
    let mut fresh = open(0, None, "New session", SessionActivity::Idle);
    fresh.tree = Some(tree(Some("lulu/ab12cd34")));
    assert_eq!(
        entries(&[], &[fresh], Some(0))[0].meta,
        "now · lulu/ab12cd34"
    );

    // The branch is never cut.
    let mut long = saved_row("c", "long", "5d ago");
    long.tree = Some(tree(Some("lulu/a-very-long-branch-name")));
    assert_eq!(
        entries(&[long], &[], None)[0].meta,
        "5d ago · lulu/a-very-long-branch-name"
    );
}

/// The tooltip says the state or the time, then the branch, then how many
/// files are changed (while any is) or how many commits are not pushed
/// (once the folder is clean), the singular for one. A session in a
/// worktree is read in the worktree's folder, any other in the workspace's.
#[test]
fn the_tooltip_adds_the_branch_and_the_counts_of_the_folder_the_session_works_in() {
    let workspace = Path::new("/w");
    let mut git = GitMap::new();
    git.insert(workspace.to_path_buf(), status("main", 3, 0));
    git.insert(tree(None).folder, status("lulu/chips-wrap", 0, 2));
    let mut in_tree = saved_row("a", "chips", "3h ago");
    in_tree.tree = Some(tree(None));
    let plain = saved_row("b", "plain", "1h ago");
    let rows = super::entries(workspace, &git, &[in_tree, plain], &[], None);
    let by = |title: &str| rows.iter().find(|row| row.title == title).unwrap();
    assert_eq!(by("plain").meta, "1h ago · main · 3 files changed");
    assert_eq!(by("plain").git, Some(status("main", 3, 0)));
    assert_eq!(
        by("chips").meta,
        "3h ago · lulu/chips-wrap · 2 commits ahead",
        "the worktree's own folder, not the workspace's"
    );
    assert_eq!(by("chips").git, Some(status("lulu/chips-wrap", 0, 2)));

    // The singular, the state in the place of the time, and dirty winning
    // over ahead.
    git.insert(workspace.to_path_buf(), status("main", 1, 4));
    let running = open(0, Some("b"), "plain", SessionActivity::Running);
    let rows = super::entries(
        workspace,
        &git,
        &[saved_row("b", "plain", "1h ago")],
        &[running],
        None,
    );
    assert_eq!(rows[0].meta, "running · main · 1 file changed");
    git.insert(workspace.to_path_buf(), status("main", 0, 1));
    let unsaved = [open(0, None, "New", SessionActivity::Idle)];
    assert_eq!(
        super::entries(workspace, &git, &[], &unsaved, None)[0].meta,
        "now · main · 1 commit ahead"
    );
    // Clean: the branch alone; unread, or not a repository: nothing added.
    git.insert(workspace.to_path_buf(), status("main", 0, 0));
    let old = [saved_row("c", "c", "5d ago")];
    assert_eq!(
        super::entries(workspace, &git, &old, &[], None)[0].meta,
        "5d ago · main"
    );
    let unread = super::entries(workspace, &GitMap::new(), &old, &[], None);
    assert_eq!((unread[0].meta.as_str(), &unread[0].git), ("5d ago", &None));
}

/// A mirror in Needs you and a row of the By time view are the same row
/// again: they carry the git state and the words of the row they mirror.
#[test]
fn needs_you_and_by_time_rows_carry_the_git_state() {
    let workspace = Path::new("/w");
    let mut git = GitMap::new();
    git.insert(workspace.to_path_buf(), status("main", 2, 0));
    let rows = super::entries(
        workspace,
        &git,
        &[saved_row("a", "chips", "2h ago")],
        &[open(0, Some("a"), "chips", SessionActivity::Done)],
        None,
    );
    let groups = [(0, "lulu", rows.as_slice())];
    let needs = needs_you(groups);
    assert_eq!(needs[0].1.git, Some(status("main", 2, 0)));
    assert_eq!(needs[0].1.meta, "done · main · 2 files changed");
    let days = by_time(groups, &HashSet::<Age>::new(), now(), Zone::Utc);
    let (_, row) = &days[0].rows[0];
    assert_eq!(row.git, Some(status("main", 2, 0)));
    assert_eq!(row.meta, "done · main · 2 files changed");
}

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
fn a_saved_session_shows_when_it_was_used_until_it_is_open_and_doing_something() {
    let saved = [
        saved_row("a", "first", "2h ago"),
        saved_row("b", "second", "yesterday"),
    ];
    let rows = entries(
        &saved,
        &[open(0, Some("b"), "second", SessionActivity::Running)],
        Some(0),
    );
    let first = rows.iter().find(|row| row.title == "first").unwrap();
    assert_eq!(first.meta, "2h ago");
    assert_eq!(first.slot, None);
    assert!(!first.current);
    let second = rows.iter().find(|row| row.title == "second").unwrap();
    assert_eq!(second.meta, "running");
    assert_eq!(second.slot, Some(0));
    assert!(
        second.current,
        "the open session in front is the current one"
    );
}

#[test]
fn an_open_session_not_saved_yet_is_as_new_as_it_is_under_its_first_message() {
    let saved = [saved_row("a", "first", "2h ago")];
    let rows = entries(
        &saved,
        &[
            open(0, None, "New session", SessionActivity::Idle),
            open(1, None, "fix the bridge", SessionActivity::Running),
        ],
        Some(0),
    );
    assert_eq!(titles(&rows), ["fix the bridge", "New session", "first"]);
    assert_eq!(rows[0].meta, "running");
    assert_eq!(
        rows[1].meta, "now",
        "a session with nothing to say is just now's"
    );
    assert!(rows[1].current && !rows[0].current);
}

#[test]
fn a_session_saved_by_its_first_turn_is_one_row_not_two() {
    let saved = [saved_row("a", "say hello", "just now")];
    let rows = entries(
        &saved,
        &[open(0, Some("a"), "say hello", SessionActivity::Done)],
        Some(0),
    );
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].meta, "done");
    assert_eq!(rows[0].state, SessionActivity::Done);
}

#[test]
fn sessions_are_one_list_by_last_activity_open_or_saved() {
    let saved = [
        row("a", "oldest", "3h ago", "2026-10-20T08:00:00Z"),
        row("b", "newest", "1h ago", "2026-10-20T10:00:00Z"),
        row("c", "middle", "2h ago", "2026-10-20T09:00:00Z"),
    ];
    assert_eq!(
        titles(&entries(&saved, &[], None)),
        ["newest", "middle", "oldest"],
        "saved sessions, newest first, whatever order they come in"
    );
    // Clicked open and not written in: it keeps its place, in front or not.
    let opened = [open(0, Some("a"), "oldest", SessionActivity::Idle)];
    assert_eq!(
        titles(&entries(&saved, &opened, Some(0))),
        ["newest", "middle", "oldest"],
        "opening a session moves no row"
    );
}

#[test]
fn a_turn_started_or_a_question_asked_puts_a_session_on_top_of_its_workspace() {
    let saved = [
        row("a", "oldest", "3h ago", "2026-10-20T08:00:00Z"),
        row("b", "newest", "1h ago", "2026-10-20T10:00:00Z"),
    ];
    let mut running = open(0, Some("a"), "oldest", SessionActivity::Running);
    running.active = Some(at("2026-10-20T10:30:00Z"));
    let rows = entries(&saved, &[running], Some(1));
    assert_eq!(titles(&rows), ["oldest", "newest"]);
    assert_eq!(rows[0].at, at("2026-10-20T10:30:00Z"));
    // An event older than the save does not pull the row down: the
    // newer of the two counts.
    let mut earlier = open(0, Some("b"), "newest", SessionActivity::Idle);
    earlier.active = Some(at("2026-10-20T07:00:00Z"));
    let rows = entries(&saved, &[earlier], None);
    assert_eq!(titles(&rows), ["newest", "oldest"]);
    assert_eq!(rows[0].at, at("2026-10-20T10:00:00Z"));
}

#[test]
fn a_tie_keeps_the_order_the_memory_capability_lists_them_in() {
    let saved = [
        saved_row("a", "listed first", "1h ago"),
        saved_row("b", "listed second", "1h ago"),
    ];
    assert_eq!(
        titles(&entries(&saved, &[], None)),
        ["listed first", "listed second"]
    );
}

fn many(count: usize) -> Vec<DirectoryEntry> {
    let saved: Vec<SessionRow> = (0..count)
        .map(|n| {
            row(
                &format!("s-{n}"),
                &format!("Session {n}"),
                "1h ago",
                &format!("2026-10-20T{:02}:00:00Z", 23 - n),
            )
        })
        .collect();
    entries(&saved, &[], None)
}

#[test]
fn the_newest_six_are_shown_and_the_fold_counts_the_rest() {
    let list = listing(many(10), false);
    assert_eq!(list.shown().len(), SHOWN);
    assert_eq!(list.shown()[0].title, "Session 0");
    assert_eq!(list.shown()[5].title, "Session 5");
    assert_eq!(list.hidden(), 4);
    assert!(list.can_fold());
    assert!(list.hides("s-6") && !list.hides("s-5") && !list.hides("nope"));

    let all = listing(many(10), true);
    assert_eq!(all.shown().len(), 10);
    assert_eq!(all.hidden(), 0);
    assert!(all.can_fold(), "open, it still offers `Show fewer`");
    assert!(!all.hides("s-9"));
}

#[test]
fn six_sessions_or_fewer_have_no_fold() {
    for count in [0, 1, SHOWN] {
        let list = listing(many(count), false);
        assert_eq!(list.shown().len(), count);
        assert_eq!(list.hidden(), 0);
        assert!(!list.can_fold(), "{count} sessions");
    }
    assert!(listing(many(SHOWN + 1), false).can_fold());
}

fn group_entries(states: &[(&str, SessionActivity, &str)]) -> Vec<DirectoryEntry> {
    let saved: Vec<SessionRow> = states
        .iter()
        .map(|(title, _, saved)| row(title, title, "1h ago", saved))
        .collect();
    let opens: Vec<LiveSession> = states
        .iter()
        .enumerate()
        .map(|(slot, (title, state, _))| open(slot, Some(title), title, *state))
        .collect();
    entries(&saved, &opens, None)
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

fn archived_row(id: &str, saved: &str, when: &str, age: Age) -> SessionRow {
    SessionRow {
        id: id.to_string(),
        tree: None,
        title: format!("Session {id}"),
        when: when.to_string(),
        age,
        at: at(saved),
        pinned: None,
    }
}

#[test]
fn the_archived_view_lists_every_workspace_by_time_under_the_day_groups() {
    let lulu = [
        archived_row("a", "2026-10-20T10:00:00Z", "2h ago", Age::Today),
        archived_row("b", "2026-10-10T10:00:00Z", "10 days ago", Age::Older),
    ];
    let coco = [
        archived_row("c", "2026-10-20T11:00:00Z", "1h ago", Age::Today),
        archived_row("d", "2026-10-19T09:00:00Z", "yesterday", Age::Yesterday),
    ];
    let view = archived([
        (0, "lulu-coding-agent", lulu.as_slice()),
        (1, "coco-mcp", coco.as_slice()),
    ]);
    let seen: Vec<_> = view
        .iter()
        .map(|(age, rows)| {
            (
                age.heading(),
                rows.iter()
                    .map(|row| {
                        (
                            row.id.as_str(),
                            row.group,
                            row.meta.as_str(),
                            row.workspace.as_str(),
                        )
                    })
                    .collect::<Vec<_>>(),
            )
        })
        .collect();
    assert_eq!(
        seen,
        [
            (
                "Today",
                vec![
                    ("c", 1, "1h ago", "coco-mcp"),
                    ("a", 0, "2h ago", "lulu-coding-agent")
                ]
            ),
            ("Yesterday", vec![("d", 1, "yesterday", "coco-mcp")]),
            ("Older", vec![("b", 0, "10 days ago", "lulu-coding-agent")]),
        ],
        "newest first across workspaces; Last 7 days has nothing and is left out"
    );
}

#[test]
fn nothing_archived_is_an_empty_view_and_a_row_without_a_time_has_an_empty_meta() {
    assert!(archived([(0, "lulu", [].as_slice())]).is_empty());
    let rows = [archived_row("a", "2026-10-20T10:00:00Z", "", Age::Today)];
    let view = archived([(0, "lulu", rows.as_slice())]);
    assert_eq!(view[0].1[0].meta, "");
    assert_eq!(view[0].1[0].workspace, "lulu");
}

#[test]
fn a_tie_in_the_archived_view_keeps_the_order_of_the_workspaces() {
    let one = [archived_row(
        "a",
        "2026-10-20T10:00:00Z",
        "2h ago",
        Age::Today,
    )];
    let two = [archived_row(
        "b",
        "2026-10-20T10:00:00Z",
        "2h ago",
        Age::Today,
    )];
    let view = archived([(0, "one", one.as_slice()), (1, "two", two.as_slice())]);
    let ids: Vec<_> = view[0].1.iter().map(|row| row.id.as_str()).collect();
    assert_eq!(ids, ["a", "b"]);
}

#[test]
fn archive_all_done_takes_the_saved_sessions_that_are_not_in_use() {
    let rows = group_entries(&[
        ("running", SessionActivity::Running, "2026-10-20T12:00:00Z"),
        ("waiting", SessionActivity::Waiting, "2026-10-20T11:00:00Z"),
        ("done", SessionActivity::Done, "2026-10-20T10:00:00Z"),
        ("stopped", SessionActivity::Stopped, "2026-10-20T09:00:00Z"),
        ("idle", SessionActivity::Idle, "2026-10-20T08:00:00Z"),
    ]);
    let titles: Vec<_> = archivable(&rows)
        .into_iter()
        .map(|entry| entry.title.as_str())
        .collect();
    assert_eq!(titles, ["done", "stopped", "idle"]);
    // A session with nothing said yet has nothing on disk to put away.
    let unsaved = entries(
        &[],
        &[open(0, None, "New session", SessionActivity::Idle)],
        Some(0),
    );
    assert!(archivable(&unsaved).is_empty());
}

#[test]
fn a_read_issued_before_a_change_is_dropped_whenever_it_lands() {
    let mut fence = Fence::default();
    // A read is in flight when a session is archived.
    let early = fence.issue();
    let during = fence.issue();
    fence.settle();
    // The read the change asks for is issued after it.
    let after = fence.issue();
    // They land in any order: the later one first, then the stale ones.
    assert!(fence.admits(after));
    assert!(!fence.admits(early), "issued before the change");
    assert!(!fence.admits(during), "issued while it was being made");
    // Reads with no change between them are all current.
    let (first, second) = (fence.issue(), fence.issue());
    assert!(fence.admits(first) && fence.admits(second));
    fence.settle();
    assert!(!fence.admits(second));
    assert!(fence.admits(fence.issued + 1));
}

#[test]
fn of_two_reads_of_a_list_the_older_landing_last_is_dropped() {
    let mut fence = Fence::default();
    let (here, there) = (Path::new("/w/a"), Path::new("/w/b"));
    let (older, newer) = (fence.issue(), fence.issue());
    assert!(fence.lands(newer, here, false));
    assert!(
        !fence.lands(older, here, false),
        "the newer one landed first"
    );
    // Another list, or the archived one of the same folder, is apart.
    assert!(fence.lands(older, there, false));
    assert!(fence.lands(older, here, true));
    // In order, both land; a change still drops what was issued before it.
    let (first, second) = (fence.issue(), fence.issue());
    assert!(fence.lands(first, here, false) && fence.lands(second, here, false));
    let before = fence.issue();
    fence.settle();
    assert!(!fence.lands(before, there, false));
}

#[test]
fn a_turn_that_runs_or_waits_is_in_use_and_nothing_else_is() {
    for (state, busy) in [
        (SessionActivity::Idle, false),
        (SessionActivity::Running, true),
        (SessionActivity::Waiting, true),
        (SessionActivity::Stopped, false),
        (SessionActivity::Done, false),
    ] {
        assert_eq!(state.busy(), busy, "{state:?}");
    }
    assert_eq!(SidebarList::default(), SidebarList::Workspaces);
    assert_eq!(
        [
            SidebarList::Workspaces,
            SidebarList::Time,
            SidebarList::Archived
        ]
        .map(SidebarList::words),
        ["By project", "By time", "Archived"]
    );
}

/// The moment the By time tests look at the lists: noon on the day the rest
/// of the tests read.
fn now() -> DateTime<Utc> {
    at("2026-10-20T12:00:00Z")
}

#[test]
fn a_group_is_named_by_its_folder_and_found_by_the_folder_it_resolves_to() {
    let here = tempfile::tempdir().unwrap();
    let folder = here.path().join("lulu-coding-agent");
    std::fs::create_dir(&folder).unwrap();
    let source = here.path().join("lib");
    std::fs::create_dir(&source).unwrap();
    let groups = [WorkspaceGroup::new(
        folder.clone(),
        &agent::Config::default(),
    )];
    assert_eq!(groups[0].name, "lulu-coding-agent");
    let named = agent::Config {
        projects: vec![agent::config::ProjectConfig {
            name: "lulu".to_string(),
            folders: vec![folder.clone(), source],
            guides: None,
        }],
        ..agent::Config::default()
    };
    assert_eq!(
        WorkspaceGroup::new(folder.clone(), &named).name,
        "lulu",
        "a project's primary is named by the project"
    );
    assert_eq!(
        project_name(&named, here.path()),
        here.path().file_name().unwrap().to_string_lossy(),
        "a source is named by its folder"
    );
    assert_eq!(position(&groups, &folder), Some(0));
    assert_eq!(
        position(&groups, &folder.join("..").join("lulu-coding-agent")),
        Some(0)
    );
    assert_eq!(position(&groups, here.path()), None);
}

fn pinned_row(id: &str, saved: &str, pin: Option<u64>) -> SessionRow {
    SessionRow {
        pinned: pin,
        ..row(id, id, "", saved)
    }
}

/// Pinned lists the pinned rows of every workspace in pin order, not by
/// activity, naming their workspace; the row in front keeps its bar
/// there, and the workspace's list and the By time view leave the pins
/// out (the rail still has the open ones).
#[test]
fn a_pinned_session_moves_to_pinned_in_pin_order() {
    let lulu_rows = [
        pinned_row("new", "2026-10-20T11:00:00Z", Some(3)),
        pinned_row("plain", "2026-10-20T10:30:00Z", None),
        pinned_row("old", "2026-10-01T10:00:00Z", Some(1)),
    ];
    let coco_rows = [pinned_row("mid", "2026-10-20T09:00:00Z", Some(2))];
    let open = [LiveSession {
        slot: 0,
        ..open(0, Some("new"), "new", SessionActivity::Waiting)
    }];
    let lulu = super::entries(
        Path::new("/w/lulu"),
        &GitMap::new(),
        &lulu_rows,
        &open,
        Some(0),
    );
    let coco = super::entries(
        Path::new("/w/coco"),
        &GitMap::new(),
        &coco_rows,
        &[],
        Some(0),
    );
    let moved = pinned([(0, "lulu", lulu.as_slice()), (1, "coco", coco.as_slice())]);
    let ids: Vec<(usize, &str)> = moved
        .iter()
        .map(|(at, entry)| (*at, entry.id.as_deref().unwrap()))
        .collect();
    assert_eq!(ids, [(0, "old"), (1, "mid"), (0, "new")]);
    assert!(moved[2].1.current, "the session in front is marked here");
    assert_eq!(moved[1].1.workspace.as_deref(), Some("coco"));
    assert_eq!(
        moved[2].1.state,
        SessionActivity::Waiting,
        "the row keeps its state"
    );

    let list = listing(lulu.clone(), false);
    assert_eq!(titles(&list.entries), ["plain"], "the pins left the list");
    assert_eq!(titles(&list.pinned), ["new", "old"]);
    assert_eq!(titles(&list.by_activity()), ["new", "plain", "old"]);
    assert!(!list.hides("old"));
    let days = by_time(
        [(0, "lulu", lulu.as_slice()), (1, "coco", coco.as_slice())],
        &HashSet::new(),
        at("2026-10-20T12:00:00Z"),
        Zone::Utc,
    );
    let in_days: Vec<&str> = days
        .iter()
        .flat_map(|day| day.rows.iter().map(|(_, entry)| entry.title.as_str()))
        .collect();
    assert_eq!(in_days, ["plain"]);
    assert!(pinned([(0, "lulu", &lulu[1..2])]).is_empty());
}
