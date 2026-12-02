use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde::de::IgnoredAny;

use super::lock::{lock_file_id, lock_path_in, probe, try_take, Probe};
use super::{
    is_trace_leftover, is_valid_session_id, log, log_path_in, trace_file_path_in,
    trace_lock_path_in, RemovedTranscript,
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

/// Most recent sessions kept on disk. Older logs are pruned after a save so a
/// long-lived install doesn't accumulate session logs without bound.
const MAX_SESSIONS: usize = 500;

/// Remove one session's log and the files beside it (its trace record and
/// its lock, when `with_lock` and the caller holds it), and report the
/// workspace root it last saved from. The root is reported only when the log names the id it is
/// stored under, so a caller never removes another session's workspace state.
pub(super) async fn delete_session_record(
    path: &Path,
    expected_id: &str,
    with_lock: bool,
) -> std::io::Result<Option<RemovedTranscript>> {
    let cwd = tokio::fs::read(path)
        .await
        .ok()
        .map(|bytes| log::replay::<IgnoredAny>(expected_id, &String::from_utf8_lossy(&bytes)))
        .filter(|replayed| {
            replayed
                .head
                .as_ref()
                .is_some_and(|head| head.id == expected_id)
        })
        .map(|replayed| replayed.cwd)
        .filter(|cwd| !cwd.is_empty());

    match tokio::fs::remove_file(path).await {
        Ok(()) => {}
        // Another delete took it first.
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    }
    // Its trace record, its append lock and its writer lock go with it; ones
    // it never had are no error.
    if let Some(dir) = path.parent() {
        let beside = [
            trace_file_path_in(dir, expected_id),
            trace_lock_path_in(dir, expected_id),
        ];
        let lock = with_lock.then(|| lock_path_in(dir, expected_id));
        for beside in beside.into_iter().chain(lock).flatten() {
            let _ = tokio::fs::remove_file(beside).await;
        }
        // The append lock is unlinked only while held, the log still gone.
        let log = path.to_path_buf();
        let _ = tokio::task::spawn_blocking(move || log::remove_sidecar_if_no_log(&log)).await;
    }
    Ok(Some(RemovedTranscript {
        id: expected_id.to_string(),
        cwd,
    }))
}

/// Collect `.jsonl` session logs under `dir` as `(path, mtime)`, newest
/// first. Empty on an unreadable directory. A log's modified time is at or
/// after its last save (naming, archiving and pinning append too, so it may be
/// later): the list ranks by the save itself and uses this order only to stop
/// reading early, and the prune ranks by it.
pub(super) async fn scan_sessions_by_mtime(dir: &Path) -> Vec<(PathBuf, SystemTime)> {
    let Ok(mut entries) = tokio::fs::read_dir(dir).await else {
        return Vec::new();
    };
    let mut files: Vec<(PathBuf, SystemTime)> = Vec::new();
    while let Ok(Some(entry)) = entries.next_entry().await {
        let path = entry.path();
        if path.extension().is_some_and(|e| e == "jsonl") {
            files.push((path, entry_mtime(&entry).await));
        }
    }
    files.sort_by_key(|f| std::cmp::Reverse(f.1));
    files
}

/// Remove the writer lock file `path` of the session whose log is `log` when
/// nobody holds it and the log is still absent: taken first, so a lock a
/// creator holds (a claim not saved yet) is never removed under it, and the
/// log checked again while it is held.
async fn remove_if_unheld(path: PathBuf, log: PathBuf) {
    let _ = tokio::task::spawn_blocking(move || {
        if let Ok(Some(held)) = try_take(&path) {
            if std::fs::symlink_metadata(&log).is_err() {
                let _ = std::fs::remove_file(&path);
            }
            drop(held);
        }
    })
    .await;
}

/// Whether `name` is a compacting rewrite's temporary file,
/// `<id>.jsonl.<…>.tmp`, and of which id.
fn rewrite_leftover(name: &str) -> Option<&str> {
    let (id, rest) = name.split_once(".jsonl.")?;
    rest.strip_suffix(".tmp")
        .map(|_| id)
        .filter(|id| is_valid_session_id(id))
}

/// Delete the session whose log is `path`, unless it is pinned or its writer
/// lock is held (by another process, or by this one's memory).
async fn prune_one(dir: &Path, path: &Path, session_id: &str) -> Option<RemovedTranscript> {
    let lock = lock_path_in(dir, session_id).ok()?;
    // Probed without making a lock file: a session nobody ever locked has
    // none, and the prune leaves none behind.
    let held = match tokio::task::spawn_blocking(move || probe(&lock))
        .await
        .ok()?
        .ok()?
    {
        Probe::Held => return None,
        Probe::NoFile => None,
        Probe::Taken(file) => Some(file),
    };
    let pinned = tokio::fs::read(path)
        .await
        .ok()
        .map(|bytes| log::replay::<IgnoredAny>(session_id, &String::from_utf8_lossy(&bytes)))
        .is_some_and(|replayed| replayed.pinned.is_some());
    if pinned {
        return None;
    }
    let removed = delete_session_record(path, session_id, held.is_some())
        .await
        .ok()
        .flatten();
    drop(held);
    removed
}

/// Best-effort: keep only the newest [`MAX_SESSIONS`] logs and report the
/// ones removed; sweep the trace records whose log is gone and the lock files
/// with no log that nobody holds. Errors (unreadable dir, racing deletes) are
/// skipped — pruning must never fail a save.
pub(super) async fn prune_sessions(dir: &Path) -> Vec<RemovedTranscript> {
    // Cheap gate first: count `.jsonl` entries WITHOUT stat-ing each for mtime
    // or sorting. Pruning only happens past MAX_SESSIONS, so on the common path
    // (every save under the cap) this skips the per-file `metadata()` stat
    // storm and the sort that `scan_sessions_by_mtime` performs.
    let Ok(mut entries) = tokio::fs::read_dir(dir).await else {
        return Vec::new();
    };
    let mut count = 0usize;
    let mut logs = std::collections::HashSet::new();
    let mut traces = Vec::new();
    let mut leftovers = Vec::new();
    let mut locks = Vec::new();
    let mut rewrites = Vec::new();
    let mut appends = Vec::new();
    while let Ok(Some(entry)) = entries.next_entry().await {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if let Some(id) = name.strip_suffix(".jsonl") {
            count += 1;
            logs.insert(id.to_string());
        } else if name.ends_with(".trace") {
            traces.push(entry.path());
        } else if let Some(id) = is_trace_leftover(&name) {
            // A trace record's lock, or a rewrite's file a crash left: gone
            // with its session.
            leftovers.push((id.to_string(), entry.path()));
        } else if let Some(id) = name.strip_suffix(".jsonl.lock") {
            appends.push((id.to_string(), entry.path()));
        } else if let Some(id) = rewrite_leftover(&name) {
            rewrites.push((id.to_string(), entry.path()));
        } else if let Some(id) = lock_file_id(&name) {
            locks.push((id.to_string(), entry.path()));
        }
    }
    // A compacting rewrite's file a crash left: gone once nobody writes the
    // session (a writer holds its lock while it rewrites).
    for (id, path) in rewrites {
        if let Ok(lock) = lock_path_in(dir, &id) {
            let unheld = tokio::task::spawn_blocking(move || {
                !matches!(probe(&lock), Ok(Probe::Held) | Err(_))
            })
            .await
            .unwrap_or(false);
            if unheld {
                let _ = tokio::fs::remove_file(path).await;
            }
        }
    }
    // A trace record on a session whose log is gone (a delete raced the
    // write) goes too: none outlives its session.
    for (id, path) in leftovers {
        if !logs.contains(&id) {
            let _ = tokio::fs::remove_file(path).await;
        }
    }
    for path in traces {
        let orphan = path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .is_some_and(|id| !logs.contains(id));
        if orphan {
            let _ = tokio::fs::remove_file(path).await;
        }
    }
    for (id, path) in locks {
        if !logs.contains(&id) {
            if let Ok(log) = log_path_in(dir, &id) {
                remove_if_unheld(path, log).await;
            }
        }
    }
    // An append lock whose log is gone (removed by hand, or a delete that
    // raced a write): removed once nobody appends.
    for (id, _) in appends {
        if !logs.contains(&id) {
            if let Ok(log) = log_path_in(dir, &id) {
                let _ =
                    tokio::task::spawn_blocking(move || log::remove_sidecar_if_no_log(&log)).await;
            }
        }
    }
    if count <= MAX_SESSIONS {
        return Vec::new();
    }

    // Over cap → now pay for the ranked scan and delete the oldest. A pinned
    // session is kept whatever its age: the pin says it matters; and so is one
    // a writer holds.
    let mut removed = Vec::new();
    let files = scan_sessions_by_mtime(dir).await;
    for (path, _) in files.into_iter().skip(MAX_SESSIONS) {
        let Some(session_id) = path.file_stem().and_then(|stem| stem.to_str()) else {
            continue;
        };
        if !is_valid_session_id(session_id) || log_path_in(dir, session_id).is_err() {
            continue;
        }
        if let Some(record) = prune_one(dir, &path, session_id).await {
            removed.push(record);
        }
    }
    removed
}
