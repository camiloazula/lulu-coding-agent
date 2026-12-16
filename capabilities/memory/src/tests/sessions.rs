//! Sessions kept: their folder, reserved ids, titles, archive, pins and delete.

use super::*;

// --- the hidden-files exception ----------------------------------------------

/// The one exception to "skip hidden files" is built from the folder the
/// backend actually uses, in the inspect step.
#[test]
fn instructions_name_the_folder_the_backend_keeps_sessions_in() {
    let home = tempfile::TempDir::new().unwrap();
    let capability = MemoryCapability::with_file_backend(home.path().to_path_buf());
    let steps = capability.instructions();
    assert_eq!(steps.len(), 1, "{steps:?}");
    assert_eq!(steps[0].step, capabilities_core::WorkflowStep::Inspect);
    let dir = crate::WORKSPACE_SESSIONS_DIR;
    assert!(steps[0].text.contains(&format!("`{dir}/`")), "{steps:?}");
    assert!(steps[0].text.contains("a note from lulu"), "{steps:?}");
    assert_eq!(
        capability.session_memory().sessions_dir().as_deref(),
        Some(Path::new(dir)),
        "the prompt and the layout come from one place"
    );
}

/// A memory with no storage keeps nothing in the workspace, so it adds no
/// exception to a rule that is otherwise "skip hidden files".
#[test]
fn a_memory_without_storage_names_no_folder() {
    assert!(MemoryCapability::default().instructions().is_empty());
}

// --- file backend -----------------------------------------------------------

#[tokio::test]
async fn reserve_then_save_publishes_the_claimed_id() {
    let home = tempfile::TempDir::new().unwrap();
    let memory = FileMemory::at(home.path().to_path_buf());
    let id = memory
        .reserve_session_id(Path::new("/tmp/project"))
        .await
        .unwrap();
    assert!(memory.holds_session(&id), "the claim is the writer lock");
    assert!(home.path().join(format!("{id}.lock")).exists());
    assert!(memory.list_sessions(10).await.is_empty());

    memory
        .save_transcript(&id, &[Message::user("hello")], "m", "/tmp/project")
        .await
        .unwrap();
    assert!(memory.holds_session(&id), "the first save keeps the lock");
    assert!(home.path().join(format!("{id}.jsonl")).exists());
    let listed = memory.list_sessions(10).await;
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].id, id);
    assert_eq!(listed[0].title.as_deref(), Some("hello"));
}

#[tokio::test]
async fn concurrent_reservations_publish_distinct_transcripts() {
    const SESSIONS: usize = 32;
    let home = tempfile::TempDir::new().unwrap();
    let memory = Arc::new(FileMemory::at(home.path().to_path_buf()));
    let mut saves = tokio::task::JoinSet::new();
    for index in 0..SESSIONS {
        let memory = memory.clone();
        saves.spawn(async move {
            let id = memory
                .reserve_session_id(Path::new("/tmp/same-project"))
                .await?;
            memory
                .save_transcript(
                    &id,
                    &[Message::user(format!("message {index}"))],
                    "m",
                    "/tmp/same-project",
                )
                .await
                .map(|()| id)
        });
    }
    let mut ids = std::collections::HashSet::new();
    while let Some(save) = saves.join_next().await {
        ids.insert(save.unwrap().unwrap());
    }
    assert_eq!(ids.len(), SESSIONS);
    assert_eq!(memory.list_sessions(SESSIONS + 1).await.len(), SESSIONS);
}

#[tokio::test]
async fn fresh_backend_resumes_by_id_with_no_in_process_state() {
    let home = tempfile::TempDir::new().unwrap();
    let id = {
        let first = FileMemory::at(home.path().to_path_buf());
        let id = first.reserve_session_id(Path::new("/w")).await.unwrap();
        first
            .save_transcript(
                &id,
                &[Message::user("q"), Message::assistant_text("a")],
                "m",
                "/w",
            )
            .await
            .unwrap();
        id
    };

    let resumed = FileMemory::at(home.path().to_path_buf());
    let messages = resumed.load_transcript(&id).await.unwrap();
    assert_eq!(messages.len(), 2);
    assert_eq!(messages[1].text_content(), "a");
    assert!(matches!(
        resumed.load_transcript("never-saved").await,
        Err(capabilities_core::MemoryError::NotFound(_))
    ));
    assert!(matches!(
        resumed.load_transcript("../escape").await,
        Err(capabilities_core::MemoryError::InvalidId(_))
    ));
}

/// The title defaults to the first message, a name given to it survives the
/// turn saves that follow and a fresh backend on the same folder, and goes
/// with the session.
#[tokio::test]
async fn a_session_keeps_the_title_it_was_given_across_saves_and_reloads() {
    let home = tempfile::TempDir::new().unwrap();
    let first = FileMemory::at(home.path().to_path_buf());
    let id = first.reserve_session_id(Path::new("/w")).await.unwrap();
    assert!(matches!(
        first.set_title(&id, "too early").await,
        Err(capabilities_core::MemoryError::NotFound(_))
    ));
    first
        .save_transcript(&id, &[Message::user("fix the bridge")], "m", "/w")
        .await
        .unwrap();
    assert_eq!(
        first.session_meta(&id).await.unwrap().title.as_deref(),
        Some("fix the bridge")
    );

    first.set_title(&id, "Bridge rewrite").await.unwrap();
    first
        .save_transcript(
            &id,
            &[
                Message::user("fix the bridge"),
                Message::assistant_text("ok"),
            ],
            "m",
            "/w",
        )
        .await
        .unwrap();
    let reloaded = FileMemory::at(home.path().to_path_buf());
    assert_eq!(
        reloaded.list_sessions(10).await[0].title.as_deref(),
        Some("Bridge rewrite")
    );

    reloaded.set_title(&id, "").await.unwrap();
    assert_eq!(
        reloaded.session_meta(&id).await.unwrap().title.as_deref(),
        Some("fix the bridge"),
        "no words take the name back"
    );
    reloaded.set_title(&id, "Again").await.unwrap();
    // The first memory still holds the session: it lets go first.
    drop(first);
    assert!(reloaded.delete_session(&id).await.unwrap());
    assert!(!home.path().join(format!("{id}.jsonl")).exists());
}

/// An archive mark survives the turn saves that follow and a fresh backend on
/// the same folder, and goes with the session.
#[tokio::test]
async fn a_session_stays_archived_across_saves_and_reloads() {
    let home = tempfile::TempDir::new().unwrap();
    let first = FileMemory::at(home.path().to_path_buf());
    let id = first.reserve_session_id(Path::new("/w")).await.unwrap();
    assert!(matches!(
        first.set_archived(&id, true).await,
        Err(capabilities_core::MemoryError::NotFound(_))
    ));
    first
        .save_transcript(&id, &[Message::user("fix the bridge")], "m", "/w")
        .await
        .unwrap();
    assert!(!first.session_meta(&id).await.unwrap().archived);

    first.set_archived(&id, true).await.unwrap();
    first
        .save_transcript(
            &id,
            &[
                Message::user("fix the bridge"),
                Message::assistant_text("ok"),
            ],
            "m",
            "/w",
        )
        .await
        .unwrap();
    let reloaded = FileMemory::at(home.path().to_path_buf());
    assert!(
        reloaded.list_sessions(10).await[0].archived,
        "listed, not filtered"
    );

    reloaded.set_archived(&id, false).await.unwrap();
    assert!(!reloaded.session_meta(&id).await.unwrap().archived);
    reloaded.set_archived(&id, true).await.unwrap();
    drop(first);
    assert!(reloaded.delete_session(&id).await.unwrap());
    assert!(!home.path().join(format!("{id}.jsonl")).exists());
}

/// A pin is the memory capability's, through the handle every frontend
/// holds: kept in pin order across saves and a fresh backend, taken off by
/// archiving, and gone with the session.
#[tokio::test]
async fn a_pin_is_kept_in_pin_order_until_it_is_archived_or_deleted() {
    let home = tempfile::TempDir::new().unwrap();
    let capability = MemoryCapability::with_file_backend(home.path().to_path_buf());
    let memory = capability.session_memory();
    let reserved = memory.reserve_session_id(Path::new("/w")).await.unwrap();
    assert!(matches!(
        memory.set_pinned(&reserved, true).await,
        Err(capabilities_core::MemoryError::NotFound(_))
    ));
    let mut ids = Vec::new();
    for first in ["one", "two", "three"] {
        let id = memory.reserve_session_id(Path::new("/w")).await.unwrap();
        memory
            .save_transcript(&id, &[Message::user(first)], "m", "/w")
            .await
            .unwrap();
        ids.push(id);
    }
    memory.set_pinned(&ids[2], true).await.unwrap();
    memory.set_pinned(&ids[0], true).await.unwrap();
    memory
        .save_transcript(
            &ids[2],
            &[Message::user("three"), Message::assistant_text("ok")],
            "m",
            "/w",
        )
        .await
        .unwrap();
    let reloaded = FileMemory::at(home.path().to_path_buf());
    let pinned =
        |metas: Vec<SessionMeta>| metas.into_iter().map(|meta| meta.id).collect::<Vec<_>>();
    assert_eq!(
        pinned(reloaded.pinned_sessions().await),
        [ids[2].clone(), ids[0].clone()]
    );
    assert_eq!(pinned(memory.pinned_sessions().await).len(), 2);

    memory.set_archived(&ids[2], true).await.unwrap();
    assert_eq!(pinned(memory.pinned_sessions().await), [ids[0].clone()]);
    assert!(memory.delete_session(&ids[0]).await.unwrap());
    assert!(memory.pinned_sessions().await.is_empty());
    assert!(!home.path().join(format!("{}.jsonl", ids[0])).exists());
}

#[tokio::test]
async fn delete_removes_transcript_and_workspace_tree() {
    let home = tempfile::TempDir::new().unwrap();
    let workspace = tempfile::TempDir::new().unwrap();
    let memory = FileMemory::at(home.path().to_path_buf());
    let cwd = workspace.path().to_string_lossy().to_string();
    let id = memory.reserve_session_id(workspace.path()).await.unwrap();
    let layout = memory.layout(&id).unwrap();
    std::fs::create_dir_all(workspace.path().join(&layout.tool_cache)).unwrap();
    std::fs::write(
        workspace.path().join(&layout.tool_cache).join("x.txt"),
        "big",
    )
    .unwrap();
    std::fs::write(workspace.path().join(&layout.journal), "{}").unwrap();
    memory
        .save_transcript(&id, &[Message::user("q")], "m", &cwd)
        .await
        .unwrap();

    assert!(memory.delete_session(&id).await.unwrap());

    assert!(!home.path().join(format!("{id}.jsonl")).exists());
    assert!(!home.path().join(format!("{id}.lock")).exists());
    assert!(!memory.holds_session(&id), "deleting lets go of the lock");
    assert!(!workspace.path().join(&layout.root).exists());
    assert!(
        !workspace.path().join(".lulu").exists(),
        "empty parents the session created are removed too"
    );
    assert!(!memory.delete_session(&id).await.unwrap());
}

#[tokio::test]
async fn delete_keeps_project_content_beside_the_session_tree() {
    let home = tempfile::TempDir::new().unwrap();
    let workspace = tempfile::TempDir::new().unwrap();
    let memory = FileMemory::at(home.path().to_path_buf());
    let cwd = workspace.path().to_string_lossy().to_string();
    std::fs::create_dir_all(workspace.path().join(".lulu")).unwrap();
    std::fs::write(workspace.path().join(".lulu/config.yaml"), "x: 1").unwrap();
    let id = memory.reserve_session_id(workspace.path()).await.unwrap();
    let layout = memory.layout(&id).unwrap();
    std::fs::create_dir_all(workspace.path().join(&layout.artifacts)).unwrap();
    memory
        .save_transcript(&id, &[Message::user("q")], "m", &cwd)
        .await
        .unwrap();

    assert!(memory.delete_session(&id).await.unwrap());
    assert!(!workspace.path().join(&layout.root).exists());
    assert!(workspace.path().join(".lulu/config.yaml").exists());
}

#[cfg(unix)]
#[tokio::test]
async fn workspace_cleanup_rejects_symlinked_parents() {
    use std::os::unix::fs::symlink;

    let workspace = tempfile::TempDir::new().unwrap();
    let outside = tempfile::TempDir::new().unwrap();
    let session_id = "20260702-120000-symlink";
    std::fs::create_dir_all(workspace.path().join(".lulu")).unwrap();
    std::fs::create_dir_all(outside.path().join(session_id)).unwrap();
    symlink(outside.path(), workspace.path().join(".lulu/sessions")).unwrap();

    let error = crate::backend::file::remove_workspace_tree(workspace.path(), &layout(session_id))
        .await
        .unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::PermissionDenied);
    assert!(outside.path().join(session_id).exists());
}
