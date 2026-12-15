//! The By time view: its day groups, the day a row falls in, and each day's fold.

use super::*;

/// A saved row saved at `saved`, which says `when` it was used.
fn dated(id: &str, when: &str, saved: &str) -> SessionRow {
    row(id, id, when, saved)
}

fn by_time_of(groups: &[(usize, &str, &[DirectoryEntry])]) -> Vec<Day> {
    by_time(groups.iter().copied(), &HashSet::new(), now(), Zone::Utc)
}

fn day_titles(day: &Day) -> Vec<&str> {
    day.rows
        .iter()
        .map(|(_, entry)| entry.title.as_str())
        .collect()
}

#[test]
fn by_time_lists_every_workspaces_rows_under_the_day_groups_newest_first() {
    let lulu = entries(
        &[
            dated("l-today", "2h ago", "2026-10-20T10:00:00Z"),
            dated("l-old", "30d ago", "2026-09-20T10:00:00Z"),
        ],
        &[],
        None,
    );
    let coco = entries(
        &[
            dated("c-today", "1h ago", "2026-10-20T11:00:00Z"),
            dated("c-week", "3d ago", "2026-10-17T10:00:00Z"),
        ],
        &[],
        None,
    );
    let days = by_time_of(&[(0, "lulu", &lulu), (1, "coco", &coco)]);
    // Yesterday has nothing in it, so it is not a group.
    assert_eq!(
        days.iter().map(|day| day.age).collect::<Vec<_>>(),
        [Age::Today, Age::Week, Age::Older]
    );
    assert_eq!(day_titles(&days[0]), ["c-today", "l-today"], "newest first");
    assert_eq!(days[0].rows[0].0, 1, "each row knows its workspace");
    assert_eq!(days[0].rows[1].0, 0);
    assert_eq!(day_titles(&days[1]), ["c-week"]);
    assert_eq!(day_titles(&days[2]), ["l-old"]);
}

#[test]
fn a_by_time_row_names_its_workspace_apart_from_its_tooltip_words() {
    let lulu = entries(
        &[
            dated("idle", "2h ago", "2026-10-20T10:00:00Z"),
            dated("busy", "5h ago", "2026-10-20T07:00:00Z"),
            dated("old", "20d ago", "2026-09-30T10:00:00Z"),
            dated("yesterday", "26h ago", "2026-10-19T10:00:00Z"),
        ],
        &[open(0, Some("busy"), "busy", SessionActivity::Running)],
        None,
    );
    let days = by_time_of(&[(0, "lulu", &lulu)]);
    let rows: Vec<(&str, Option<&str>)> = days
        .iter()
        .flat_map(|day| {
            day.rows
                .iter()
                .map(|(_, entry)| (entry.meta.as_str(), entry.workspace.as_deref()))
        })
        .collect();
    assert_eq!(
        rows,
        [
            ("2h ago", Some("lulu")),
            ("running", Some("lulu")),
            ("26h ago", Some("lulu")),
            ("20d ago", Some("lulu")),
        ]
    );
    // The rows of the workspaces' own lists are untouched.
    assert_eq!(lulu[0].meta, "2h ago");
    assert_eq!(lulu[0].workspace, None);
}

#[test]
fn a_row_is_in_the_day_its_activity_falls_in_as_of_now_not_as_of_when_it_was_read() {
    let rows = entries(
        &[dated("late", "12m ago", "2026-10-20T23:50:00Z")],
        &[],
        None,
    );
    let at = |now: &str| {
        by_time(
            [(0, "lulu", rows.as_slice())],
            &HashSet::<Age>::new(),
            at(now),
            Zone::Utc,
        )[0]
        .age
    };
    // Saved at 23:50: today until midnight, yesterday's at 00:10.
    assert_eq!(at("2026-10-20T23:59:00Z"), Age::Today);
    assert_eq!(at("2026-10-21T00:10:00Z"), Age::Yesterday);
    assert_eq!(at("2026-10-22T00:10:00Z"), Age::Week);
    assert_eq!(at("2026-10-29T00:10:00Z"), Age::Older);
    // A time ahead of now (a clock that moved back) is today's.
    assert_eq!(at("2026-10-20T10:00:00Z"), Age::Today);
}

#[test]
fn a_waiting_session_that_began_yesterday_is_yesterdays_and_one_not_saved_yet_is_todays() {
    let saved = [dated("a", "5d ago", "2026-10-15T10:00:00Z")];
    let mut waiting = open(0, Some("a"), "a", SessionActivity::Waiting);
    // The question arrived at 23:50 the night before.
    waiting.active = Some(at("2026-10-19T23:50:00Z"));
    let rows = entries(&saved, &[waiting], None);
    let days = by_time_of(&[(0, "lulu", &rows)]);
    assert_eq!(days[0].age, Age::Yesterday, "{days:?}");
    assert_eq!(days[0].rows[0].1.meta, "waiting on you");
    assert_eq!(days[0].rows[0].1.workspace.as_deref(), Some("lulu"));
    // Clicked open and left alone it keeps its day.
    let still = entries(
        &saved,
        &[open(0, Some("a"), "a", SessionActivity::Idle)],
        None,
    );
    assert_eq!(by_time_of(&[(0, "lulu", &still)])[0].age, Age::Week);
    // One not saved yet is as new as it is: its time is ahead of now.
    let fresh = entries(
        &[],
        &[open(0, None, "New session", SessionActivity::Idle)],
        Some(0),
    );
    let days = by_time_of(&[(0, "lulu", &fresh)]);
    assert_eq!(days[0].age, Age::Today);
    assert_eq!(days[0].rows[0].1.meta, "now");
    assert_eq!(days[0].rows[0].1.workspace.as_deref(), Some("lulu"));
}

#[test]
fn each_day_group_folds_at_six_on_its_own() {
    let today: Vec<SessionRow> = (0..9)
        .map(|n| {
            dated(
                &format!("t-{n}"),
                "1h ago",
                &format!("2026-10-20T{:02}:00:00Z", 11 - n),
            )
        })
        .collect();
    let older: Vec<SessionRow> = (0..3)
        .map(|n| {
            dated(
                &format!("o-{n}"),
                "30d ago",
                &format!("2026-09-20T{:02}:00:00Z", 20 - n),
            )
        })
        .collect();
    let rows = entries(&[today, older].concat(), &[], None);
    let days = by_time_of(&[(0, "lulu", &rows)]);
    assert_eq!(days[0].shown().len(), SHOWN);
    assert_eq!(days[0].hidden(), 3);
    assert!(days[0].can_fold());
    assert!(days[0].hides("t-6") && !days[0].hides("t-5"));
    assert!(
        !days[1].can_fold() && days[1].hidden() == 0,
        "three are few"
    );
    // Opening one group's fold leaves the other as it was.
    let days = by_time(
        [(0, "lulu", rows.as_slice())],
        &HashSet::from([Age::Today]),
        now(),
        Zone::Utc,
    );
    assert_eq!(days[0].shown().len(), 9);
    assert_eq!(days[0].hidden(), 0);
    assert!(days[0].can_fold(), "open, it still offers `Show fewer`");
    assert!(!days[0].hides("t-8"));
}

#[test]
fn needs_you_is_still_the_state_rows_with_the_workspace_and_by_time_does_not_move_them() {
    let lulu = group_entries(&[
        ("waiting", SessionActivity::Waiting, "2026-10-20T09:00:00Z"),
        ("idle", SessionActivity::Idle, "2026-10-20T10:00:00Z"),
    ]);
    let needs = needs_you([(0, "lulu", lulu.as_slice())]);
    let days = by_time_of(&[(0, "lulu", &lulu)]);
    // The mirror is a mirror: the waiting row is in its day group too.
    assert_eq!(needs.len(), 1);
    assert_eq!(day_titles(&days[0]), ["idle", "waiting"]);
    assert_eq!(days[0].rows[1].1.meta, "waiting on you");
    assert_eq!(days[0].rows[1].1.workspace.as_deref(), Some("lulu"));
}

#[test]
fn the_grouping_is_a_view_and_the_archived_view_is_none() {
    assert_eq!(GroupBy::default(), GroupBy::Workspace);
    for by in [GroupBy::Workspace, GroupBy::Time] {
        assert_eq!(SidebarList::of(by).group_by(), Some(by));
    }
    assert_eq!(SidebarList::Archived.group_by(), None);
}
