use capabilities_core::workspace_fs;
use chrono::Utc;
use model::{normalize_messages_default, Message};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum SessionError {
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("json: {0}")]
    Json(#[from] serde_json::Error),
    #[error("session not found: {0}")]
    NotFound(String),
    #[error("invalid session id: {0}")]
    InvalidId(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionMeta {
    pub id: String,
    pub timestamp: String,
    pub model: String,
    pub cwd: String,
    pub turns: usize,
}

/// Current session-file schema version. Bump when the persisted shape of
/// [`model::Message`] (or this envelope) changes incompatibly, and handle the
/// older number in [`load_session`]. Files written before versioning existed
/// deserialize as `0` via the `default`.
const SESSION_FILE_VERSION: u32 = 1;

#[derive(Debug, Serialize, Deserialize)]
struct SessionFile {
    #[serde(default)]
    version: u32,
    id: String,
    timestamp: String,
    model: String,
    cwd: String,
    messages: Vec<serde_json::Value>,
}

/// Write-side projection of a session that serializes the message slice by
/// reference. `save_session` used to build a throwaway `Vec<serde_json::Value>`
/// DOM of the whole history every turn (`to_value` per message, then
/// re-serialize the tree) purely to fit [`SessionFile`]'s read-side field type;
/// serializing `&[Message]` directly produces byte-identical output with no
/// intermediate DOM. `SessionFile` stays `Vec<Value>` for the *read* path.
#[derive(Serialize)]
struct SessionFileRef<'a> {
    version: u32,
    id: &'a str,
    timestamp: &'a str,
    model: &'a str,
    cwd: &'a str,
    messages: &'a [Message],
}

/// Light projection of a session file for `list_sessions`. Deserializing
/// each message as just its `role` (serde skips the rest of every message
/// object) avoids building the full `Vec<serde_json::Value>` — and the
/// nested part/tool-call trees inside it — only to count user turns and
/// throw the bodies away.
#[derive(Deserialize)]
struct SessionHeader {
    id: String,
    timestamp: String,
    model: String,
    cwd: String,
    #[serde(default)]
    messages: Vec<RoleTag>,
}

#[derive(Deserialize)]
struct RoleTag {
    #[serde(default)]
    role: String,
}

#[derive(Deserialize)]
struct SessionLocation {
    id: String,
    cwd: String,
}

fn sessions_dir() -> PathBuf {
    dirs_next::home_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".lulu")
        .join("sessions")
}

// Atomic-write discipline for session JSON, kept local to this store. The
// directory is owner-only (0700) and the files owner-rw (0600); without the
// explicit chmod they would inherit the process umask and typically be
// world-readable (0755/0644). Session JSON holds the full transcript.

/// Best-effort tighten of Unix permissions; a no-op on other platforms and
/// silently ignored on error (a failed `chmod` must never fail a write).
async fn set_mode(path: &Path, mode: u32) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = tokio::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).await;
    }
    #[cfg(not(unix))]
    {
        let _ = (path, mode);
    }
}

/// A per-write-unique temp sibling of `final_path`, in the same directory so
/// the publish `rename` stays atomic. The pid+nanos+seq suffix gives each
/// write its own staging file so concurrent saves never share one temp path.
fn unique_tmp_path(final_path: &Path) -> PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    final_path.with_extension(format!("json.{pid}-{nanos}-{seq}.tmp"))
}

/// Atomic publish: stage into a per-write-unique temp sibling then rename, so
/// a crash or concurrent reader never sees a half-written file. The temp is
/// locked to 0600 before the rename so the published file is owner-only from
/// the instant it appears.
async fn write_atomic(final_path: &Path, content: &str) -> std::io::Result<()> {
    let tmp_path = unique_tmp_path(final_path);
    tokio::fs::write(&tmp_path, content).await?;
    set_mode(&tmp_path, 0o600).await;
    if let Err(e) = tokio::fs::rename(&tmp_path, final_path).await {
        let _ = tokio::fs::remove_file(&tmp_path).await;
        return Err(e);
    }
    Ok(())
}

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
const WORKSPACE_ORPHAN_MIN_AGE: Duration = Duration::from_hours(7 * 24);

/// Build the on-disk path for a session id, rejecting anything that could
/// escape the sessions directory. Internally generated ids are
/// `<timestamp>-<slug>` (alnum/`-`/`_` only), but `load`/`delete`/resume
/// can be handed an id from the CLI or another session file, so a `..` or
/// `/` in the id must never be joined into a path verbatim.
fn session_file_path(session_id: &str) -> Result<PathBuf, SessionError> {
    if !is_valid_session_id(session_id) {
        return Err(SessionError::InvalidId(session_id.to_string()));
    }
    Ok(sessions_dir().join(format!("{session_id}.json")))
}

fn is_valid_session_id(session_id: &str) -> bool {
    !session_id.is_empty()
        && session_id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// Remove one session's workspace-local spill tree without following symlinked
/// path components. Missing workspaces/directories are already clean.
async fn remove_workspace_spills(cwd: &str, session_id: &str) -> std::io::Result<()> {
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

async fn delete_session_record(path: &Path, expected_id: &str) -> std::io::Result<()> {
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
async fn scan_sessions_by_mtime(dir: &Path) -> Vec<(PathBuf, SystemTime)> {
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
async fn prune_sessions(dir: &Path) {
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

async fn sweep_workspace_orphans_with_records_dir(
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

fn slugify(text: &str, max_len: usize) -> String {
    let slug: String = text
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect();
    let slug = slug.trim_matches('-').to_string();
    // Collapse multiple dashes
    let mut result = String::new();
    let mut prev_dash = false;
    for c in slug.chars() {
        if c == '-' {
            if !prev_dash {
                result.push(c);
            }
            prev_dash = true;
        } else {
            result.push(c);
            prev_dash = false;
        }
    }
    if result.is_empty() {
        "session".into()
    } else {
        result.chars().take(max_len).collect()
    }
}

#[tracing::instrument(
    skip(messages),
    fields(
        session.id = tracing::field::Empty,
        session.model = %model_name,
        session.message_count = messages.len(),
    ),
)]
pub async fn save_session(
    messages: &[Message],
    model_name: &str,
    cwd: &str,
    session_id: Option<&str>,
) -> Result<String, SessionError> {
    let dir = sessions_dir();
    tokio::fs::create_dir_all(&dir).await?;
    // Lock the dir down on every save so a dir created by an older build
    // (default 0755) is retroactively tightened, not just freshly-made ones.
    set_mode(&dir, 0o700).await;

    let now = Utc::now();
    let ts = now.format("%Y%m%d-%H%M%S").to_string();
    let sid = session_id.map_or_else(
        || {
            let cwd_name = Path::new(cwd)
                .file_name()
                .map_or_else(|| "session".into(), |n| n.to_string_lossy().to_string());
            format!("{ts}-{}", slugify(&cwd_name, 24))
        },
        String::from,
    );
    tracing::Span::current().record("session.id", sid.as_str());

    // Serialize the message slice by reference — no intermediate `Vec<Value>`
    // DOM. Serializing a plain `Message` is infallible in practice; a genuine
    // failure now surfaces as a save error (via `?`) instead of silently
    // dropping one message, which is the safer failure for a transcript.
    let timestamp = now.to_rfc3339();
    let file = SessionFileRef {
        version: SESSION_FILE_VERSION,
        id: &sid,
        timestamp: &timestamp,
        model: model_name,
        cwd,
        messages,
    };

    let content = serde_json::to_string(&file)?;

    // Atomic write: stage into a temp file then rename, so a crash or
    // concurrent reader never sees a half-written (corrupt) session file.
    // The shared helper also locks the file to 0600 before the rename.
    let final_path = session_file_path(&sid)?;
    write_atomic(&final_path, &content).await?;

    prune_sessions(&dir).await;
    Ok(sid)
}

pub async fn list_sessions(limit: usize) -> Vec<SessionMeta> {
    let mut files = scan_sessions_by_mtime(&sessions_dir()).await;
    files.truncate(limit);

    let mut out = Vec::new();
    for (path, _) in files {
        if let Ok(content) = tokio::fs::read_to_string(&path).await {
            if let Ok(file) = serde_json::from_str::<SessionHeader>(&content) {
                let turns = file.messages.iter().filter(|m| m.role == "user").count();
                out.push(SessionMeta {
                    id: file.id,
                    timestamp: file.timestamp,
                    model: file.model,
                    cwd: file.cwd,
                    turns,
                });
            }
        }
    }
    out
}

// `level = "debug"`: load runs at startup / on session-switch, outside any
// `session.turn` span, so at info it would surface as its own orphan root trace
// in the OTLP backend (see `Engine::with_session`). Save stays at info — it runs
// inside the turn and nests correctly.
#[tracing::instrument(
    level = "debug",
    fields(
        session.id = %session_id,
        session.message_count = tracing::field::Empty,
    ),
)]
pub async fn load_session(session_id: &str) -> Result<Vec<Message>, SessionError> {
    let path = session_file_path(session_id)?;
    if !path.exists() {
        return Err(SessionError::NotFound(session_id.to_string()));
    }
    let content = tokio::fs::read_to_string(&path).await?;
    let file: SessionFile = serde_json::from_str(&content)?;
    let messages = decode_session_messages(session_id, file);
    tracing::Span::current().record("session.message_count", messages.len());
    Ok(messages)
}

fn decode_session_messages(session_id: &str, file: SessionFile) -> Vec<Message> {
    if file.version > SESSION_FILE_VERSION {
        tracing::warn!(
            session.id = %session_id,
            file_version = file.version,
            supported_version = SESSION_FILE_VERSION,
            "session file written by a newer build; messages it added shapes for may be dropped"
        );
    }
    let total = file.messages.len();
    let messages: Vec<Message> = file
        .messages
        .iter()
        .filter_map(|v| match serde_json::from_value(v.clone()) {
            Ok(m) => Some(m),
            Err(e) => {
                tracing::warn!(session.id = %session_id, error = %e, "skipping unreadable message in session file");
                None
            }
        })
        .collect();
    if messages.len() < total {
        tracing::warn!(
            session.id = %session_id,
            dropped = total - messages.len(),
            total,
            "session loaded with missing messages — transcript shape predates this build"
        );
    }
    normalize_messages_default(messages)
}

pub async fn delete_session(session_id: &str) -> Result<bool, SessionError> {
    let path = session_file_path(session_id)?;
    if path.exists() {
        delete_session_record(&path, session_id).await?;
        Ok(true)
    } else {
        Ok(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_file_path_rejects_traversal() {
        for bad in ["../../etc/passwd", "..", "a/b", "foo.bar", "with space", ""] {
            assert!(
                matches!(session_file_path(bad), Err(SessionError::InvalidId(_))),
                "expected {bad:?} to be rejected"
            );
        }
    }

    /// Pre-versioning session files (no `version` key) must keep loading:
    /// the field defaults to 0, and the current version is stamped on save.
    #[test]
    fn session_file_version_roundtrip() {
        let legacy = r#"{"id":"x","timestamp":"t","model":"m","cwd":"/","messages":[]}"#;
        let file: SessionFile = serde_json::from_str(legacy).expect("legacy file parses");
        assert_eq!(file.version, 0, "missing version must default to 0");

        let current = SessionFile {
            version: SESSION_FILE_VERSION,
            id: "x".into(),
            timestamp: "t".into(),
            model: "m".into(),
            cwd: "/".into(),
            messages: vec![],
        };
        let json = serde_json::to_string(&current).expect("serializes");
        assert!(json.contains(&format!("\"version\":{SESSION_FILE_VERSION}")));
    }

    #[test]
    fn old_session_with_cancelled_field_loads() {
        let old = r#"{
            "version": 1,
            "id": "old-cancelled",
            "timestamp": "2026-07-02T00:00:00Z",
            "model": "openai:gpt-test",
            "cwd": "/tmp",
            "messages": [
                {
                    "role": "user",
                    "parts": [
                        { "type": "text", "content": "hello from an older transcript" }
                    ],
                    "cancelled": false
                }
            ]
        }"#;
        let file: SessionFile = serde_json::from_str(old).expect("old session envelope parses");
        let messages = decode_session_messages("old-cancelled", file);

        assert_eq!(messages.len(), 1);
        assert_eq!(messages[0].text_content(), "hello from an older transcript");
    }

    #[test]
    fn session_file_path_accepts_generated_ids() {
        let path = session_file_path("20260529-120000-my_project-1").expect("valid id");
        assert!(path.ends_with("20260529-120000-my_project-1.json"));
    }

    #[tokio::test]
    async fn deleting_transcript_removes_its_workspace_spills() {
        let workspace = tempfile::TempDir::new().unwrap();
        let records = tempfile::TempDir::new().unwrap();
        let session_id = "20260702-120000-cleanup";
        let spill_root = workspace
            .path()
            .join(".lulu")
            .join("sessions")
            .join(session_id);
        tokio::fs::create_dir_all(spill_root.join("tool-cache"))
            .await
            .unwrap();
        tokio::fs::write(spill_root.join("tool-cache").join("result.txt"), "large")
            .await
            .unwrap();

        let record = records.path().join(format!("{session_id}.json"));
        let content = serde_json::json!({
            "id": session_id,
            "cwd": workspace.path(),
        });
        tokio::fs::write(&record, content.to_string())
            .await
            .unwrap();

        delete_session_record(&record, session_id).await.unwrap();

        assert!(!record.exists());
        assert!(!spill_root.exists());
    }

    #[tokio::test]
    async fn mismatched_transcript_id_cannot_delete_another_spill_tree() {
        let workspace = tempfile::TempDir::new().unwrap();
        let records = tempfile::TempDir::new().unwrap();
        let session_id = "20260702-120000-expected";
        let spill_root = workspace
            .path()
            .join(".lulu")
            .join("sessions")
            .join(session_id);
        tokio::fs::create_dir_all(&spill_root).await.unwrap();

        let record = records.path().join(format!("{session_id}.json"));
        let content = serde_json::json!({
            "id": "20260702-120000-different",
            "cwd": workspace.path(),
        });
        tokio::fs::write(&record, content.to_string())
            .await
            .unwrap();

        delete_session_record(&record, session_id).await.unwrap();

        assert!(!record.exists());
        assert!(spill_root.exists());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn spill_cleanup_rejects_symlinked_parents() {
        use std::os::unix::fs::symlink;

        let workspace = tempfile::TempDir::new().unwrap();
        let outside = tempfile::TempDir::new().unwrap();
        let session_id = "20260702-120000-symlink";
        tokio::fs::create_dir_all(workspace.path().join(".lulu"))
            .await
            .unwrap();
        tokio::fs::create_dir_all(outside.path().join(session_id))
            .await
            .unwrap();
        symlink(
            outside.path(),
            workspace.path().join(".lulu").join("sessions"),
        )
        .unwrap();

        let error = remove_workspace_spills(workspace.path().to_str().unwrap(), session_id)
            .await
            .unwrap_err();

        assert_eq!(error.kind(), std::io::ErrorKind::PermissionDenied);
        assert!(outside.path().join(session_id).exists());
    }

    #[tokio::test]
    async fn orphan_sweep_deletes_old_recordless_tree() {
        let workspace = tempfile::TempDir::new().unwrap();
        let records = tempfile::TempDir::new().unwrap();
        let session_id = "old-orphan";
        let session_dir = workspace
            .path()
            .join(".lulu")
            .join("sessions")
            .join(session_id);
        tokio::fs::create_dir_all(session_dir.join("tool-cache"))
            .await
            .unwrap();
        tokio::fs::write(session_dir.join("tool-cache").join("spill.txt"), "spill")
            .await
            .unwrap();

        let deleted = sweep_workspace_orphans_with_records_dir(
            workspace.path(),
            records.path(),
            Duration::ZERO,
        )
        .await
        .unwrap();

        assert_eq!(deleted, 1);
        assert!(!session_dir.exists());
    }

    #[tokio::test]
    async fn orphan_sweep_keeps_tree_with_home_record() {
        let workspace = tempfile::TempDir::new().unwrap();
        let records = tempfile::TempDir::new().unwrap();
        let session_id = "live-record";
        let session_dir = workspace
            .path()
            .join(".lulu")
            .join("sessions")
            .join(session_id);
        tokio::fs::create_dir_all(&session_dir).await.unwrap();
        tokio::fs::write(records.path().join(format!("{session_id}.json")), "{}")
            .await
            .unwrap();

        let deleted = sweep_workspace_orphans_with_records_dir(
            workspace.path(),
            records.path(),
            Duration::ZERO,
        )
        .await
        .unwrap();

        assert_eq!(deleted, 0);
        assert!(session_dir.exists());
    }

    #[tokio::test]
    async fn orphan_sweep_keeps_young_recordless_tree() {
        let workspace = tempfile::TempDir::new().unwrap();
        let records = tempfile::TempDir::new().unwrap();
        let session_id = "young-orphan";
        let session_dir = workspace
            .path()
            .join(".lulu")
            .join("sessions")
            .join(session_id);
        tokio::fs::create_dir_all(&session_dir).await.unwrap();

        let deleted = sweep_workspace_orphans_with_records_dir(
            workspace.path(),
            records.path(),
            WORKSPACE_ORPHAN_MIN_AGE,
        )
        .await
        .unwrap();

        assert_eq!(deleted, 0);
        assert!(session_dir.exists());
    }

    /// H4: session transcripts must not be world-readable. `set_mode` is the
    /// mechanism `save_session` uses to lock the dir (0700) and files (0600).
    #[cfg(unix)]
    #[tokio::test]
    async fn set_mode_tightens_permissions() {
        use std::os::unix::fs::PermissionsExt;
        let nanos = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir =
            std::env::temp_dir().join(format!("lulu-sess-perm-{}-{nanos}", std::process::id()));
        tokio::fs::create_dir_all(&dir).await.unwrap();
        let file = dir.join("s.json");
        tokio::fs::write(&file, "{}").await.unwrap();

        set_mode(&dir, 0o700).await;
        set_mode(&file, 0o600).await;

        let dmode = tokio::fs::metadata(&dir)
            .await
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        let fmode = tokio::fs::metadata(&file)
            .await
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(dmode, 0o700, "session dir must be owner-only");
        assert_eq!(fmode, 0o600, "session file must be owner-rw");

        let _ = tokio::fs::remove_dir_all(&dir).await;
    }
}
