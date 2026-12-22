//! The history's events: what a task state derives, the journal, and the kinds read.

use super::*;

#[test]
fn task_state_derives_observed_facts() {
    let mut events = Vec::new();
    let mut user = HistoryEvent::new("s1", "r1", 0, HistoryKind::UserRequest);
    user.summary = Some("fix history".into());
    events.push(user);
    events.push(tool_event_from_result(
        "s1",
        "r1",
        1,
        "read",
        &serde_json::json!({"path":"src/lib.rs"}),
        r#"{"summary":"FILE src/lib.rs","data":{"path":"src/lib.rs"}}"#,
    ));
    events.push(tool_event_from_result(
        "s1",
        "r1",
        2,
        "edit",
        &serde_json::json!({"path":"src/lib.rs"}),
        r#"{"summary":"edited","data":{"path":"src/lib.rs"}}"#,
    ));
    events.push(tool_event_from_result(
        "s1",
        "r1",
        3,
        "bash",
        &serde_json::json!({"command":"cargo test"}),
        r#"{"summary":"passed","data":{"command":"cargo test","exit_code":0}}"#,
    ));
    let state = task_state_from_events(&events, &layout("s1"));
    assert_eq!(state.latest_user_request.as_deref(), Some("fix history"));
    assert_eq!(state.inspected_files, vec!["src/lib.rs"]);
    assert_eq!(state.modified_files, vec!["src/lib.rs"]);
    assert_eq!(state.passed_commands, vec!["cargo test"]);
    assert!(render_task_state(&state)
        .unwrap()
        .contains("Modified files"));
}

#[test]
fn search_patterns_are_not_reported_as_inspected_files() {
    let events = vec![tool_event_from_result(
        "s1",
        "r1",
        1,
        "text_search",
        &serde_json::json!({"pattern":"fn important_symbol"}),
        r#"{"summary":"0 hits","data":{"count":0,"files_scanned":10}}"#,
    )];
    let state = task_state_from_events(&events, &layout("s1"));
    assert!(state.inspected_files.is_empty());
    assert_eq!(events[0].target.as_deref(), Some("fn important_symbol"));
    assert_eq!(
        lookup(&events, LookupQuery::File("important_symbol".into())),
        "No matching history events recorded."
    );
}

#[test]
fn cancelled_effects_only_include_the_cancelled_run() {
    let events = vec![
        tool_event_from_result(
            "s1",
            "completed-run",
            1,
            "edit",
            &serde_json::json!({"path":"src/finished.rs"}),
            r#"{"summary":"edited","data":{"path":"src/finished.rs"}}"#,
        ),
        HistoryEvent::new("s1", "completed-run", 2, HistoryKind::TurnCompleted),
        tool_event_from_result(
            "s1",
            "cancelled-run",
            1,
            "write",
            &serde_json::json!({"path":"src/partial.rs"}),
            r#"{"summary":"wrote","data":{"path":"src/partial.rs"}}"#,
        ),
        HistoryEvent::new("s1", "cancelled-run", 2, HistoryKind::TurnCancelled),
    ];
    let state = task_state_from_events(&events, &layout("s1"));
    assert_eq!(state.cancelled_effects, vec!["src/partial.rs"]);
    assert_eq!(
        state.modified_files,
        vec!["src/finished.rs", "src/partial.rs"]
    );
}

#[test]
fn failed_write_or_edit_is_not_reported_as_modified() {
    let events = vec![
        tool_event_from_result(
            "s1",
            "failed-run",
            1,
            "edit",
            &serde_json::json!({"path":"src/not_changed.rs"}),
            r#"{"code":"error","error":"denied"}"#,
        ),
        HistoryEvent::new("s1", "failed-run", 2, HistoryKind::TurnCancelled),
    ];
    let state = task_state_from_events(&events, &layout("s1"));
    assert!(state.modified_files.is_empty());
    assert!(state.cancelled_effects.is_empty());
    assert!(
        lookup(&events, LookupQuery::File("src/not_changed.rs".into()))
            .contains("src/not_changed.rs"),
        "failed path should remain discoverable in history lookup"
    );
}

#[test]
fn bash_exit_field_populates_exit_code() {
    let events = vec![tool_event_from_result(
        "s1",
        "r1",
        1,
        "bash",
        &serde_json::json!({"command":"cargo check"}),
        r#"{"code":"error","summary":"exit=101","data":{"exit":101}}"#,
    )];
    assert_eq!(events[0].exit_code, Some(101));
    assert!(lookup(&events, LookupQuery::LastFailedCommand).contains("cargo check"));
}

#[test]
fn lookup_finds_last_failed_command() {
    let events = vec![tool_event_from_result(
        "s1",
        "r1",
        1,
        "bash",
        &serde_json::json!({"command":"cargo check"}),
        r#"{"code":"error","error":"failed","data":{"command":"cargo check","exit_code":101}}"#,
    )];
    assert!(lookup(&events, LookupQuery::LastFailedCommand).contains("cargo check"));
}

#[test]
fn legacy_history_event_line_defaults_version_and_rewrites_current_shape() {
    let legacy = r#"{"timestamp_ms":1,"session_id":"s1","run_id":"r1","step":1,"kind":"user_request","summary":"hello"}"#;
    let parsed = parse_events(legacy, "s1");
    assert_eq!(parsed.len(), 1);
    assert_eq!(parsed[0].version, 1);
    assert!(parsed[0].record_id.is_empty());
    assert!(parsed[0].provenance.is_none());
    let rewritten = serde_json::to_string(&parsed[0]).unwrap();
    assert!(rewritten.contains(r#""version":1"#));
}

#[test]
fn deliverable_evidence_inherits_latest_dependencies_without_claiming_completeness() {
    let workspace = tempfile::TempDir::new().unwrap();
    let roots = vec![workspace.path().to_path_buf()];
    std::fs::write(workspace.path().join("source.rs"), "fn observed() {}").unwrap();
    let args = serde_json::json!({"path": "source.rs"});
    let basis = spill::capture_tool_basis(&roots, "read", &args);
    let provenance =
        spill::finish_provenance(basis.clone(), basis, Some(&args), "bounded read result");
    let mut event = tool_event_from_result(
        "s1",
        "r1",
        1,
        "read",
        &args,
        r#"{"code":"ok","summary":"read"}"#,
    );
    event.provenance = Some(provenance);
    let record_id = event.record_id.clone();

    let (basis, lineage) = deliverable_evidence(&[event]);
    assert_eq!(lineage, vec![record_id]);
    let spill::FreshnessBasis::Dependencies {
        snapshots,
        complete,
    } = basis
    else {
        panic!("read evidence should contribute a dependency");
    };
    assert_eq!(snapshots.len(), 1);
    assert_eq!(snapshots[0].path, "source.rs");
    assert!(!complete, "derived answers must not claim complete lineage");
}

#[test]
fn new_history_events_use_the_versioned_lineage_shape() {
    let event = HistoryEvent::new("s1", "r1", 1, HistoryKind::ToolCompleted);
    assert_eq!(event.version, 2);
    assert!(!event.record_id.is_empty());
}

#[test]
fn journal_round_trips() {
    let dir = tempfile::TempDir::new().unwrap();
    let workspace = dunce::canonicalize(dir.path()).unwrap();
    let mut event = HistoryEvent::new("session-test", "run-test", 1, HistoryKind::UserRequest);
    event.summary = Some("hello".into());
    let layout = layout("session-test");
    append_event_nofollow(&workspace, &layout, &event).unwrap();
    let loaded = read_events_nofollow(&workspace, &layout).unwrap();
    assert_eq!(loaded.len(), 1);
    assert_eq!(loaded[0].summary.as_deref(), Some("hello"));
}

#[test]
fn a_journal_counts_its_lines_not_the_events_it_could_read() {
    let dir = tempfile::TempDir::new().unwrap();
    let workspace = dunce::canonicalize(dir.path()).unwrap();
    let layout = layout("session-lines");
    let event = HistoryEvent::new("session-lines", "run", 1, HistoryKind::UserRequest);
    append_event_nofollow(&workspace, &layout, &event).unwrap();
    // A line it cannot parse, and one of another session, are lines of the
    // journal all the same: dropping the oldest drops them too.
    let other = HistoryEvent::new("session-other", "run", 1, HistoryKind::UserRequest);
    let mut text = std::fs::read_to_string(workspace.join(&layout.journal)).unwrap();
    text.push_str("{not json\n\n");
    text.push_str(&serde_json::to_string(&other).unwrap());
    text.push('\n');
    std::fs::write(workspace.join(&layout.journal), &text).unwrap();
    let journal = read_journal_nofollow(&workspace, &layout).unwrap();
    assert_eq!((journal.events.len(), journal.lines), (1, 3));
    assert!(!journal.may_have_dropped());

    let full = Journal {
        events: Vec::new(),
        lines: JOURNAL_KEEP_LINES,
    };
    assert!(full.may_have_dropped());
}

#[cfg(unix)]
#[test]
fn journal_rejects_symlinked_file_targets() {
    use std::os::unix::fs::symlink;

    let dir = tempfile::TempDir::new().unwrap();
    let workspace = dunce::canonicalize(dir.path()).unwrap();
    let layout = layout("session-symlink");
    let session_dir = ensure_journal_dir_nofollow(&workspace, &layout).unwrap();
    let outside = dir.path().join("outside.jsonl");
    std::fs::write(&outside, "").unwrap();
    symlink(outside, session_dir.join("events.jsonl")).unwrap();

    let event = HistoryEvent::new("session-symlink", "run-test", 1, HistoryKind::UserRequest);
    assert!(append_event_nofollow(&workspace, &layout, &event).is_err());
    assert!(read_events_nofollow(&workspace, &layout).is_err());
}

#[test]
fn journal_rejects_events_of_another_session() {
    let dir = tempfile::TempDir::new().unwrap();
    let event = HistoryEvent::new("session-a", "run", 1, HistoryKind::UserRequest);
    let error = append_event_nofollow(dir.path(), &layout("session-b"), &event).unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::InvalidInput);
}

#[test]
fn session_artifacts_are_reported_as_recoverable() {
    let events = vec![tool_event_from_result(
        "s1",
        "r1",
        1,
        "read",
        &serde_json::json!({"path":".lulu/sessions/s1/artifacts/answer-1.md"}),
        r#"{"summary":"read","data":{"path":".lulu/sessions/s1/artifacts/answer-1.md"}}"#,
    )];
    let state = task_state_from_events(&events, &layout("s1"));
    assert_eq!(
        state.artifacts,
        vec![".lulu/sessions/s1/artifacts/answer-1.md"]
    );
}

#[test]
fn finish_rejection_is_searchable_and_not_an_error() {
    let mut rejected = HistoryEvent::new("s1", "r1", 3, HistoryKind::FinishRejected);
    rejected.summary = Some("grounding: the count is unsupported".to_string());
    let events = vec![rejected];
    let state = task_state_from_events(&events, &layout("s1"));
    assert!(
        state.recent_errors.is_empty(),
        "a rejected draft is not a turn error"
    );
    assert_eq!(
        lookup(&events, LookupQuery::Search("grounding".into())),
        "answer rejected (grounding: the count is unsupported)"
    );
}

#[test]
fn stall_nudge_is_searchable_and_ignored_by_task_state() {
    let mut nudged = HistoryEvent::new("s1", "r1", 2, HistoryKind::StallNudged);
    nudged.summary = Some("ends_with_colon: Let me read the remaining crates:".to_string());
    let line = serde_json::to_string(&nudged).unwrap();
    assert!(line.contains(r#""kind":"stall_nudged""#), "{line}");
    let events = parse_events(&line, "s1");
    assert_eq!(events.len(), 1);
    assert_eq!(
        task_state_from_events(&events, &layout("s1")),
        TaskState::default(),
        "task-state derivation ignores a stall nudge"
    );
    assert_eq!(
        lookup(&events, LookupQuery::Search("remaining crates".into())),
        "stall nudged (ends_with_colon: Let me read the remaining crates:)"
    );
}

#[test]
fn an_incomplete_turn_is_searchable_and_not_a_turn_error() {
    let mut incomplete = HistoryEvent::new("s1", "r1", 3, HistoryKind::TurnIncomplete);
    incomplete.summary = Some("stalled: Let me read the remaining crates:".to_string());
    let line = serde_json::to_string(&incomplete).unwrap();
    assert!(line.contains(r#""kind":"turn_incomplete""#), "{line}");
    let events = parse_events(&line, "s1");
    assert_eq!(events.len(), 1);
    assert_eq!(
        task_state_from_events(&events, &layout("s1")),
        TaskState::default(),
        "an incomplete turn is not an error in the task state"
    );
    assert_eq!(
        lookup(&events, LookupQuery::Search("remaining crates".into())),
        "turn incomplete (stalled: Let me read the remaining crates:)"
    );
}

#[test]
fn a_kind_this_reader_does_not_know_is_skipped() {
    // What an older reader sees when a newer build journals a kind it lacks
    // (as `stall_nudged` once was): that line is skipped, the rest is read.
    let journal = concat!(
        r#"{"timestamp_ms":1,"session_id":"s1","run_id":"r1","step":0,"kind":"user_request","summary":"hi"}"#,
        "\n",
        r#"{"timestamp_ms":2,"session_id":"s1","run_id":"r1","step":1,"kind":"some_future_kind","summary":"x"}"#,
        "\n",
        r#"{"timestamp_ms":3,"session_id":"s1","run_id":"r1","step":1,"kind":"turn_completed"}"#,
    );
    let kinds: Vec<_> = parse_events(journal, "s1")
        .into_iter()
        .map(|event| event.kind)
        .collect();
    assert_eq!(
        kinds,
        vec![HistoryKind::UserRequest, HistoryKind::TurnCompleted]
    );
}
