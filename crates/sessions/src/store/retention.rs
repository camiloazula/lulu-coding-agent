use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use capabilities_core::workspace_fs;

use super::{is_valid_session_id, sessions_dir, SessionLocation};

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

/// Most recent sessions kept on disk. Older files are pruned on save so a
/// long-lived install doesn't accumulate session JSON without bound.
const MAX_SESSIONS: usize = 500;
pub(super) const WORKSPACE_ORPHAN_MIN_AGE: Duration = Duration::from_hours(7 * 24);

/// Remove one session's workspace-local spill tree without following symlinked
/// path components. Missing workspaces/directories are already clean.
pub(super) async fn remove_workspace_spills(cwd: &str, session_id: &str) -> std::io::Result<()> {
    if !is_valid_session_id(session_id) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "invalid spill session id",
        ));
    }
    let workspace = Path::new(cwd);
    let relative = PathBuf::from(".lulu").join("sessions").join(session_id);
    workspace_fs::remove_dir_all_nofollow_async(workspace, &relative, "session").await?;

    // Leave project-owned `.lulu` content alone; only remove now-empty parents.
    let current = workspace.join(relative);
    if let Some(sessions) = current.parent() {
        let _ = tokio::fs::remove_dir(sessions).await;
        if let Some(lulu) = sessions.parent() {
            let _ = tokio::fs::remove_dir(lulu).await;
        }
    }
    Ok(())
}

pub(super) async fn delete_session_record(path: &Path, expected_id: &str) -> std::io::Result<()> {
    let location = tokio::fs::read_to_string(path)
        .await
        .ok()
        .and_then(|content| serde_json::from_str::<SessionLocation>(&content).ok())
        .filter(|location| location.id == expected_id);

    tokio::fs::remove_file(path).await?;

    if let Some(location) = location {
        if let Err(error) = remove_workspace_spills(&location.cwd, expected_id).await {
            tracing::warn!(
                session.id = %expected_id,
                workspace = %location.cwd,
                error = %error,
                "session transcript deleted but workspace spill cleanup failed"
            );
        }
    }
    Ok(())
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

/// Best-effort: keep only the newest [`MAX_SESSIONS`] session files. Errors
/// (unreadable dir, racing deletes) are ignored — pruning must never fail a
/// save.
pub(super) async fn prune_sessions(dir: &Path) {
    // Cheap gate first: count `.json` entries WITHOUT stat-ing each for mtime or
    // sorting. Pruning only happens past MAX_SESSIONS, so on the common path
    // (every save under the cap) this skips the per-file `metadata()` stat storm
    // and the sort that `scan_sessions_by_mtime` performs.
    let Ok(mut entries) = tokio::fs::read_dir(dir).await else {
        return;
    };
    let mut count = 0usize;
    while let Ok(Some(entry)) = entries.next_entry().await {
        if entry.file_name().to_string_lossy().ends_with(".json") {
            count += 1;
        }
    }
    if count <= MAX_SESSIONS {
        return;
    }

    // Over cap → now pay for the ranked scan and delete the oldest.
    let files = scan_sessions_by_mtime(dir).await;
    for (path, _) in files.into_iter().skip(MAX_SESSIONS) {
        let Some(session_id) = path.file_stem().and_then(|stem| stem.to_str()) else {
            continue;
        };
        if is_valid_session_id(session_id) {
            let _ = delete_session_record(&path, session_id).await;
        }
    }
}

/// Start a best-effort sweep of old workspace-local session trees that no
/// longer have a home transcript record. The session store owns this logic
/// because the liveness check is exactly its `~/.lulu/sessions/<id>.json`
/// namespace.
pub fn sweep_workspace_orphans_background(workspaces: Vec<PathBuf>) {
    tokio::spawn(async move {
        let records_dir = sessions_dir();
        for workspace in workspaces {
            match sweep_workspace_orphans_with_records_dir(
                &workspace,
                &records_dir,
                WORKSPACE_ORPHAN_MIN_AGE,
            )
            .await
            {
                Ok(deleted) if deleted > 0 => {
                    tracing::debug!(
                        workspace = %workspace.display(),
                        deleted,
                        "swept old workspace-local session orphans"
                    );
                }
                Ok(_) => {}
                Err(error) => {
                    tracing::warn!(
                        workspace = %workspace.display(),
                        error = %error,
                        "workspace-local session orphan sweep failed"
                    );
                }
            }
        }
    });
}

pub(super) async fn sweep_workspace_orphans_with_records_dir(
    workspace: &Path,
    records_dir: &Path,
    min_age: Duration,
) -> std::io::Result<usize> {
    let workspace = workspace.to_path_buf();
    let records_dir = records_dir.to_path_buf();
    tokio::task::spawn_blocking(move || {
        sweep_workspace_orphans_sync(&workspace, &records_dir, min_age)
    })
    .await
    .map_err(|error| std::io::Error::other(error.to_string()))?
}

fn sweep_workspace_orphans_sync(
    workspace: &Path,
    records_dir: &Path,
    min_age: Duration,
) -> std::io::Result<usize> {
    let sessions_root = match workspace_fs::existing_dir_nofollow(
        workspace,
        Path::new(".lulu/sessions"),
        "session",
    ) {
        Ok(Some(path)) => path,
        Ok(None) => return Ok(0),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(0),
        Err(error) => return Err(error),
    };

    let now = SystemTime::now();
    let mut deleted = 0usize;
    for entry in std::fs::read_dir(&sessions_root)? {
        let entry = entry?;
        let session_id = entry.file_name().to_string_lossy().to_string();
        if !is_valid_session_id(&session_id) {
            continue;
        }
        let metadata = match std::fs::symlink_metadata(entry.path()) {
            Ok(metadata) if metadata.file_type().is_symlink() || !metadata.is_dir() => continue,
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error),
        };
        if records_dir.join(format!("{session_id}.json")).exists() {
            continue;
        }
        let age = metadata
            .modified()
            .ok()
            .and_then(|modified| now.duration_since(modified).ok())
            .unwrap_or_default();
        if age < min_age {
            continue;
        }
        let relative = PathBuf::from(".lulu").join("sessions").join(&session_id);
        workspace_fs::remove_dir_all_nofollow(workspace, &relative, "session")?;
        deleted += 1;
    }
    Ok(deleted)
}
