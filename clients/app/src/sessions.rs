//! The sidebar's sessions (`app.md` §7): this workspace's saved sessions,
//! newest first, from the memory capability that owns them, each with the
//! group of days it falls in. The app adds nothing to what is saved.

use std::future::Future;
use std::path::Path;

use agent::capabilities_core::SessionMeta;

/// How many of this workspace's sessions the sidebar lists.
pub const LIST_LIMIT: usize = 50;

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

    /// The group `then` falls in as of `now`, by calendar day in the time
    /// zone `offset` (the person's: a session used at 23:50 is yesterday's
    /// at 00:10, whatever the hours between). A time ahead of `now` is
    /// today's.
    #[must_use]
    pub fn of(
        then: chrono::DateTime<chrono::Utc>,
        now: chrono::DateTime<chrono::Utc>,
        offset: chrono::FixedOffset,
    ) -> Self {
        let days = now
            .with_timezone(&offset)
            .date_naive()
            .signed_duration_since(then.with_timezone(&offset).date_naive())
            .num_days();
        match days {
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
    let mut asked = LIST_LIMIT;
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
        if here.len() >= LIST_LIMIT || exhausted {
            here.truncate(LIST_LIMIT);
            return here;
        }
        last_total = Some(total);
        asked = asked.saturating_mul(4);
    }
}

/// The sidebar's rows for `sessions`, as of `now`.
pub fn rows(sessions: Vec<SessionMeta>, now: chrono::DateTime<chrono::Utc>) -> Vec<SessionRow> {
    let offset = *chrono::Local::now().offset();
    sessions
        .into_iter()
        .map(|meta| SessionRow {
            age: chrono::DateTime::parse_from_rfc3339(&meta.timestamp)
                .map_or(Age::Older, |then| Age::of(then.to_utc(), now, offset)),
            title: meta
                .title
                .filter(|title| !title.trim().is_empty())
                .unwrap_or_else(|| "New session".to_string()),
            when: agent::present::since(&meta.timestamp, now).unwrap_or_default(),
            id: meta.id,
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

    fn meta(id: &str, cwd: &str, timestamp: &str, title: Option<&str>) -> SessionMeta {
        SessionMeta {
            id: id.to_string(),
            timestamp: timestamp.to_string(),
            model: String::new(),
            cwd: cwd.to_string(),
            turns: 1,
            title: title.map(str::to_string),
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
            rows(listed, now),
            [
                SessionRow {
                    id: "a".to_string(),
                    title: "map the shell card".to_string(),
                    when: "2h ago".to_string(),
                    age: Age::Today,
                },
                SessionRow {
                    id: "c".to_string(),
                    title: "New session".to_string(),
                    when: "yesterday".to_string(),
                    age: Age::Yesterday,
                },
            ]
        );
    }

    #[test]
    fn a_session_falls_in_the_group_of_its_calendar_day_in_the_persons_zone() {
        let at = |text: &str| chrono::DateTime::parse_from_rfc3339(text).unwrap().to_utc();
        let utc = chrono::FixedOffset::east_opt(0).unwrap();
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
        // Ten minutes apart: the same day in UTC, two days where it is two
        // hours ahead and midnight falls between them.
        let east = chrono::FixedOffset::east_opt(2 * 3_600).unwrap();
        let (then, now) = (at("2026-10-18T21:55:00Z"), at("2026-10-18T22:05:00Z"));
        assert_eq!(Age::of(then, now, utc), Age::Today);
        assert_eq!(Age::of(then, now, east), Age::Yesterday);
        assert_eq!(
            Age::ALL.map(Age::heading),
            ["TODAY", "YESTERDAY", "LAST 7 DAYS", "OLDER"]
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
}
