use std::path::{Path, PathBuf};

use super::index::Off;
use super::lock::{lock_file_id, lock_path_in, probe, try_take, Probe};
use super::scan::scan_logs;
use super::summary;
use super::{
    is_trace_leftover, is_valid_session_id, log, log_path_in, recorded_cwd, trace_file_path_in,
    trace_lock_path_in, RemovedTranscript, SessionStore,
};

/// Most recent sessions kept on disk. Older logs are pruned after a save so a
/// long-lived install doesn't accumulate session logs without bound.
const MAX_SESSIONS: usize = 500;

/// Remove one session's log and the files beside it (its trace record and
/// its lock, when `with_lock` and the caller holds it), and report it with
/// `cwd`, the workspace root it last saved from as the caller read it from
/// the log ([`recorded_cwd`]).
pub(super) async fn delete_session_record(
    path: &Path,
    expected_id: &str,
    cwd: Option<String>,
    with_lock: bool,
) -> std::io::Result<Option<RemovedTranscript>> {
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

/// The ids of the logs past the newest `keep` without the index: each log
/// replayed, in the index's order ([`summary::list_order`]); one that cannot
/// be read is not ranked.
fn ranked_replaying(dir: &Path, keep: usize) -> Vec<String> {
    let mut ranked: Vec<(Option<i64>, String, String)> = scan_logs(dir)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|log| {
            let summary = summary::summarize_path(&log.path)?;
            Some((
                summary::saved_ns(summary.saved_at.as_deref()),
                summary::head_id(&summary).to_string(),
                log.id,
            ))
        })
        .collect();
    ranked.sort_by(|first, second| {
        summary::list_order(
            (first.0, &first.1, &first.2),
            (second.0, &second.1, &second.2),
        )
    });
    ranked.into_iter().skip(keep).map(|(_, _, id)| id).collect()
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
/// lock is held (by another process, or by this one's memory). The pin is
/// read again once the lock is probed, from that one log brought up to date
/// in the index, and so is the workspace root reported.
async fn prune_one(
    store: &SessionStore,
    path: &Path,
    session_id: &str,
) -> Option<RemovedTranscript> {
    let lock = lock_path_in(&store.dir, session_id).ok()?;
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
    let summary = store.summary(session_id).await;
    if summary
        .as_ref()
        .is_some_and(|summary| summary.pinned_now().is_some())
    {
        return None;
    }
    let cwd = recorded_cwd(summary, session_id);
    let removed = delete_session_record(path, session_id, cwd, held.is_some())
        .await
        .ok()
        .flatten();
    if removed.is_some() {
        store.forget(session_id).await;
    }
    drop(held);
    removed
}

/// Best-effort: keep only the newest [`MAX_SESSIONS`] logs (by their last
/// save, as the list orders them) and report the ones removed; sweep the
/// trace records whose log is gone and the lock files with no log that
/// nobody holds. The index's files are never touched. Errors (unreadable
/// dir, racing deletes) are skipped — pruning must never fail a save.
pub(super) async fn prune_sessions(store: &SessionStore) -> Vec<RemovedTranscript> {
    let dir = store.dir.as_path();
    // Cheap gate first: count `.jsonl` entries WITHOUT stat-ing each or
    // ranking them. Pruning only happens past MAX_SESSIONS, so on the common
    // path (every save under the cap) this skips the per-file stat and the
    // index's sync that ranking needs.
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

    // Over cap → now pay for the ranking and delete the oldest saves: from
    // the index brought up to the logs, else by replaying them. A pinned
    // session is kept whatever its age: the pin says it matters; and so is
    // one a writer holds.
    let ranking = store.clone();
    let ranked = tokio::task::spawn_blocking(move || {
        ranking
            .index
            .ranked_past(MAX_SESSIONS)
            .unwrap_or_else(|Off| ranked_replaying(&ranking.dir, MAX_SESSIONS))
    })
    .await
    .unwrap_or_default();
    let mut removed = Vec::new();
    for session_id in ranked {
        let Ok(path) = log_path_in(dir, &session_id) else {
            continue;
        };
        if let Some(record) = prune_one(store, &path, &session_id).await {
            removed.push(record);
        }
    }
    removed
}
