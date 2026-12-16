//! The backend: its config and storage, trace records, and one session at a time.

use super::*;

#[test]
fn memory_is_a_mandatory_owner_of_session_memory() {
    let home = tempfile::TempDir::new().unwrap();
    let capability = MemoryCapability::with_file_backend(home.path().to_path_buf());
    assert_eq!(capability.name(), CAPABILITY_NAME);
    assert_eq!(capability.kind(), CapabilityKind::Mandatory);
    assert!(capability.locked());
    assert!(Provided::of(&capability)
        .take::<dyn SessionMemory>()
        .is_some());
    assert_eq!(
        capability.default_config().get("backend"),
        Some(&serde_json::json!("file"))
    );
    let layout = capability.session_memory().layout("abc").unwrap();
    assert_eq!(layout.root, Path::new(".lulu/sessions/abc"));
}

#[test]
fn unknown_backend_warns_and_keeps_file() {
    let home = tempfile::TempDir::new().unwrap();
    let capability = MemoryCapability::with_file_backend(home.path().to_path_buf());
    let mut cfg = config::Config::default();
    cfg.set_capability_config_str(CAPABILITY_NAME, "backend", "postgres");
    capability.configure(&cfg);
    assert_eq!(capability.backend_kind(), BackendKind::File);

    cfg.set_capability_config_str(CAPABILITY_NAME, "backend", " FILE ");
    capability.configure(&cfg);
    assert_eq!(capability.backend_kind(), BackendKind::File);
    assert_eq!(BackendKind::parse("file"), Some(BackendKind::File));
    assert_eq!(BackendKind::parse("sqlite"), None);
}

#[tokio::test]
async fn configuring_the_selected_backend_keeps_its_store() {
    let home = tempfile::TempDir::new().unwrap();
    let capability = MemoryCapability::with_file_backend(home.path().to_path_buf());
    capability.configure(&config::Config::default());
    capability
        .session_memory()
        .save_transcript("kept", &[Message::user("q")], "m", "/w")
        .await
        .unwrap();
    assert!(home.path().join("kept.jsonl").exists());
}

#[test]
fn bound_workspace_is_the_fallback_for_detached_contexts() {
    let home = tempfile::TempDir::new().unwrap();
    let workspace = tempfile::TempDir::new().unwrap();
    let capability = MemoryCapability::with_file_backend(home.path().to_path_buf());
    capability.bind_resources(
        &CapabilityResources::new(None).with_workspace_dirs(vec![workspace.path().to_path_buf()]),
    );
    let mut ctx = CapabilityContext::detached();
    ctx.session.id = Arc::from(SESSION);
    assert_eq!(
        capability.inner_workspace_dirs_for_test(&ctx).as_ref(),
        [workspace.path().to_path_buf()]
    );
}

#[tokio::test]
async fn default_memory_stores_in_the_storage_the_agent_binds() {
    let storage = tempfile::TempDir::new().unwrap();
    let capability = MemoryCapability::default();
    capability.bind_resources(
        &CapabilityResources::new(None).with_storage(Some(config::StorageDirs::at(storage.path()))),
    );
    capability
        .session_memory()
        .save_transcript("placed", &[Message::user("q")], "m", "/w")
        .await
        .unwrap();
    assert!(storage
        .path()
        .join("sessions")
        .join("placed.jsonl")
        .exists());
}

#[tokio::test]
async fn default_memory_with_no_storage_stores_nothing_and_says_why() {
    let capability = MemoryCapability::default();
    capability.bind_resources(&CapabilityResources::new(None));
    let error = capability
        .session_memory()
        .save_transcript("nowhere", &[Message::user("q")], "m", "/w")
        .await
        .expect_err("no storage, no transcript");
    assert!(
        error.to_string().contains("no storage directory"),
        "{error}"
    );
    assert!(capability.session_memory().layout("nowhere").is_none());
    assert!(capability
        .session_memory()
        .list_sessions(10)
        .await
        .is_empty());
    assert!(capability
        .session_memory()
        .reserve_session_id(Path::new("/w"))
        .await
        .is_err());
    assert!(capability
        .session_memory()
        .load_transcript("nowhere")
        .await
        .is_err());
    assert!(capability
        .session_memory()
        .delete_session("nowhere")
        .await
        .is_err());
    assert_eq!(capability.unsaved_claims(), 0);
}

#[tokio::test]
async fn a_memory_given_its_directory_ignores_the_agents_storage() {
    let own = tempfile::TempDir::new().unwrap();
    let agents = tempfile::TempDir::new().unwrap();
    let capability = MemoryCapability::in_storage(&config::StorageDirs::at(own.path()));
    capability.bind_resources(
        &CapabilityResources::new(None).with_storage(Some(config::StorageDirs::at(agents.path()))),
    );
    capability
        .session_memory()
        .save_transcript("own", &[Message::user("q")], "m", "/w")
        .await
        .unwrap();
    assert!(own.path().join("sessions").join("own.jsonl").exists());
    assert!(!agents.path().join("sessions").exists());
}

/// A turn's line in a session's trace record, of run `run`, holding `said`.
fn trace_turn(run: &str, said: &str) -> capabilities_core::TraceLine {
    capabilities_core::TraceLine::new(capabilities_core::TraceEntry::Turn {
        run: run.into(),
        refs: Vec::new(),
        body: serde_json::json!({ "said": said, "nested": [{ "deeper": said }] }),
    })
}

/// The trace record is the memory capability's, beside the transcript in
/// the home store: written only for a saved session, read back whole, and
/// scrubbed on the way to disk, a tool's description and schema included.
#[tokio::test]
async fn a_trace_record_is_kept_beside_the_transcript_and_scrubbed() {
    let home = tempfile::TempDir::new().unwrap();
    let workspace = tempfile::TempDir::new().unwrap();
    let capability = MemoryCapability::with_file_backend(home.path().to_path_buf());
    let memory = capability.session_memory();
    let id = memory.reserve_session_id(workspace.path()).await.unwrap();
    assert!(matches!(
        memory.append_trace(&id, vec![trace_turn("r1", "x")]).await,
        Err(capabilities_core::MemoryError::NotFound(_))
    ));
    let cwd = workspace.path().to_string_lossy().to_string();
    memory
        .save_transcript(&id, &[Message::user("q")], "m", &cwd)
        .await
        .unwrap();
    let secret = "sk-ant-api03-AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
    let tool = capabilities_core::TraceLine::new(capabilities_core::TraceEntry::Version {
        key: "0".repeat(32),
        body: serde_json::json!({
            "tool": {
                "name": "fetch",
                "description": format!("uses {secret}"),
                "parameters": { "default": secret },
            }
        }),
    });
    memory
        .append_trace(&id, vec![tool, trace_turn("r1", &format!("key {secret}"))])
        .await
        .unwrap();
    let path = home.path().join(format!("{id}.trace"));
    let written = std::fs::read_to_string(&path).unwrap();
    assert!(!written.contains(secret), "{written}");
    assert!(written.contains("[redacted:"), "{written}");
    assert!(
        !workspace.path().join(".lulu").exists(),
        "never in the workspace"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
    let read = memory.load_trace(&id).await;
    assert_eq!((read.lines.len(), read.skipped), (2, 0));
    // A line cut short by a crash is passed over, and the next starts on a
    // line of its own.
    std::fs::write(&path, format!("{written}{{\"v\":1,\"kind\":\"tu")).unwrap();
    memory
        .append_trace(&id, vec![trace_turn("r2", "y")])
        .await
        .unwrap();
    let read = memory.load_trace(&id).await;
    assert_eq!((read.lines.len(), read.skipped), (3, 1));
}

/// The record goes where the session goes: archived and restored with it
/// (nothing moves), deleted with it, and pruned with it past the store's
/// bound; one a delete raced past goes with the next prune.
#[tokio::test]
async fn a_trace_record_is_archived_and_deleted_with_its_session() {
    let home = tempfile::TempDir::new().unwrap();
    let memory = FileMemory::at(home.path().to_path_buf());
    let id = memory.reserve_session_id(Path::new("/w")).await.unwrap();
    memory
        .save_transcript(&id, &[Message::user("q")], "m", "/w")
        .await
        .unwrap();
    memory
        .append_trace(&id, vec![trace_turn("r1", "x")])
        .await
        .unwrap();
    let path = home.path().join(format!("{id}.trace"));
    memory.set_archived(&id, true).await.unwrap();
    memory.set_archived(&id, false).await.unwrap();
    assert_eq!(memory.load_trace(&id).await.lines.len(), 1);
    assert!(memory.delete_session(&id).await.unwrap());
    assert!(!path.exists());
    assert!(
        !home.path().join(format!("{id}.trace.lock")).exists(),
        "the record's lock goes with it"
    );
    assert!(memory.load_trace(&id).await.lines.is_empty());

    // An orphan record (its session deleted under it) goes with the prune
    // the next save runs.
    std::fs::write(home.path().join("gone.trace"), "{}\n").unwrap();
    let other = memory.reserve_session_id(Path::new("/w")).await.unwrap();
    memory
        .save_transcript(&other, &[Message::user("q")], "m", "/w")
        .await
        .unwrap();
    assert!(!home.path().join("gone.trace").exists());
}

/// An agent holds one session's lock, the one it took last: reserving,
/// opening or saving another lets go of the one before, and a take refused as
/// busy lets go of nothing.
#[tokio::test]
async fn a_memory_holds_only_the_session_it_took_last() {
    let home = tempfile::TempDir::new().unwrap();
    let memory = FileMemory::at(home.path().to_path_buf());
    let first = memory.reserve_session_id(Path::new("/w")).await.unwrap();
    memory
        .save_transcript(&first, &[Message::user("one")], "m", "/w")
        .await
        .unwrap();
    let second = memory.reserve_session_id(Path::new("/w")).await.unwrap();
    assert!(memory.holds_session(&second));
    assert!(!memory.holds_session(&first), "the reserve moved the lock");

    assert!(memory.hold_session(&first).await.unwrap());
    assert!(!memory.holds_session(&second));

    // Another process takes the second; asking for it is refused and the
    // first stays held.
    let other = FileMemory::at(home.path().to_path_buf());
    assert!(other.hold_session(&second).await.unwrap());
    assert!(matches!(
        memory.hold_session(&second).await,
        Err(capabilities_core::MemoryError::Busy(_))
    ));
    assert!(memory.holds_session(&first));
}

/// Saves of one session in one memory run one at a time: concurrent saves
/// of a growing conversation leave a log that loads as the longest.
#[tokio::test]
async fn concurrent_saves_of_one_session_keep_the_log_whole() {
    let home = tempfile::TempDir::new().unwrap();
    let memory = Arc::new(FileMemory::at(home.path().to_path_buf()));
    let conversation: Vec<Message> = (0..12).map(|n| Message::user(format!("m{n}"))).collect();
    let mut saves = tokio::task::JoinSet::new();
    for n in 1..=conversation.len() {
        let (memory, messages) = (Arc::clone(&memory), conversation[..n].to_vec());
        saves.spawn(async move { memory.save_transcript("s", &messages, "m", "/w").await });
    }
    while let Some(save) = saves.join_next().await {
        save.unwrap().unwrap();
    }
    // Whatever order they ran in, the last save written is what loads, and
    // every record in the log reads.
    let loaded = memory.load_transcript("s").await.unwrap();
    assert!(!loaded.is_empty());
    let text = std::fs::read_to_string(home.path().join("s.jsonl")).unwrap();
    assert!(text
        .lines()
        .all(|line| serde_json::from_str::<serde_json::Value>(line).is_ok()));
    memory
        .save_transcript("s", &conversation, "m", "/w")
        .await
        .unwrap();
    assert_eq!(memory.load_transcript("s").await.unwrap().len(), 12);
}
