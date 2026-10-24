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

/// A crashed process never drops its claim, so its `.<id>.reserve` sidecar
/// would stay forever. Pruning sweeps sidecars older than a day and keeps
/// fresh ones, including a claim this process still holds.
#[tokio::test]
async fn pruning_removes_stale_reservation_sidecars_only() {
    let sessions = tempfile::TempDir::new().unwrap();
    let stale = sessions.path().join(".20260101-000000-crashed.reserve");
    let fresh = sessions.path().join(".20260925-000000-starting.reserve");
    let unrelated = sessions.path().join(".notes");
    for path in [&stale, &fresh, &unrelated] {
        std::fs::write(path, "").unwrap();
    }
    let long_ago = SystemTime::now() - std::time::Duration::from_hours(25);
    for path in [&stale, &unrelated] {
        std::fs::File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(long_ago)
            .unwrap();
    }
    let live = reserve_session_id(sessions.path(), "20260925-000001-live")
        .await
        .unwrap()
        .expect("a fresh id can be claimed");

    prune_sessions(sessions.path()).await;

    assert!(!stale.exists(), "a day-old sidecar is swept");
    assert!(fresh.exists(), "a fresh sidecar may be a live claim");
    assert!(unrelated.exists(), "only reservation sidecars are touched");
    assert!(sessions
        .path()
        .join(".20260925-000001-live.reserve")
        .exists());
    drop(live);
}

#[tokio::test]
async fn claimed_id_publishes_under_its_claim_and_releases_on_drop() {
    let sessions = tempfile::TempDir::new().unwrap();
    let store = SessionStore::new(sessions.path().to_path_buf());
    let session_id = "20260719-120000-claimed";
    let claim = store
        .claim_id(session_id)
        .await
        .unwrap()
        .expect("a fresh id can be claimed");
    let sidecar = sessions.path().join(format!(".{session_id}.reserve"));
    assert!(sidecar.exists());

    store
        .save(
            &[Message::user("hello")],
            "test-model",
            "/tmp/same-project",
            session_id,
            Some(&claim),
        )
        .await
        .expect("first transcript publishes under the claimed id");
    assert!(store.contains(session_id));
    assert_eq!(store.load(session_id).await.unwrap().len(), 1);

    drop(claim);
    assert!(!sidecar.exists());
}

#[tokio::test]
async fn a_claim_only_publishes_its_own_id_in_its_own_store() {
    let sessions = tempfile::TempDir::new().unwrap();
    let other = tempfile::TempDir::new().unwrap();
    let store = SessionStore::new(sessions.path().to_path_buf());
    let foreign = SessionStore::new(other.path().to_path_buf());
    let claim = store.claim_id("claimed-a").await.unwrap().unwrap();

    for (target, id) in [(&store, "claimed-b"), (&foreign, "claimed-a")] {
        assert!(matches!(
            target
                .save(&[], "m", "/", id, Some(&claim))
                .await
                .unwrap_err(),
            SessionError::ClaimMismatch
        ));
    }
}

#[tokio::test]
async fn list_reports_titles_and_turns_newest_first() {
    let sessions = tempfile::TempDir::new().unwrap();
    let store = SessionStore::new(sessions.path().to_path_buf());
    store
        .save(&[Message::user("first")], "m", "/w", "older", None)
        .await
        .unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    let prompt = "what does add return?\n\nContext for this request:\n\n# Workspace";
    store
        .save(
            &[Message::user(prompt), Message::assistant_text("42")],
            "m",
            "/w",
            "newer",
            None,
        )
        .await
        .unwrap();

    let listed = store.list(10).await;
    assert_eq!(
        listed.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
        ["newer", "older"]
    );
    assert_eq!(listed[0].title.as_deref(), Some("what does add return?"));
    assert_eq!(listed[0].turns, 1);
    assert_eq!(store.list(1).await.len(), 1);
}

#[tokio::test]
async fn meta_reads_the_one_session_asked_for() {
    let sessions = tempfile::TempDir::new().unwrap();
    let store = SessionStore::new(sessions.path().to_path_buf());
    store
        .save(&[Message::user("first")], "m", "/a", "one", None)
        .await
        .unwrap();
    store
        .save(&[Message::user("second")], "n", "/b", "two", None)
        .await
        .unwrap();

    let meta = store.meta("one").await.expect("was saved");
    assert_eq!((meta.id.as_str(), meta.cwd.as_str()), ("one", "/a"));
    assert_eq!(meta.title.as_deref(), Some("first"));
    assert!(store.meta("gone").await.is_none());
    assert!(store.meta("../one").await.is_none());
}

#[tokio::test]
async fn a_session_is_called_its_first_message_until_it_is_named() {
    let sessions = tempfile::TempDir::new().unwrap();
    let store = SessionStore::new(sessions.path().to_path_buf());
    store
        .save(&[Message::user("fix the bridge")], "m", "/w", "one", None)
        .await
        .unwrap();
    assert_eq!(
        store.meta("one").await.unwrap().title.as_deref(),
        Some("fix the bridge"),
        "nothing named it: what it was"
    );

    store
        .set_title("one", "  The   bridge\nrewrite ")
        .await
        .unwrap();
    assert_eq!(
        store.meta("one").await.unwrap().title.as_deref(),
        Some("The bridge rewrite")
    );
    assert_eq!(
        store.list(10).await[0].title.as_deref(),
        Some("The bridge rewrite")
    );

    // A save of the conversation (every turn does one) keeps the name, also
    // for a store opened again on the same directory.
    store
        .save(
            &[
                Message::user("fix the bridge"),
                Message::assistant_text("ok"),
            ],
            "m",
            "/w",
            "one",
            None,
        )
        .await
        .unwrap();
    let reopened = SessionStore::new(sessions.path().to_path_buf());
    assert_eq!(
        reopened.meta("one").await.unwrap().title.as_deref(),
        Some("The bridge rewrite")
    );

    // Words with nothing in them take the name back.
    reopened.set_title("one", "   ").await.unwrap();
    assert_eq!(
        reopened.meta("one").await.unwrap().title.as_deref(),
        Some("fix the bridge")
    );
    reopened.set_title("one", "   ").await.unwrap();
}

#[tokio::test]
async fn naming_a_session_leaves_its_place_in_the_list_and_needs_a_saved_one() {
    let sessions = tempfile::TempDir::new().unwrap();
    let store = SessionStore::new(sessions.path().to_path_buf());
    store
        .save(&[Message::user("first")], "m", "/w", "older", None)
        .await
        .unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    store
        .save(&[Message::user("second")], "m", "/w", "newer", None)
        .await
        .unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    store.set_title("older", "renamed").await.unwrap();

    let listed = store.list(10).await;
    assert_eq!(
        listed.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
        ["newer", "older"],
        "naming is not using"
    );
    assert!(matches!(
        store.set_title("gone", "x").await.unwrap_err(),
        SessionError::NotFound(_)
    ));
    assert!(matches!(
        store.set_title("../older", "x").await.unwrap_err(),
        SessionError::NotFound(_) | SessionError::InvalidId(_)
    ));
}

#[tokio::test]
async fn a_name_goes_with_its_session() {
    let sessions = tempfile::TempDir::new().unwrap();
    let store = SessionStore::new(sessions.path().to_path_buf());
    store
        .save(&[Message::user("hi")], "m", "/w", "gone", None)
        .await
        .unwrap();
    store.set_title("gone", "named").await.unwrap();
    assert!(sessions.path().join("gone.title").exists());
    store.delete("gone").await.unwrap();
    assert!(!sessions.path().join("gone.title").exists());
}

#[tokio::test]
async fn a_name_left_without_its_session_goes_at_the_next_prune_and_is_never_read() {
    let sessions = tempfile::TempDir::new().unwrap();
    let store = SessionStore::new(sessions.path().to_path_buf());
    store
        .save(&[Message::user("kept")], "m", "/w", "kept", None)
        .await
        .unwrap();
    store.set_title("kept", "Kept name").await.unwrap();
    let stray = sessions.path().join("gone.title");
    tokio::fs::write(&stray, "Stray").await.unwrap();
    assert!(
        store.meta("gone").await.is_none(),
        "a stray name is no session"
    );
    assert_eq!(store.list(10).await.len(), 1);

    store.prune().await;
    assert!(!stray.exists());
    assert!(sessions.path().join("kept.title").exists());
}

#[tokio::test]
async fn delete_reports_the_recorded_workspace_and_removes_only_the_transcript() {
    let records = tempfile::TempDir::new().unwrap();
    let store = SessionStore::new(records.path().to_path_buf());
    store
        .save(&[Message::user("hi")], "m", "/work/space", "gone", None)
        .await
        .unwrap();

    let removed = store.delete("gone").await.unwrap().expect("was saved");
    assert_eq!(removed.cwd.as_deref(), Some("/work/space"));
    assert!(!store.contains("gone"));
    assert!(store.delete("gone").await.unwrap().is_none());
    assert!(matches!(
        store.load("gone").await.unwrap_err(),
        SessionError::NotFound(_)
    ));
}

#[tokio::test]
async fn mismatched_transcript_id_reports_no_workspace() {
    let workspace = tempfile::TempDir::new().unwrap();
    let records = tempfile::TempDir::new().unwrap();
    let session_id = "20260702-120000-expected";

    let record = records.path().join(format!("{session_id}.json"));
    let content = serde_json::json!({
        "id": "20260702-120000-different",
        "cwd": workspace.path(),
    });
    tokio::fs::write(&record, content.to_string())
        .await
        .unwrap();

    let removed = delete_session_record(&record, session_id).await.unwrap();

    assert!(!record.exists());
    assert_eq!(
        removed.cwd, None,
        "another session's workspace is never named"
    );
}

/// H4: session transcripts must not be world-readable. `set_mode` is the
/// mechanism a save uses to lock the dir (0700) and files (0600).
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

#[tokio::test]
async fn a_session_is_archived_until_it_is_taken_back_and_a_save_keeps_the_mark() {
    let sessions = tempfile::TempDir::new().unwrap();
    let store = SessionStore::new(sessions.path().to_path_buf());
    store
        .save(&[Message::user("fix the bridge")], "m", "/w", "one", None)
        .await
        .unwrap();
    assert!(!store.meta("one").await.unwrap().archived);

    store.set_archived("one", true).await.unwrap();
    store.set_archived("one", true).await.unwrap();
    assert!(store.meta("one").await.unwrap().archived);
    assert!(
        store.list(10).await[0].archived,
        "the listing reports it and does not filter"
    );
    assert_eq!(
        store.meta("one").await.unwrap().title.as_deref(),
        Some("fix the bridge"),
        "the conversation is as it was"
    );

    // A save of the conversation (every turn does one) leaves the mark alone,
    // also for a store opened again on the same directory.
    store
        .save(
            &[
                Message::user("fix the bridge"),
                Message::assistant_text("ok"),
            ],
            "m",
            "/w",
            "one",
            None,
        )
        .await
        .unwrap();
    let reopened = SessionStore::new(sessions.path().to_path_buf());
    assert!(reopened.meta("one").await.unwrap().archived);

    reopened.set_archived("one", false).await.unwrap();
    reopened.set_archived("one", false).await.unwrap();
    assert!(!reopened.meta("one").await.unwrap().archived);
    assert!(!sessions.path().join("one.archived").exists());
}

#[tokio::test]
async fn archiving_leaves_the_place_in_the_list_and_needs_a_saved_session() {
    let sessions = tempfile::TempDir::new().unwrap();
    let store = SessionStore::new(sessions.path().to_path_buf());
    store
        .save(&[Message::user("first")], "m", "/w", "older", None)
        .await
        .unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    store
        .save(&[Message::user("second")], "m", "/w", "newer", None)
        .await
        .unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    store.set_archived("older", true).await.unwrap();

    let listed = store.list(10).await;
    assert_eq!(
        listed.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
        ["newer", "older"],
        "archiving is not using"
    );
    assert!(matches!(
        store.set_archived("gone", true).await.unwrap_err(),
        SessionError::NotFound(_)
    ));
    assert!(!sessions.path().join("gone.archived").exists());
    assert!(matches!(
        store.set_archived("../older", true).await.unwrap_err(),
        SessionError::NotFound(_) | SessionError::InvalidId(_)
    ));
}

#[cfg(unix)]
#[tokio::test]
async fn the_mark_is_owner_only_like_the_name() {
    use std::os::unix::fs::PermissionsExt;
    let sessions = tempfile::TempDir::new().unwrap();
    let store = SessionStore::new(sessions.path().to_path_buf());
    store
        .save(&[Message::user("hi")], "m", "/w", "one", None)
        .await
        .unwrap();
    store.set_title("one", "named").await.unwrap();
    store.set_archived("one", true).await.unwrap();
    let mode = |name: &str| {
        std::fs::metadata(sessions.path().join(name))
            .unwrap()
            .permissions()
            .mode()
            & 0o777
    };
    assert_eq!(mode("one.archived"), mode("one.title"));
    assert_eq!(mode("one.archived"), 0o600);
}

#[tokio::test]
async fn a_mark_goes_with_its_session() {
    let sessions = tempfile::TempDir::new().unwrap();
    let store = SessionStore::new(sessions.path().to_path_buf());
    store
        .save(&[Message::user("hi")], "m", "/w", "gone", None)
        .await
        .unwrap();
    store.set_archived("gone", true).await.unwrap();
    assert!(sessions.path().join("gone.archived").exists());
    store.delete("gone").await.unwrap();
    assert!(!sessions.path().join("gone.archived").exists());
}

#[tokio::test]
async fn a_mark_left_without_its_session_goes_at_the_next_prune_and_is_never_read() {
    let sessions = tempfile::TempDir::new().unwrap();
    let store = SessionStore::new(sessions.path().to_path_buf());
    store
        .save(&[Message::user("kept")], "m", "/w", "kept", None)
        .await
        .unwrap();
    store.set_archived("kept", true).await.unwrap();
    let stray = sessions.path().join("gone.archived");
    tokio::fs::write(&stray, "").await.unwrap();
    assert!(
        store.meta("gone").await.is_none(),
        "a stray mark is no session"
    );
    assert_eq!(store.list(10).await.len(), 1);

    store.prune().await;
    assert!(!stray.exists());
    assert!(sessions.path().join("kept.archived").exists());
}

async fn saved_store(ids: &[&str]) -> (tempfile::TempDir, SessionStore) {
    let sessions = tempfile::TempDir::new().unwrap();
    let store = SessionStore::new(sessions.path().to_path_buf());
    for id in ids {
        store
            .save(&[Message::user(*id)], "m", "/w", id, None)
            .await
            .unwrap();
    }
    (sessions, store)
}

#[tokio::test]
async fn pins_keep_the_order_they_were_made_in_and_a_save_keeps_them() {
    let (sessions, store) = saved_store(&["a", "b", "c"]).await;
    assert_eq!(store.meta("a").await.unwrap().pinned, None);

    store.set_pinned("c", true).await.unwrap();
    store.set_pinned("a", true).await.unwrap();
    // Pinning a pinned session leaves it where it is.
    store.set_pinned("c", true).await.unwrap();
    let ids = |metas: Vec<SessionMeta>| metas.into_iter().map(|m| m.id).collect::<Vec<_>>();
    assert_eq!(ids(store.pinned().await), ["c", "a"]);
    assert!(store.meta("c").await.unwrap().pinned < store.meta("a").await.unwrap().pinned);

    // A save of the conversation leaves the pin alone, also for a store
    // opened again on the same directory.
    store
        .save(
            &[Message::user("c"), Message::assistant_text("ok")],
            "m",
            "/w",
            "c",
            None,
        )
        .await
        .unwrap();
    let reopened = SessionStore::new(sessions.path().to_path_buf());
    assert_eq!(ids(reopened.pinned().await), ["c", "a"]);

    // Taken off and put back, a pin goes last.
    reopened.set_pinned("c", false).await.unwrap();
    reopened.set_pinned("c", false).await.unwrap();
    assert!(!sessions.path().join("c.pinned").exists());
    reopened.set_pinned("c", true).await.unwrap();
    reopened.set_pinned("b", true).await.unwrap();
    assert_eq!(ids(reopened.pinned().await), ["a", "c", "b"]);
}

#[tokio::test]
async fn pinning_leaves_the_place_in_the_list_and_needs_a_saved_session() {
    let (sessions, store) = saved_store(&[]).await;
    store
        .save(&[Message::user("first")], "m", "/w", "older", None)
        .await
        .unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    store
        .save(&[Message::user("second")], "m", "/w", "newer", None)
        .await
        .unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    store.set_pinned("older", true).await.unwrap();
    assert_eq!(
        store
            .list(10)
            .await
            .iter()
            .map(|m| m.id.as_str())
            .collect::<Vec<_>>(),
        ["newer", "older"],
        "pinning is not using"
    );
    assert!(matches!(
        store.set_pinned("gone", true).await.unwrap_err(),
        SessionError::NotFound(_)
    ));
    assert!(!sessions.path().join("gone.pinned").exists());
    assert!(matches!(
        store.set_pinned("../older", true).await.unwrap_err(),
        SessionError::NotFound(_) | SessionError::InvalidId(_)
    ));
}

#[tokio::test]
async fn archiving_takes_the_pin_off_and_pinning_takes_a_session_out_of_the_archive() {
    let (sessions, store) = saved_store(&["one"]).await;
    store.set_pinned("one", true).await.unwrap();
    store.set_archived("one", true).await.unwrap();
    let meta = store.meta("one").await.unwrap();
    assert!(meta.archived);
    assert_eq!(meta.pinned, None);
    assert!(!sessions.path().join("one.pinned").exists());
    // Restoring does not pin it again.
    store.set_archived("one", false).await.unwrap();
    assert_eq!(store.meta("one").await.unwrap().pinned, None);

    store.set_archived("one", true).await.unwrap();
    store.set_pinned("one", true).await.unwrap();
    let meta = store.meta("one").await.unwrap();
    assert!(!meta.archived);
    assert!(meta.pinned.is_some());
}

#[tokio::test]
async fn a_pin_goes_with_its_session_and_a_stray_one_at_the_next_prune() {
    let (sessions, store) = saved_store(&["gone", "kept"]).await;
    store.set_pinned("gone", true).await.unwrap();
    store.set_pinned("kept", true).await.unwrap();
    store.delete("gone").await.unwrap();
    assert!(!sessions.path().join("gone.pinned").exists());

    let stray = sessions.path().join("lost.pinned");
    tokio::fs::write(&stray, "9").await.unwrap();
    assert!(
        store.meta("lost").await.is_none(),
        "a stray pin is no session"
    );
    assert_eq!(
        store
            .pinned()
            .await
            .iter()
            .map(|m| m.id.as_str())
            .collect::<Vec<_>>(),
        ["kept"]
    );
    store.prune().await;
    assert!(!stray.exists());
    assert!(sessions.path().join("kept.pinned").exists());

    // A pin that says no number is no pin.
    tokio::fs::write(sessions.path().join("kept.pinned"), "soon")
        .await
        .unwrap();
    assert_eq!(store.meta("kept").await.unwrap().pinned, None);
}

#[tokio::test]
async fn a_pinned_session_outlives_the_prune_of_the_oldest() {
    let (sessions, store) = saved_store(&["pinned-oldest"]).await;
    store.set_pinned("pinned-oldest", true).await.unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    for n in 0..=500 {
        store
            .save(&[Message::user("x")], "m", "/w", &format!("s{n}"), None)
            .await
            .unwrap();
    }
    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    store
        .save(&[Message::user("x")], "m", "/w", "newest", None)
        .await
        .unwrap();
    let removed = store.prune().await;
    assert!(!removed.is_empty(), "past the cap the oldest go");
    assert!(removed.iter().all(|r| r.id != "pinned-oldest"));
    assert!(store.contains("pinned-oldest"));
    assert!(sessions.path().join("pinned-oldest.pinned").exists());
}
