use super::retention::{
    remove_workspace_spills, sweep_workspace_orphans_with_records_dir, WORKSPACE_ORPHAN_MIN_AGE,
};
use super::*;
use std::collections::HashSet;
use std::sync::{Arc, Barrier};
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

/// `mint_session_id` must always produce an id that `is_valid_session_id`
/// accepts — including for a directory name with spaces or non-ASCII
/// codepoints, which `slugify` collapses to ASCII (else a `café` project would
/// mint an id that `save_session` then rejects).
#[test]
fn mint_session_id_is_always_valid() {
    for dir in [
        "/tmp/plain-project",
        "/tmp/with spaces",
        "/tmp/café-résumé",
        "/tmp/日本語",
        "/tmp/....",
        "/",
    ] {
        let id = mint_session_id(Path::new(dir));
        assert!(
            is_valid_session_id(&id),
            "minted id {id:?} for {dir:?} must pass id validation"
        );
        assert!(
            session_file_path(&id).is_ok(),
            "minted id {id:?} for {dir:?} must resolve to a session path"
        );
        let (_, uuid) = id.rsplit_once('-').expect("minted id has UUID suffix");
        assert!(
            Uuid::parse_str(uuid).is_ok(),
            "minted id {id:?} must end in a UUID"
        );
    }
}

#[test]
fn repeatedly_minted_session_ids_do_not_collide() {
    const SAMPLE_SIZE: usize = 4_096;
    let ids: HashSet<_> = (0..SAMPLE_SIZE)
        .map(|_| mint_session_id(Path::new("/tmp/same-project")))
        .collect();

    assert_eq!(ids.len(), SAMPLE_SIZE);
}

#[test]
fn concurrently_minted_session_ids_do_not_collide() {
    const WORKERS: usize = 8;
    const IDS_PER_WORKER: usize = 512;
    let start = Arc::new(Barrier::new(WORKERS));
    let workers: Vec<_> = (0..WORKERS)
        .map(|_| {
            let start = Arc::clone(&start);
            std::thread::spawn(move || {
                start.wait();
                (0..IDS_PER_WORKER)
                    .map(|_| mint_session_id(Path::new("/tmp/same-project")))
                    .collect::<Vec<_>>()
            })
        })
        .collect();
    let ids: HashSet<_> = workers
        .into_iter()
        .flat_map(|worker| worker.join().expect("mint worker completes"))
        .collect();

    assert_eq!(ids.len(), WORKERS * IDS_PER_WORKER);
}

#[tokio::test]
async fn session_id_reservation_excludes_competing_creators() {
    let sessions = tempfile::TempDir::new().unwrap();
    let session_id = "20260719-120000-same-project-fixed";
    let reservation_path = sessions.path().join(format!(".{session_id}.reserve"));

    let first = reserve_session_id(sessions.path(), session_id)
        .await
        .unwrap()
        .expect("first creator claims the id");
    assert!(
        reserve_session_id(sessions.path(), session_id)
            .await
            .unwrap()
            .is_none(),
        "a concurrent creator must not claim the same id"
    );

    drop(first);
    tokio::fs::write(sessions.path().join(format!("{session_id}.json")), "{}")
        .await
        .unwrap();
    assert!(
        reserve_session_id(sessions.path(), session_id)
            .await
            .unwrap()
            .is_none(),
        "a published transcript permanently excludes the id"
    );
    assert!(
        !reservation_path.exists(),
        "failed claims must clean up their sidecar"
    );
}

#[tokio::test]
async fn pre_minted_reservation_publishes_the_claimed_session_id() {
    let sessions = tempfile::TempDir::new().unwrap();
    let store = SessionStore::new(sessions.path().to_path_buf());
    let reservation = store
        .reserve_session_id(Path::new("/tmp/same-project"))
        .await
        .expect("engine-style reservation succeeds");
    let session_id = reservation.id().to_string();
    let reservation_path = sessions.path().join(format!(".{session_id}.reserve"));
    assert!(reservation_path.exists());
    assert!(!sessions.path().join(format!("{session_id}.json")).exists());

    let saved = store
        .save_reserved_session(
            &[Message::user("hello")],
            "test-model",
            "/tmp/same-project",
            &reservation,
        )
        .await
        .expect("first transcript publishes under the claimed id");
    assert_eq!(saved, session_id);
    assert!(sessions.path().join(format!("{session_id}.json")).exists());

    drop(reservation);
    assert!(!reservation_path.exists());
}

#[tokio::test]
async fn concurrent_automatic_saves_publish_distinct_transcripts() {
    const SESSION_COUNT: usize = 32;
    let sessions = tempfile::TempDir::new().unwrap();
    let store = SessionStore::new(sessions.path().to_path_buf());
    let mut saves = tokio::task::JoinSet::new();

    for index in 0..SESSION_COUNT {
        let store = store.clone();
        saves.spawn(async move {
            let message = Message::user(format!("message {index}"));
            store
                .save_session(&[message], "test-model", "/tmp/same-project", None)
                .await
        });
    }

    let mut ids = HashSet::new();
    while let Some(save) = saves.join_next().await {
        ids.insert(save.expect("save task completes").expect("save succeeds"));
    }

    assert_eq!(ids.len(), SESSION_COUNT);
    assert_eq!(
        store.list_sessions(SESSION_COUNT + 1).await.len(),
        SESSION_COUNT
    );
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
