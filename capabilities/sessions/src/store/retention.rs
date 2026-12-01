use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use super::{
    archive_file_path_in, is_trace_leftover, is_valid_session_id, pin_file_path_in,
    title_file_path_in, trace_file_path_in, trace_lock_path_in, RemovedTranscript, SessionLocation,
};

/// Last-modified time of a directory entry, or the epoch when it can't be
/// read — used to rank sessions by recency (most recent first).
async fn entry_mtime(entry: &tokio::fs::DirEntry) -> SystemTime {
    entry
        .metadata()
        .await
        .ok()
        .and_then(|m| m.modified().ok())
        .unwrap_or(SystemTime::UNIX_EPOCH)
}

/// Most recent sessions kept on disk. Older files are pruned after a save so a
/// long-lived install doesn't accumulate session JSON without bound.
const MAX_SESSIONS: usize = 500;

/// Remove one transcript file and report the workspace root it recorded. The
/// root is reported only when the file names the id it is stored under, so a
/// caller never removes another session's workspace state.
pub(super) async fn delete_session_record(
    path: &Path,
    expected_id: &str,
) -> std::io::Result<RemovedTranscript> {
    let cwd = tokio::fs::read_to_string(path)
        .await
        .ok()
        .and_then(|content| serde_json::from_str::<SessionLocation>(&content).ok())
        .filter(|location| location.id == expected_id)
        .map(|location| location.cwd);

    tokio::fs::remove_file(path).await?;
    // The name given to it, its archive mark, its pin and its trace record go
    // with it; ones it
    // never had are no error.
    if let Some(dir) = path.parent() {
        let beside = [
            title_file_path_in(dir, expected_id),
            archive_file_path_in(dir, expected_id),
            pin_file_path_in(dir, expected_id),
            trace_file_path_in(dir, expected_id),
            trace_lock_path_in(dir, expected_id),
        ];
        for beside in beside.into_iter().flatten() {
            let _ = tokio::fs::remove_file(beside).await;
        }
    }
    Ok(RemovedTranscript {
        id: expected_id.to_string(),
        cwd,
    })
}

/// Collect `.json` session files under `dir` as `(path, mtime)`, newest
/// first. Empty on an unreadable directory. Shared by listing and pruning,
/// which both rank by last-save mtime — NOT filename: a resumed session keeps
/// its original (timestamp-derived) id, so a filename sort would rank it old
/// even though it's in active use. mtime reflects the last save, so the active
/// session stays current.
pub(super) async fn scan_sessions_by_mtime(dir: &Path) -> Vec<(PathBuf, SystemTime)> {
    let Ok(mut entries) = tokio::fs::read_dir(dir).await else {
        return Vec::new();
    };
    let mut files: Vec<(PathBuf, SystemTime)> = Vec::new();
    while let Ok(Some(entry)) = entries.next_entry().await {
        let path = entry.path();
        if path.extension().is_some_and(|e| e == "json") {
            files.push((path, entry_mtime(&entry).await));
        }
    }
    files.sort_by_key(|f| std::cmp::Reverse(f.1));
    files
}

/// A `.<id>.reserve` claim sidecar older than this belongs to a process that
/// died before publishing or dropping its claim. A live claim is released at
/// its first save, so it never lives this long in practice.
const STALE_RESERVATION_AGE: Duration = Duration::from_hours(24);

/// Whether `name` is a claim sidecar, `.<id>.reserve`.
fn is_reservation_sidecar(name: &str) -> bool {
    name.strip_prefix('.')
        .and_then(|rest| rest.strip_suffix(".reserve"))
        .is_some_and(is_valid_session_id)
}

/// Remove a claim sidecar left behind by a crashed process: a regular file
/// last touched more than [`STALE_RESERVATION_AGE`] ago. Best-effort.
async fn remove_if_stale_reservation(entry: &tokio::fs::DirEntry) {
    let Ok(metadata) = tokio::fs::symlink_metadata(entry.path()).await else {
        return;
    };
    let stale = metadata.is_file()
        && metadata
            .modified()
            .ok()
            .and_then(|modified| modified.elapsed().ok())
            .is_some_and(|age| age > STALE_RESERVATION_AGE);
    if stale {
        let _ = tokio::fs::remove_file(entry.path()).await;
    }
}

/// Best-effort: keep only the newest [`MAX_SESSIONS`] session files and report
/// the ones removed, and sweep stale claim sidecars. Errors (unreadable dir,
/// racing deletes) are skipped — pruning must never fail a save.
pub(super) async fn prune_sessions(dir: &Path) -> Vec<RemovedTranscript> {
    // Cheap gate first: count `.json` entries WITHOUT stat-ing each for mtime or
    // sorting. Pruning only happens past MAX_SESSIONS, so on the common path
    // (every save under the cap) this skips the per-file `metadata()` stat storm
    // and the sort that `scan_sessions_by_mtime` performs. Only the few claim
    // sidecars are stat-ed, for their age.
    let Ok(mut entries) = tokio::fs::read_dir(dir).await else {
        return Vec::new();
    };
    let mut count = 0usize;
    let mut transcripts = std::collections::HashSet::new();
    let mut names = Vec::new();
    let mut leftovers = Vec::new();
    while let Ok(Some(entry)) = entries.next_entry().await {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if let Some(id) = name.strip_suffix(".json") {
            count += 1;
            transcripts.insert(id.to_string());
        } else if name.ends_with(".title")
            || name.ends_with(".archived")
            || name.ends_with(".pinned")
            || name.ends_with(".trace")
        {
            names.push(entry.path());
        } else if let Some(id) = is_trace_leftover(&name) {
            // A trace record's lock, or a rewrite's file a crash left: gone
            // with its session.
            leftovers.push((id.to_string(), entry.path()));
        } else if is_reservation_sidecar(&name) {
            remove_if_stale_reservation(&entry).await;
        }
    }
    // A name, a mark, a pin or a trace record on a session whose transcript is gone (a delete
    // raced the naming) goes too: none outlives its session.
    for (id, path) in leftovers {
        if !transcripts.contains(&id) {
            let _ = tokio::fs::remove_file(path).await;
        }
    }
    for path in names {
        let orphan = path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .is_some_and(|id| !transcripts.contains(id));
        if orphan {
            let _ = tokio::fs::remove_file(path).await;
        }
    }
    if count <= MAX_SESSIONS {
        return Vec::new();
    }

    // Over cap → now pay for the ranked scan and delete the oldest. A pinned
    // session is kept whatever its age: the pin says it matters.
    let mut removed = Vec::new();
    let files = scan_sessions_by_mtime(dir).await;
    for (path, _) in files.into_iter().skip(MAX_SESSIONS) {
        let Some(session_id) = path.file_stem().and_then(|stem| stem.to_str()) else {
            continue;
        };
        let pinned = match pin_file_path_in(dir, session_id) {
            Ok(pin) => tokio::fs::try_exists(pin).await.unwrap_or(false),
            Err(_) => false,
        };
        if is_valid_session_id(session_id) && !pinned {
            if let Ok(record) = delete_session_record(&path, session_id).await {
                removed.push(record);
            }
        }
    }
    removed
}
