//! The sidebar's sessions (`app.md` §7): this workspace's saved sessions,
//! newest first, read-only for now, from the memory capability that owns
//! them. The app adds nothing to what is saved.

use std::path::Path;

use agent::capabilities_core::SessionMeta;

/// How many saved sessions the sidebar reads.
pub const LIST_LIMIT: usize = 50;

/// One row of the sidebar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionRow {
    pub id: String,
    /// The first line of its first message, or `New session` when it has
    /// none yet.
    pub title: String,
    /// When it was last used: `2h ago`.
    pub when: String,
}

/// The rows of `sessions` that ran in `workspace`, as of `now`.
pub fn rows(
    sessions: Vec<SessionMeta>,
    workspace: &Path,
    now: chrono::DateTime<chrono::Utc>,
) -> Vec<SessionRow> {
    sessions
        .into_iter()
        .filter(|meta| same_directory(&meta.cwd, workspace))
        .map(|meta| SessionRow {
            title: meta
                .title
                .filter(|title| !title.trim().is_empty())
                .unwrap_or_else(|| "New session".to_string()),
            when: since(&meta.timestamp, now).unwrap_or_default(),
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

/// How long ago something happened, `secs` seconds back: `just now`, `5m
/// ago`, `2h ago`, `yesterday`, `3 days ago`, the TUI's words
/// (`clients/cli/src/format.rs`, until #453 moves them down).
fn ago(secs: u64) -> String {
    match secs {
        0..=59 => "just now".to_string(),
        60..=3_599 => format!("{}m ago", secs / 60),
        3_600..=86_399 => format!("{}h ago", secs / 3_600),
        86_400..=172_799 => "yesterday".to_string(),
        _ => format!("{} days ago", secs / 86_400),
    }
}

/// [`ago`] for an RFC 3339 `timestamp` seen at `now`; `None` when it does
/// not parse. A time ahead of `now` is `just now`.
fn since(timestamp: &str, now: chrono::DateTime<chrono::Utc>) -> Option<String> {
    let then = chrono::DateTime::parse_from_rfc3339(timestamp).ok()?;
    let secs = now.signed_duration_since(then).num_seconds().max(0);
    Some(ago(u64::try_from(secs).unwrap_or_default()))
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
        let listed = rows(
            vec![
                meta(
                    "a",
                    &cwd,
                    "2026-10-17T10:00:00Z",
                    Some("map the shell card"),
                ),
                meta("b", &other, "2026-10-17T11:59:00Z", Some("elsewhere")),
                meta("c", &cwd, "2026-10-16T09:00:00Z", None),
            ],
            here.path(),
            now,
        );
        assert_eq!(
            listed,
            [
                SessionRow {
                    id: "a".to_string(),
                    title: "map the shell card".to_string(),
                    when: "2h ago".to_string(),
                },
                SessionRow {
                    id: "c".to_string(),
                    title: "New session".to_string(),
                    when: "yesterday".to_string(),
                },
            ]
        );
    }

    #[test]
    fn ago_reads_as_the_tui_says_it() {
        assert_eq!(ago(5), "just now");
        assert_eq!(ago(300), "5m ago");
        assert_eq!(ago(3 * 86_400), "3 days ago");
    }
}
