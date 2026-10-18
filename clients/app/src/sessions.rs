//! The sidebar's sessions (`app.md` §7): this workspace's saved sessions,
//! newest first, read-only for now, from the memory capability that owns
//! them. The app adds nothing to what is saved.

use std::future::Future;
use std::ops::Range;
use std::path::Path;

use agent::capabilities_core::SessionMeta;

/// How many of this workspace's sessions the sidebar lists.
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
    sessions
        .into_iter()
        .map(|meta| SessionRow {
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

/// Where `needle` (lowercased) starts `rest`, ignoring case: the byte length
/// of the text it matches there.
fn match_at(rest: &str, needle: &[char]) -> Option<usize> {
    let mut matched = 0;
    for (at, ch) in rest.char_indices() {
        for lower in ch.to_lowercase() {
            if needle.get(matched) != Some(&lower) {
                return None;
            }
            matched += 1;
        }
        if matched == needle.len() {
            return Some(at + ch.len_utf8());
        }
    }
    None
}

/// Every place `text` holds `find`, in any case, as byte ranges.
fn occurrences(text: &str, find: &str) -> Vec<Range<usize>> {
    let needle: Vec<char> = find.to_lowercase().chars().collect();
    if needle.is_empty() {
        return Vec::new();
    }
    let mut found: Vec<Range<usize>> = Vec::new();
    let mut from = 0;
    for (at, _) in text.char_indices() {
        if at < from {
            continue;
        }
        if let Some(end) = match_at(&text[at..], &needle) {
            found.push(at..at + end);
            from = at + end;
        }
    }
    found
}

/// The words of `quote` that the search for `query` matched, as byte ranges
/// in order: the whole of `query` wherever it stands, else each of its words
/// (the memory capability's search may take a quote for a match on any of
/// them).
#[must_use]
pub fn marks(quote: &str, query: &str) -> Vec<Range<usize>> {
    let whole = occurrences(quote, query.trim());
    if !whole.is_empty() {
        return whole;
    }
    let mut words: Vec<Range<usize>> = query
        .split_whitespace()
        .flat_map(|word| occurrences(quote, word))
        .collect();
    words.sort_by_key(|range| (range.start, range.end));
    let mut merged: Vec<Range<usize>> = Vec::new();
    for range in words {
        match merged.last_mut() {
            Some(last) if range.start <= last.end => last.end = last.end.max(range.end),
            _ => merged.push(range),
        }
    }
    merged
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_match_is_marked_wherever_it_stands_in_any_case() {
        let quote = "…the Bridge hands calls to the runtime; the bridge is small";
        let marked: Vec<&str> = marks(quote, "bridge")
            .into_iter()
            .map(|range| &quote[range])
            .collect();
        assert_eq!(marked, ["Bridge", "bridge"]);
        assert_eq!(marks(quote, "  BRIDGE  ").len(), 2, "trimmed");
        assert!(marks(quote, "").is_empty());
        assert!(marks(quote, "   ").is_empty());
        assert!(marks(quote, "nowhere").is_empty());
    }

    #[test]
    fn words_are_marked_when_the_whole_phrase_is_not_there() {
        let quote = "the runtime hands calls to the bridge";
        let marked: Vec<&str> = marks(quote, "bridge calls")
            .into_iter()
            .map(|range| &quote[range])
            .collect();
        assert_eq!(marked, ["calls", "bridge"], "in the order they stand");
        let overlapping = marks("abcd", "abc bcd");
        assert_eq!(overlapping.len(), 1, "ranges that touch become one");
        assert_eq!((overlapping[0].start, overlapping[0].end), (0, 4));
    }

    #[test]
    fn marks_fall_on_character_boundaries_in_any_script() {
        let quote = "Ça marche: ÉTÉ — 夏 ok";
        for query in ["été", "夏", "ça", "É"] {
            for range in marks(quote, query) {
                assert!(quote.is_char_boundary(range.start));
                assert!(quote.is_char_boundary(range.end));
                assert!(!quote[range].is_empty());
            }
        }
        assert_eq!(&quote[marks(quote, "été")[0].clone()], "ÉTÉ");
        assert_eq!(&quote[marks(quote, "夏")[0].clone()], "夏");
    }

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
                },
                SessionRow {
                    id: "c".to_string(),
                    title: "New session".to_string(),
                    when: "yesterday".to_string(),
                },
            ]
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
