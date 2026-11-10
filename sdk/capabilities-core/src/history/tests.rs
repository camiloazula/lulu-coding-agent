use super::*;

fn layout(session_id: &str) -> SessionLayout {
    SessionLayout::under(Path::new(".lulu/sessions"), session_id).unwrap()
}

/// What a lookup of `query` says, without its cap flag.
fn lookup(events: &[HistoryEvent], query: LookupQuery) -> String {
    lookup_result(events, &query).text
}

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
            r#"{"error":"denied"}"#,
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
        r#"{"error":"failed","data":{"command":"cargo check","exit_code":101}}"#,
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
    let workspace = dir.path().canonicalize().unwrap();
    let mut event = HistoryEvent::new("session-test", "run-test", 1, HistoryKind::UserRequest);
    event.summary = Some("hello".into());
    let layout = layout("session-test");
    append_event_nofollow(&workspace, &layout, &event).unwrap();
    let loaded = read_events_nofollow(&workspace, &layout).unwrap();
    assert_eq!(loaded.len(), 1);
    assert_eq!(loaded[0].summary.as_deref(), Some("hello"));
}

#[cfg(unix)]
#[test]
fn journal_rejects_symlinked_file_targets() {
    use std::os::unix::fs::symlink;

    let dir = tempfile::TempDir::new().unwrap();
    let workspace = dir.path().canonicalize().unwrap();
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

/// A journal event of `kind` in run `run`, with `summary`.
fn event(run: &str, kind: HistoryKind, summary: &str) -> HistoryEvent {
    let mut event = HistoryEvent::new("s1", run, 0, kind);
    event.summary = (!summary.is_empty()).then(|| summary.to_string());
    event
}

fn read_event(run: &str, path: &str) -> HistoryEvent {
    tool_event_from_result(
        "s1",
        run,
        1,
        "read",
        &serde_json::json!({ "path": path }),
        &format!(r#"{{"summary":"FILE {path}","data":{{"path":"{path}"}}}}"#),
    )
}

fn recovered(run: &str, question: &str, resumes: &str) -> HistoryEvent {
    let mut event = event(run, HistoryKind::TurnRecovered, question);
    event.target = Some(resumes.to_string());
    event
}

#[test]
fn the_last_turn_is_the_latest_run_that_ended() {
    assert_eq!(last_turn(&[]), None);
    let events = vec![
        event("r1", HistoryKind::UserRequest, "first"),
        event("r1", HistoryKind::TurnCompleted, "turn completed"),
        event("r2", HistoryKind::UserRequest, "what is in the crates?"),
        read_event("r2", "crates/acp/Cargo.toml"),
        event(
            "r2",
            HistoryKind::StallNudged,
            "ends_with_colon: Let me read:",
        ),
        event("r2", HistoryKind::TurnIncomplete, "stalled: Let me read:"),
        // A run that started and never ended (the process died) is not the
        // last turn.
        event("r3", HistoryKind::UserRequest, "lost"),
    ];
    let last = last_turn(&events).expect("a run ended");
    assert_eq!(last.runs, ["r2"]);
    assert_eq!(last.question.as_deref(), Some("what is in the crates?"));
    assert_eq!(
        last.ending,
        TurnEnding::Incomplete {
            summary: "stalled: Let me read:".into()
        }
    );
    assert_eq!(last.inspected_files, ["crates/acp/Cargo.toml"]);
    assert!(last.is_unfinished());
    assert!(!last.recovery_spent(), "one strike");
}

#[test]
fn every_ending_is_read_and_only_three_are_unfinished() {
    let cases = [
        (HistoryKind::TurnCompleted, TurnEnding::Completed, false),
        (HistoryKind::TurnDeferred, TurnEnding::Deferred, false),
        (
            HistoryKind::TurnErrored,
            TurnEnding::Errored {
                summary: "why".into(),
            },
            true,
        ),
        (HistoryKind::TurnCancelled, TurnEnding::Cancelled, true),
        (
            HistoryKind::TurnIncomplete,
            TurnEnding::Incomplete {
                summary: "why".into(),
            },
            true,
        ),
    ];
    for (kind, ending, unfinished) in cases {
        let events = vec![
            event("r1", HistoryKind::UserRequest, "q"),
            event("r1", kind.clone(), "why"),
        ];
        let last = last_turn(&events).expect("the run ended");
        assert_eq!(last.ending, ending, "{kind:?}");
        assert_eq!(last.is_unfinished(), unfinished, "{kind:?}");
    }
}

#[test]
fn a_resumed_turn_keeps_its_question_and_every_run_that_tried_it() {
    let mut events = vec![
        event("r1", HistoryKind::UserRequest, "what is in the crates?"),
        read_event("r1", "a.rs"),
        event("r1", HistoryKind::TurnIncomplete, "stalled: Let me read:"),
        event("r2", HistoryKind::UserRequest, "go on"),
        recovered("r2", "what is in the crates?", "r1"),
        read_event("r2", "b.rs"),
        read_event("r2", "a.rs"),
        event("r2", HistoryKind::TurnErrored, "server went away"),
    ];
    let last = last_turn(&events).expect("a run ended");
    assert_eq!(last.runs, ["r1", "r2"]);
    assert_eq!(last.question.as_deref(), Some("what is in the crates?"));
    assert_eq!(last.inspected_files, ["b.rs", "a.rs"]);
    assert!(
        !last.recovery_spent(),
        "an error is not a second stall: the next message resumes again"
    );

    events.push(event("r3", HistoryKind::UserRequest, "again"));
    events.push(recovered("r3", "what is in the crates?", "r2"));
    events.push(event("r3", HistoryKind::TurnIncomplete, "stalled"));
    let last = last_turn(&events).expect("a run ended");
    assert_eq!(last.runs, ["r1", "r2", "r3"]);
    assert!(last.recovery_spent(), "a resumed run stalled: two strikes");

    // A later question starts over.
    events.push(event("r4", HistoryKind::UserRequest, "something else"));
    events.push(event("r4", HistoryKind::TurnIncomplete, "stalled"));
    let last = last_turn(&events).expect("a run ended");
    assert_eq!(last.runs, ["r4"]);
    assert!(!last.recovery_spent());
}

#[test]
fn a_recovery_chain_that_loops_back_stops() {
    let events = vec![
        recovered("r1", "q", "r2"),
        recovered("r2", "q", "r1"),
        event("r2", HistoryKind::TurnIncomplete, "stalled"),
    ];
    let last = last_turn(&events).expect("a run ended");
    assert_eq!(last.runs, ["r1", "r2"]);
    assert_eq!(last.question, None, "no run journaled a request");
}

#[test]
fn a_recovered_turn_is_searchable_and_works_on_its_question() {
    let events = vec![
        event("r2", HistoryKind::UserRequest, "go on"),
        recovered("r2", "what is in the crates?", "r1"),
    ];
    let line = serde_json::to_string(&events[1]).unwrap();
    assert!(line.contains(r#""kind":"turn_recovered""#), "{line}");
    assert_eq!(
        task_state_from_events(&events, &layout("s1"))
            .latest_user_request
            .as_deref(),
        Some("what is in the crates?"),
        "the request being worked on is the restated question"
    );
    assert_eq!(
        lookup(&events, LookupQuery::Search("crates".into())),
        "turn recovered (what is in the crates?)"
    );
}

#[test]
fn a_lookup_past_its_item_limit_says_it_is_capped() {
    // Nine matches, eight listed: the lookup is capped. Eight matches exactly
    // list them all and are not capped: nothing was left out.
    let matching = |n: u32| {
        let mut event = HistoryEvent::new("s1", "r1", n, HistoryKind::UserRequest);
        event.summary = Some(format!("needle {n}"));
        event
    };
    let nine: Vec<HistoryEvent> = (1..=9).map(matching).collect();
    let needle = LookupQuery::Search("needle".into());
    let capped = lookup_result(&nine, &needle);
    assert!(capped.capped);
    assert_eq!(capped.text.lines().count(), 8, "{}", capped.text);
    assert_eq!(lookup(&nine, needle.clone()), capped.text);

    let eight: Vec<HistoryEvent> = (1..=8).map(matching).collect();
    let whole = lookup_result(&eight, &needle);
    assert!(!whole.capped);
    assert_eq!(whole.text.lines().count(), 8, "{}", whole.text);
}

fn bash_event(n: u32, command: &str, exit: i32) -> HistoryEvent {
    tool_event_from_result(
        "s1",
        "r1",
        n,
        "bash",
        &serde_json::json!({ "command": command }),
        &format!(r#"{{"data":{{"command":"{command}","exit_code":{exit}}}}}"#),
    )
}

#[test]
fn each_kind_of_lookup_answers_from_the_journal() {
    let events = vec![
        bash_event(1, "cargo test", 0),
        bash_event(2, "cargo check", 101),
        tool_event_from_result(
            "s1",
            "r1",
            3,
            "read",
            &serde_json::json!({"path":"src/lib.rs"}),
            r#"{"summary":"FILE src/lib.rs","data":{"path":"src/lib.rs"}}"#,
        ),
        bash_event(4, "cargo build", 0),
    ];
    let text = |query: LookupQuery| lookup(&events, query);
    // The newest of each: `cargo check` failed, `cargo build` passed.
    assert!(text(LookupQuery::LastFailedCommand).contains("cargo check"));
    assert!(text(LookupQuery::LastSuccessfulTest).contains("cargo build"));
    assert!(text(LookupQuery::File("src/lib.rs".into())).starts_with("read src/lib.rs"));
    // `search` reads the whole recorded event, in any case.
    assert!(text(LookupQuery::Search("CARGO TEST".into())).contains("cargo test"));
    assert_eq!(
        text(LookupQuery::Search("nothing like it".into())),
        "No matching history events recorded."
    );
    assert_eq!(
        lookup(&[], LookupQuery::LastFailedCommand),
        "No failed command recorded."
    );
    assert_eq!(
        lookup(&[], LookupQuery::LastSuccessfulTest),
        "No successful command recorded."
    );
}

#[test]
fn a_query_is_a_kind_and_a_value_and_only_file_and_search_need_one() {
    let query = |kind, value| LookupQuery::new(kind, value);
    assert_eq!(
        query(LookupKind::File, Some("  src/a.rs ")),
        Ok(LookupQuery::File("src/a.rs".into())),
        "the value is trimmed"
    );
    assert_eq!(
        query(LookupKind::Search, Some("boom")),
        Ok(LookupQuery::Search("boom".into()))
    );
    for kind in [LookupKind::File, LookupKind::Search] {
        assert_eq!(query(kind, None), Err(MissingValue(kind)));
        assert_eq!(query(kind, Some("  ")), Err(MissingValue(kind)), "empty");
        assert!(kind.takes_value());
    }
    // A value given to a kind that takes none is ignored.
    for (kind, expected) in [
        (
            LookupKind::LastFailedCommand,
            LookupQuery::LastFailedCommand,
        ),
        (
            LookupKind::LastSuccessfulTest,
            LookupQuery::LastSuccessfulTest,
        ),
    ] {
        assert_eq!(query(kind, Some("ignored")), Ok(expected.clone()));
        assert_eq!(expected.value(), None);
        assert!(!kind.takes_value());
    }
    assert_eq!(LookupQuery::File("a".into()).value(), Some("a"));
    assert_eq!(LookupQuery::Search("a".into()).kind(), LookupKind::Search);
}

/// A kind is read in any case, and `last_passed_command` is read as
/// `last_successful_test`; the schema still lists the four names only.
#[test]
fn a_kind_is_read_in_any_case_and_an_old_name_is_accepted() {
    let read = |text: &str| serde_json::from_value::<LookupKind>(serde_json::json!(text));
    assert_eq!(read("Search").unwrap(), LookupKind::Search);
    assert_eq!(read("FILE").unwrap(), LookupKind::File);
    assert_eq!(
        read(" Last_Failed_Command ").unwrap(),
        LookupKind::LastFailedCommand
    );
    assert_eq!(
        read("last_passed_command").unwrap(),
        LookupKind::LastSuccessfulTest
    );
    assert_eq!(LookupKind::parse("nonsense"), None);
    let schema = serde_json::to_value(schemars::schema_for!(LookupKind)).unwrap();
    assert!(
        !schema.to_string().contains("last_passed_command"),
        "{schema}"
    );
}

/// The kinds are one enum: the name a model sends, the name the echoed result
/// carries and the schema's `enum` are its serde names, which `as_str` spells.
#[test]
fn the_kinds_spell_the_same_in_serde_and_in_as_str() {
    for kind in LookupKind::ALL {
        assert_eq!(serde_json::to_value(kind).unwrap(), kind.as_str());
        assert_eq!(
            serde_json::from_value::<LookupKind>(serde_json::json!(kind.as_str())).unwrap(),
            kind
        );
    }
    // A kind this reader does not know is refused with the four names.
    let error = serde_json::from_value::<LookupKind>(serde_json::json!("query"))
        .unwrap_err()
        .to_string();
    for kind in LookupKind::ALL {
        assert!(error.contains(kind.as_str()), "{error}");
    }
    let schema = serde_json::to_value(schemars::schema_for!(LookupKind)).unwrap();
    assert_eq!(
        schema["enum"],
        serde_json::json!(LookupKind::ALL.map(LookupKind::as_str)),
        "{schema}"
    );
}
