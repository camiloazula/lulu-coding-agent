//! The orphan sweep, the locks a boundary keeps, and a save that appends.

use super::*;

async fn sweep(memory: FileMemory, workspace: &Path, min_age: Duration) -> usize {
    Arc::new(memory)
        .sweep_workspaces(vec![workspace.to_path_buf()], min_age)
        .await
}

fn make_session_dir(workspace: &Path, session_id: &str) -> PathBuf {
    let dir = workspace.join(layout(session_id).tool_cache);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("spill.txt"), "spill").unwrap();
    workspace.join(layout(session_id).root)
}

#[tokio::test]
async fn orphan_sweep_deletes_old_recordless_tree() {
    let home = tempfile::TempDir::new().unwrap();
    let workspace = tempfile::TempDir::new().unwrap();
    let dir = make_session_dir(workspace.path(), "old-orphan");
    let memory = FileMemory::at(home.path().to_path_buf());
    assert_eq!(sweep(memory, workspace.path(), Duration::ZERO).await, 1);
    assert!(!dir.exists());
}

#[tokio::test]
async fn orphan_sweep_keeps_tree_with_a_transcript() {
    let home = tempfile::TempDir::new().unwrap();
    let workspace = tempfile::TempDir::new().unwrap();
    let dir = make_session_dir(workspace.path(), "live-record");
    let memory = FileMemory::at(home.path().to_path_buf());
    memory
        .save_transcript("live-record", &[Message::user("q")], "m", "/w")
        .await
        .unwrap();
    assert_eq!(sweep(memory, workspace.path(), Duration::ZERO).await, 0);
    assert!(dir.exists());
}

#[tokio::test]
async fn orphan_sweep_keeps_young_recordless_tree() {
    let home = tempfile::TempDir::new().unwrap();
    let workspace = tempfile::TempDir::new().unwrap();
    let dir = make_session_dir(workspace.path(), "young-orphan");
    let memory = FileMemory::at(home.path().to_path_buf());
    assert_eq!(
        sweep(memory, workspace.path(), crate::WORKSPACE_ORPHAN_MIN_AGE).await,
        0
    );
    assert!(dir.exists());
}

#[tokio::test]
async fn orphan_sweep_keeps_a_reserved_session_and_tolerates_no_sessions_dir() {
    let home = tempfile::TempDir::new().unwrap();
    let workspace = tempfile::TempDir::new().unwrap();
    let memory = FileMemory::at(home.path().to_path_buf());
    let empty = tempfile::TempDir::new().unwrap();
    let id = memory.reserve_session_id(workspace.path()).await.unwrap();
    let dir = make_session_dir(workspace.path(), &id);
    let memory = Arc::new(memory);
    assert_eq!(
        memory
            .clone()
            .sweep_workspaces(
                vec![workspace.path().to_path_buf(), empty.path().to_path_buf()],
                Duration::ZERO
            )
            .await,
        0
    );
    assert!(dir.exists());
}

// --- the capability ---------------------------------------------------------

/// A boundary keeps the locks (which one the agent moves to is its to say);
/// letting go and shutting down drop them, and a reserved id dropped unsaved
/// leaves no claim behind.
#[tokio::test]
async fn letting_go_and_shutdown_drop_the_locks_a_boundary_keeps() {
    let home = tempfile::TempDir::new().unwrap();
    let capability = MemoryCapability::with_file_backend(home.path().to_path_buf());
    let id = capability
        .session_memory()
        .reserve_session_id(Path::new("/tmp/p"))
        .await
        .unwrap();
    assert_eq!(capability.unsaved_claims(), 1);

    capability
        .reset_session(capabilities_core::SessionSource::New)
        .await;
    assert_eq!(
        capability.unsaved_claims(),
        1,
        "a boundary lets go of nothing"
    );
    capability.session_memory().let_go_sessions(None);
    assert_eq!(capability.unsaved_claims(), 0);
    let other = FileMemory::at(home.path().to_path_buf());
    assert!(
        other.hold_session(&id).await.unwrap(),
        "a reserved id dropped unsaved leaves no claim"
    );
    drop(other);

    capability
        .session_memory()
        .reserve_session_id(Path::new("/tmp/p"))
        .await
        .unwrap();
    capability
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
    assert_eq!(capability.unsaved_claims(), 0);
}

/// One agent writes a session: a second memory over the same store (another
/// lulu process) cannot open, save or delete what the first holds, names and
/// pins it freely, and takes it once the first lets go.
#[tokio::test]
async fn a_session_held_by_another_memory_is_busy_until_it_is_let_go() {
    let home = tempfile::TempDir::new().unwrap();
    let first = FileMemory::at(home.path().to_path_buf());
    let id = first.reserve_session_id(Path::new("/w")).await.unwrap();
    first
        .save_transcript(&id, &[Message::user("q")], "m", "/w")
        .await
        .unwrap();
    assert!(!first.hold_session(&id).await.unwrap(), "held already");

    let second = FileMemory::at(home.path().to_path_buf());
    let busy = |result: Result<_, capabilities_core::MemoryError>| matches!(result, Err(capabilities_core::MemoryError::Busy(held)) if held == id);
    assert!(busy(second.hold_session(&id).await.map(|_| ())));
    assert!(busy(
        second
            .save_transcript(&id, &[Message::user("other")], "m", "/w")
            .await
    ));
    assert!(busy(second.delete_session(&id).await.map(|_| ())));
    assert!(!second.holds_session(&id));
    // Reading, naming, archiving and pinning are not turns.
    assert_eq!(second.load_transcript(&id).await.unwrap().len(), 1);
    second.set_title(&id, "named").await.unwrap();
    second.set_pinned(&id, true).await.unwrap();
    second.set_archived(&id, true).await.unwrap();
    second.set_archived(&id, false).await.unwrap();

    first.let_go_sessions(None);
    assert!(!first.holds_session(&id));
    assert!(second.hold_session(&id).await.unwrap(), "taken now");
    second
        .save_transcript(
            &id,
            &[Message::user("q"), Message::assistant_text("a")],
            "m",
            "/w",
        )
        .await
        .unwrap();
    assert!(busy(first.delete_session(&id).await.map(|_| ())));
    assert!(second.delete_session(&id).await.unwrap());
}

/// The backend appends only what is new while it holds the session, writes
/// `history` for a compaction, and after taking the lock again knows nothing
/// and replays the log once.
#[tokio::test]
async fn a_save_appends_only_what_the_log_does_not_hold() {
    let home = tempfile::TempDir::new().unwrap();
    let memory = FileMemory::at(home.path().to_path_buf());
    let log = home.path().join("s.jsonl");
    let records = || -> Vec<serde_json::Value> {
        std::fs::read_to_string(&log)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    };
    let mut conversation = vec![Message::user("q1"), Message::assistant_text("a1")];
    memory
        .save_transcript("s", &conversation, "m", "/w")
        .await
        .unwrap();
    conversation.extend([Message::user("q2"), Message::assistant_text("a2")]);
    memory
        .save_transcript("s", &conversation, "m", "/w")
        .await
        .unwrap();
    let written = records();
    assert_eq!(written.len(), 3);
    assert_eq!(written[2]["type"], "messages");
    assert_eq!(written[2]["from"], 2);

    // Compacted: the whole, shorter conversation.
    let compacted = vec![Message::user("summary")];
    memory
        .save_transcript("s", &compacted, "m", "/w")
        .await
        .unwrap();
    assert_eq!(records().last().unwrap()["type"], "history");
    assert_eq!(memory.load_transcript("s").await.unwrap().len(), 1);

    // Let go and taken again: the log is replayed, the append still small.
    memory.let_go_sessions(None);
    let mut next = compacted.clone();
    next.push(Message::assistant_text("ok"));
    memory.save_transcript("s", &next, "m", "/w").await.unwrap();
    let last = records().last().cloned().unwrap();
    assert_eq!(
        (last["type"].as_str(), last["from"].as_u64()),
        (Some("messages"), Some(1))
    );
}
