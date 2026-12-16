//! The task state a request recalls, and what it leaves out.

use super::*;

#[tokio::test]
async fn before_request_recalls_task_state_for_the_active_session_only() {
    let home = tempfile::TempDir::new().unwrap();
    let workspace = tempfile::TempDir::new().unwrap();
    let capability = MemoryCapability::with_file_backend(home.path().to_path_buf());
    let mut event = HistoryEvent::new(SESSION, "run-1", 0, HistoryKind::UserRequest);
    event.summary = Some("fix the parser".into());
    history::append_event_nofollow(workspace.path(), &layout(SESSION), &event).unwrap();

    let messages = run_before_request(
        &capability,
        &session_ctx(&capability, workspace.path(), SESSION),
    )
    .await;
    let text = messages[0].text_content();
    assert!(text.contains("# Current task state"), "{text}");
    assert!(text.contains("fix the parser"), "{text}");

    let other = run_before_request(
        &capability,
        &session_ctx(&capability, workspace.path(), "other"),
    )
    .await;
    assert_eq!(other[0].text_content(), "question");
    let detached = run_before_request(&capability, &CapabilityContext::detached()).await;
    assert_eq!(detached[0].text_content(), "question");
}

/// [`run_before_request`] over `messages`, for a request of run `run_id`.
async fn before_request_of(
    capability: &MemoryCapability,
    workspace: &Path,
    run_id: &str,
    mut messages: Vec<Message>,
) -> String {
    let mut ctx = session_ctx(capability, workspace, SESSION);
    ctx.run.id = Arc::from(run_id);
    let mut system_suffix = String::new();
    let mut tool_defs = Vec::new();
    let mut edit = RequestEdit {
        messages: &mut messages,
        system_suffix: &mut system_suffix,
        tool_defs: &mut tool_defs,
    };
    capability.before_request(&ctx, &mut edit).await;
    messages.iter().map(Message::text_content).collect()
}

/// A request of the run that asked the question does not repeat it: it is the
/// message right above. With nothing else observed there is no task-state
/// block at all; once the run has read a file the block has that and not the
/// request. A request of a later run (one resuming deferred calls) keeps it.
#[tokio::test]
async fn task_state_leaves_out_the_request_of_this_run() {
    let home = tempfile::TempDir::new().unwrap();
    let workspace = tempfile::TempDir::new().unwrap();
    let capability = MemoryCapability::with_file_backend(home.path().to_path_buf());
    let mut asked = HistoryEvent::new(SESSION, "run-1", 0, HistoryKind::UserRequest);
    asked.summary = Some("fix the parser".into());
    history::append_event_nofollow(workspace.path(), &layout(SESSION), &asked).unwrap();

    let first = before_request_of(
        &capability,
        workspace.path(),
        "run-1",
        vec![Message::user("q")],
    )
    .await;
    assert_eq!(first, "q", "the first request carries no recall at all");

    let read = history::tool_event_from_result(
        SESSION,
        "run-1",
        1,
        "read",
        &serde_json::json!({"path": "src/parser.rs"}),
        r#"{"summary":"FILE src/parser.rs","data":{"path":"src/parser.rs"}}"#,
    );
    history::append_event_nofollow(workspace.path(), &layout(SESSION), &read).unwrap();
    let second = before_request_of(
        &capability,
        workspace.path(),
        "run-1",
        vec![Message::user("q")],
    )
    .await;
    assert!(second.contains("# Current task state"), "{second}");
    assert!(
        second.contains("Inspected files: src/parser.rs"),
        "{second}"
    );
    assert!(!second.contains("Latest user request"), "{second}");

    let later = before_request_of(
        &capability,
        workspace.path(),
        "run-2",
        vec![Message::user("q")],
    )
    .await;
    assert!(
        later.contains("- Latest user request: fix the parser"),
        "another run's request is not in the message above: {later}"
    );
}

/// A spill whose offload marker is in a tool result of the request is not
/// listed: the model has its path. One whose marker is gone from the request
/// (shed to a stub, compacted away) is, which is what recall is for.
#[tokio::test]
async fn spills_shown_in_the_request_are_left_out() {
    let home = tempfile::TempDir::new().unwrap();
    let workspace = tempfile::TempDir::new().unwrap();
    let capability = MemoryCapability::with_file_backend(home.path().to_path_buf());
    write_manifest(
        workspace.path(),
        &[
            manifest_entry("old", &spill_path("old"), "x"),
            manifest_entry("new", &spill_path("new"), "x"),
        ],
    );
    for name in ["old", "new"] {
        std::fs::write(workspace.path().join(spill_path(name)), "x").unwrap();
    }
    let result = |body: String| {
        Message::new(
            model::Role::User,
            vec![model::Part::ToolResult {
                call_id: "c1".into(),
                content: body.into(),
            }],
        )
    };
    let marked = format!(
        "head\n\n{}\n\ntail",
        spill::offload_marker(5000, &spill_path("new"))
    );

    let shown = before_request_of(
        &capability,
        workspace.path(),
        "run-1",
        vec![Message::user("q"), result(marked)],
    )
    .await;
    assert!(shown.contains("# Outputs saved to files"), "{shown}");
    assert!(shown.contains(&spill_path("old")), "{shown}");
    assert!(
        !shown.contains(&spill_path("new")),
        "the marker above already names it: {shown}"
    );

    let shed = before_request_of(
        &capability,
        workspace.path(),
        "run-1",
        vec![
            Message::user("q"),
            result("[earlier tool output elided]".into()),
        ],
    )
    .await;
    assert!(shed.contains(&spill_path("new")), "{shed}");
    assert!(shed.contains(&spill_path("old")), "{shed}");

    // With every spill's marker in the request, there is no block.
    let both = format!(
        "{}\n{}",
        spill::offload_marker(1, &spill_path("old")),
        spill::offload_marker(1, &spill_path("new"))
    );
    let none = before_request_of(
        &capability,
        workspace.path(),
        "run-1",
        vec![Message::user("q"), result(both)],
    )
    .await;
    assert!(!none.contains("# Outputs saved to files"), "{none}");
}
