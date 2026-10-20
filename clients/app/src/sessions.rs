//! The sidebar's sessions (`app.md` §7): this workspace's saved sessions,
//! newest first, from the memory capability that owns them, each with the
//! group of days it falls in. The app adds nothing to what is saved.

use std::future::Future;
use std::path::Path;

use agent::capabilities_core::SessionMeta;

use crate::clock::Zone;

/// How many of this workspace's sessions the sidebar lists.
pub const LIST_LIMIT: usize = 50;

/// How many of a workspace's archived sessions the Archived view lists: the
/// palette's reach (`SEARCH_SCOPE`); search finds the rest.
pub const ARCHIVED_LIMIT: usize = 200;

/// The group of days a saved session was last used in (`app.md` §7): the
/// sidebar lists a workspace's saved sessions under these headings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Age {
    /// The same calendar day as now.
    Today,
    /// The day before.
    Yesterday,
    /// Two to seven days before.
    Week,
    /// Longer ago.
    Older,
}

impl Age {
    /// Every group, newest first: the order the sidebar lists them in.
    pub const ALL: [Self; 4] = [Self::Today, Self::Yesterday, Self::Week, Self::Older];

    /// The heading above the group.
    #[must_use]
    pub const fn heading(self) -> &'static str {
        match self {
            Self::Today => "TODAY",
            Self::Yesterday => "YESTERDAY",
            Self::Week => "LAST 7 DAYS",
            Self::Older => "OLDER",
        }
    }

    /// The group `then` falls in as of `now`, by calendar day in `zone` (a
    /// session used at 23:50 is yesterday's at 00:10, whatever the hours
    /// between). A time ahead of `now` is today's.
    #[must_use]
    pub fn of(
        then: chrono::DateTime<chrono::Utc>,
        now: chrono::DateTime<chrono::Utc>,
        zone: Zone,
    ) -> Self {
        match zone
            .day(now)
            .signed_duration_since(zone.day(then))
            .num_days()
        {
            ..=0 => Self::Today,
            1 => Self::Yesterday,
            2..=7 => Self::Week,
            _ => Self::Older,
        }
    }
}

/// One row of the sidebar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionRow {
    pub id: String,
    /// What it is called: the name it was given (`/title`, the sidebar's
    /// Rename), else the first line of its first message, or `New session`
    /// when it has none yet.
    pub title: String,
    /// When it was last used: `2h ago`.
    pub when: String,
    /// The group of days it falls in.
    pub age: Age,
    /// When it was saved: what the sidebar orders a workspace's sessions by,
    /// with the agent's last event (`directory::entries`).
    pub at: chrono::DateTime<chrono::Utc>,
}

/// This workspace's saved sessions, newest first, [`LIST_LIMIT`] at most.
/// The store lists the newest sessions of every workspace (`list(n)`, as
/// `SessionMemory::list_sessions` does), so this asks for more of them, four
/// times as many each time, until enough ran in `workspace` or the store
/// has no more to give: a folder whose sessions are older than another
/// folder's latest fifty still shows them.
pub async fn workspace_sessions<F, Fut>(list: F, workspace: &Path) -> Vec<SessionMeta>
where
    F: Fn(usize) -> Fut,
    Fut: Future<Output = Vec<SessionMeta>>,
{
    workspace_sessions_up_to(list, workspace, LIST_LIMIT).await
}

/// [`workspace_sessions`] with a limit of its own: `usize::MAX` reaches every
/// session of the workspace (what Archive all done counts and archives).
pub async fn workspace_sessions_up_to<F, Fut>(
    list: F,
    workspace: &Path,
    limit: usize,
) -> Vec<SessionMeta>
where
    F: Fn(usize) -> Fut,
    Fut: Future<Output = Vec<SessionMeta>>,
{
    let mut asked = LIST_LIMIT.min(limit);
    let mut last_total = None;
    loop {
        let listed = list(asked).await;
        let total = listed.len();
        let mut here: Vec<SessionMeta> = listed
            .into_iter()
            .filter(|meta| same_directory(&meta.cwd, workspace))
            .collect();
        // No more to give: the list did not grow. (Fewer than asked is not
        // enough to tell: a transcript that cannot be read is left out.)
        let exhausted = total == 0 || last_total == Some(total);
        if here.len() >= limit || exhausted {
            here.truncate(limit);
            return here;
        }
        last_total = Some(total);
        asked = asked.saturating_mul(4);
    }
}

/// The sidebar's rows for `sessions`, as of `now`, their days read in `zone`.
pub fn rows(
    sessions: Vec<SessionMeta>,
    now: chrono::DateTime<chrono::Utc>,
    zone: Zone,
) -> Vec<SessionRow> {
    sessions
        .into_iter()
        .map(|meta| {
            let saved =
                chrono::DateTime::parse_from_rfc3339(&meta.timestamp).map(|then| then.to_utc());
            SessionRow {
                age: saved.map_or(Age::Older, |then| Age::of(then, now, zone)),
                at: saved.unwrap_or(chrono::DateTime::UNIX_EPOCH),
                title: meta
                    .title
                    .filter(|title| !title.trim().is_empty())
                    .unwrap_or_else(|| "New session".to_string()),
                when: agent::present::since(&meta.timestamp, now).unwrap_or_default(),
                id: meta.id,
            }
        })
        .collect()
}

/// Whether a session saved in `saved` ran in `wanted`: the same folder once
/// both are resolved, as the ACP server decides it.
fn same_directory(saved: &str, wanted: &Path) -> bool {
    let saved = Path::new(saved);
    match (saved.canonicalize(), wanted.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => saved == wanted,
    }
}

#[cfg(test)]
mod tests {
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
                    title: "map the shell card".to_string(),
                    when: "2h ago".to_string(),
                    age: Age::Today,
                    at: at("2026-10-17T10:00:00Z"),
                },
                SessionRow {
                    id: "c".to_string(),
                    title: "New session".to_string(),
                    when: "yesterday".to_string(),
                    age: Age::Yesterday,
                    at: at("2026-10-16T09:00:00Z"),
                },
            ]
        );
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
            ["TODAY", "YESTERDAY", "LAST 7 DAYS", "OLDER"]
        );
    }

    /// Archive all done reaches every session of a workspace, not the newest
    /// fifty; the Archived view stops at its own limit.
    #[test]
    fn a_limit_of_its_own_reaches_past_the_sidebars() {
        let here = tempfile::tempdir().unwrap();
        let cwd = here.path().to_string_lossy().into_owned();
        let all: Vec<SessionMeta> = (0..130)
            .map(|n| meta(&format!("here-{n}"), &cwd, "2026-10-16T10:00:00Z", None))
            .collect();
        let list = |n: usize| std::future::ready(all.iter().take(n).cloned().collect());
        let every =
            futures::executor::block_on(workspace_sessions_up_to(list, here.path(), usize::MAX));
        assert_eq!(every.len(), 130);
        let some = futures::executor::block_on(workspace_sessions_up_to(list, here.path(), 70));
        assert_eq!(some.len(), 70);
        assert_eq!(some[0].id, "here-0", "newest first");
        let few = futures::executor::block_on(workspace_sessions_up_to(list, here.path(), 10));
        assert_eq!(few.len(), 10, "a limit under the first window is honoured");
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
}
