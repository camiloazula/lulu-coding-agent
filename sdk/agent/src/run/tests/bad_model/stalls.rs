//! Bad-model tests of a reply that announces a call and stops: nudged once, then ended incomplete.

use super::*;

/// The #38 stall: the model announces a read and stops. It is kept, nudged
/// once with a tool call required, and the real call it then makes runs.
#[tokio::test]
async fn a_stall_then_a_real_call_recovers_and_the_retry_requires_a_call() {
    let workspace_dir = tempfile::tempdir().expect("temp workspace");
    std::fs::write(workspace_dir.path().join("notes.md"), "alpha-marker\n").expect("fixture");
    let home = tempfile::tempdir().expect("temp home");
    let memory: Arc<dyn capabilities_core::SessionMemory> =
        Arc::new(capability_memory::FileMemory::at(home.path().to_path_buf()));
    let session_id = "20260926-stall-nudged";
    let layout = memory.layout(session_id).expect("valid test session id");
    let mut ctx = CapabilityContext::detached();
    ctx.session.id = Arc::from(session_id);
    ctx.session.workspace_dirs = Arc::from([workspace_dir.path().to_path_buf()]);
    ctx.session.memory = Some(memory);
    let model = ScriptedModel::new(vec![
        text_turn("Let me read the remaining notes:\n\n\n"),
        call_turn("r1", "read", &read_args("notes.md")),
        text_turn("It says alpha-marker."),
    ]);
    let requests = model.requests.clone();

    let result = runner(model, &workspace_dir)
        .run_request(ctx, RunRequest::prompt("what is in notes.md?"))
        .await
        .expect("the run ends");

    assert_eq!(result.end, RunEnd::Output("It says alpha-marker.".into()));
    let results = tool_results(&result.new_messages);
    assert_eq!(results.len(), 1);
    assert!(results[0].contains("alpha-marker"), "{results:?}");

    let requests = requests.lock().unwrap();
    assert_eq!(requests.len(), 3);
    let choices: Vec<_> = requests.iter().map(|request| request.tool_choice).collect();
    assert_eq!(
        choices,
        [ToolChoice::Auto, ToolChoice::Required, ToolChoice::Auto],
        "only the retry after the stall forces a call"
    );
    // The retry keeps what the model said, then nudges it once.
    let tail = &requests[1].messages[requests[1].messages.len() - 2..];
    assert_eq!(tail[0].role, Role::Assistant);
    assert_eq!(
        tail[0].text_content(),
        "Let me read the remaining notes:\n\n\n"
    );
    assert_eq!(stall_nudges(&requests[1]), 1);
    assert_eq!(stall_nudges(&requests[2]), 1, "nudged once, not again");

    let events = history::read_events_nofollow(workspace_dir.path(), &layout)
        .expect("journal should be readable");
    let nudged: Vec<_> = events
        .iter()
        .filter(|event| event.kind == history::HistoryKind::StallNudged)
        .collect();
    assert_eq!(nudged.len(), 1, "{events:?}");
    assert_eq!(
        nudged[0].summary.as_deref(),
        Some("ends_with_colon: Let me read the remaining notes:")
    );
}

/// A model that stalls on every try is nudged once, then the turn ends
/// incomplete: the guard cannot loop the turn, and the second announcement
/// is never passed off as the answer. The journal records why.
#[tokio::test]
async fn a_model_that_always_stalls_is_nudged_once_then_the_turn_ends_incomplete() {
    let (workspace_dir, ctx, layout) = journaled_workspace("20260926-stall-incomplete");
    let model = ScriptedModel::new(vec![
        text_turn("Let me read the remaining crates:"),
        text_turn("I'll read the key crates next."),
        text_turn("never requested"),
    ]);
    let requests = model.requests.clone();

    let result = runner(model, &workspace_dir)
        .run_request(ctx, RunRequest::prompt("what is in notes.md?"))
        .await
        .expect("the run ends");

    assert_eq!(
        result.end,
        RunEnd::Incomplete(TurnIncomplete {
            reason: IncompleteReason::Stalled,
            promised: "I'll read the key crates next.".into(),
            recovery_spent: false,
        })
    );
    assert!(
        result.output().is_none(),
        "an incomplete turn has no answer"
    );
    let requests = requests.lock().unwrap().clone();
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[1].tool_choice, ToolChoice::Required);
    assert_eq!(stall_nudges(&requests[1]), 1);
    assert_eq!(
        journaled(
            &workspace_dir,
            &layout,
            history::HistoryKind::TurnIncomplete
        ),
        ["stalled: I'll read the key crates next."]
    );
    assert!(
        journaled(&workspace_dir, &layout, history::HistoryKind::TurnCompleted).is_empty(),
        "an incomplete turn is not a completed one"
    );
}
