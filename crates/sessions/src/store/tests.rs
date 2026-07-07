use super::retention::{
    remove_workspace_spills, sweep_workspace_orphans_with_records_dir, WORKSPACE_ORPHAN_MIN_AGE,
};
use super::*;
use std::time::Duration;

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

    let deleted =
        sweep_workspace_orphans_with_records_dir(workspace.path(), records.path(), Duration::ZERO)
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

    let deleted =
        sweep_workspace_orphans_with_records_dir(workspace.path(), records.path(), Duration::ZERO)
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
    let dir = std::env::temp_dir().join(format!("lulu-sess-perm-{}-{nanos}", std::process::id()));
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
