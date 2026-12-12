//! Conversation tests of recording a turn: saved, spilled, cancelled, incomplete or out of steps.

use super::*;

#[tokio::test]
async fn a_recorded_turn_saves_the_durable_pair_after_the_prior_conversation() {
    let fixture = fixture("the <thinking>hidden</thinking>answer", 128_000, Vec::new());
    let session = "20260925-conversation-pair";
    fixture
        .store
        .save_transcript(
            session,
            &[Message::user("before"), Message::assistant_text("earlier")],
            "m",
            ".",
        )
        .await
        .unwrap();

    let settled = settle(&fixture.bundle, session, "question").await;
    assert_eq!(settled.output(), "the answer", "leaked tags are filtered");
    let record = fixture.bundle.record_turn(settled).await;
    assert!(record.context().used_tokens > 0);
    let saved = fixture.bundle.save_turn(record).await;
    assert_eq!(saved, Some(Ok(session.to_string())));

    let stored = fixture.store.load_transcript(session).await.unwrap();
    let texts: Vec<String> = stored.iter().map(Message::text_content).collect();
    assert_eq!(texts, ["before", "earlier", "question", "the answer"]);
    assert!(stored[2].run_id.is_some(), "the pair keeps its run id");
    assert_eq!(stored[2].run_id, stored[3].run_id);
    assert_eq!(stored[3].conversation_id.as_deref(), Some(session));
}

#[tokio::test]
async fn a_turn_without_a_session_id_is_not_saved() {
    let fixture = fixture("answer", 128_000, Vec::new());
    let settled = settle(&fixture.bundle, "", "question").await;
    let record = fixture.bundle.record_turn(settled).await;
    assert_eq!(fixture.bundle.save_turn(record).await, None);
}

#[tokio::test]
async fn record_turn_spills_an_oversized_answer() {
    let fixture = fixture("", 4_096, Vec::new());
    let workspace = fixture.workspace.path();
    let session_id = "20260702-f4-spill";
    let layout = fixture
        .store
        .layout(session_id)
        .expect("valid test session id");
    let huge = format!("# Big answer\n{}", "detail ".repeat(3_000));
    std::fs::write(workspace.join("source.rs"), "fn observed() {}").unwrap();
    let roots = vec![workspace.to_path_buf()];
    let args = serde_json::json!({"path": "source.rs"});
    let basis = capabilities_core::spill::capture_tool_basis(&roots, "read", &args);
    let provenance = capabilities_core::spill::finish_provenance(
        basis.clone(),
        basis,
        Some(&args),
        "read result",
    );
    let mut observation = history::tool_event_from_result(
        session_id,
        "source-run",
        1,
        "read",
        &args,
        r#"{"code":"ok","summary":"read"}"#,
    );
    observation.provenance = Some(provenance);
    let observation_id = observation.record_id.clone();
    history::append_event_nofollow(workspace, &layout, &observation).unwrap();

    let run: Arc<str> = Arc::from("run-spill");
    let conversation: Arc<str> = Arc::from(session_id);
    let settled = SettledTurn {
        session_id: session_id.to_string(),
        history: Vec::new(),
        text: "expanded user".to_string(),
        images: Vec::new(),
        new_messages: vec![
            Message::user("expanded user").stamped(Some(&run), Some(&conversation)),
            Message::assistant_text(huge.clone()).stamped(Some(&run), Some(&conversation)),
        ],
        output: huge.clone(),
        incomplete: None,
        report: String::new(),
        recovered: false,
        usage: Usage::default(),
    };
    let record = fixture.bundle.record_turn(settled).await;
    assert!(matches!(
        fixture.bundle.save_turn(record).await,
        Some(Ok(_))
    ));

    let saved = fixture
        .store
        .load_transcript(session_id)
        .await
        .expect("saved session should load");
    let durable = saved[1].text_content();
    assert!(durable.starts_with("# Big answer"));
    assert!(durable.contains(".lulu/sessions/20260702-f4-spill/artifacts/answer-"));
    assert!(
        durable.chars().count() < huge.chars().count(),
        "durable response should be the spill view, not the full answer"
    );
    let manifest = std::fs::read_to_string(workspace.join(&layout.manifest)).unwrap();
    let artifact = capabilities_core::spill::parse_manifest(&manifest)
        .pop()
        .unwrap();
    let artifact_provenance = artifact.provenance.unwrap();
    assert_eq!(artifact_provenance.derived_from, vec![observation_id]);
    assert!(matches!(
        artifact_provenance.basis,
        capabilities_core::spill::FreshnessBasis::Dependencies {
            complete: false,
            ..
        }
    ));
}

#[tokio::test]
async fn a_cancelled_turn_is_saved_as_an_interrupted_pair() {
    let fixture = fixture("", 4_096, Vec::new());
    let session_id = "20260708-cancelled-turn";

    let record = fixture
        .bundle
        .record_cancelled_turn(
            session_id,
            "run-cancelled",
            "please refactor the parser",
            Vec::new(),
            None,
        )
        .await
        .expect("an unsaved session reads as empty");
    assert!(matches!(
        fixture.bundle.save_turn(record).await,
        Some(Ok(_))
    ));

    let saved = fixture
        .store
        .load_transcript(session_id)
        .await
        .expect("cancelled turn session should load");
    assert_eq!(saved.len(), 2);
    assert_eq!(saved[0].text_content(), "please refactor the parser");
    let marker = saved[1].text_content();
    assert!(marker.contains("<turn_cancelled>"));
    assert!(marker.contains("no assistant answer was completed or saved"));
    for message in &saved {
        assert_eq!(message.conversation_id.as_deref(), Some(session_id));
        assert_eq!(message.run_id.as_deref(), Some("run-cancelled"));
    }
}

/// An incomplete turn is saved marked as incomplete: its narration is never
/// stored as the answer, and the pair keeps the run's ids.
#[tokio::test]
async fn an_incomplete_turn_is_saved_marked_not_as_its_narration() {
    let fixture = fixture("", 4_096, Vec::new());
    let session_id = "20260926-incomplete-turn";
    let run: Arc<str> = Arc::from("run-incomplete");
    let conversation: Arc<str> = Arc::from(session_id);
    let narration = "Let me read the remaining crates:";
    let settled = SettledTurn {
        session_id: session_id.to_string(),
        history: Vec::new(),
        text: "what if the acp needs to search the web?".to_string(),
        images: Vec::new(),
        new_messages: vec![
            Message::user("what if the acp needs to search the web?")
                .stamped(Some(&run), Some(&conversation)),
            Message::assistant_text(narration).stamped(Some(&run), Some(&conversation)),
        ],
        output: String::new(),
        incomplete: Some(TurnIncomplete {
            reason: crate::IncompleteReason::Stalled,
            promised: narration.to_string(),
            recovery_spent: false,
        }),
        report: String::new(),
        recovered: false,
        usage: Usage::default(),
    };
    let record = fixture.bundle.record_turn(settled).await;
    assert!(matches!(
        fixture.bundle.save_turn(record).await,
        Some(Ok(_))
    ));

    let saved = fixture
        .store
        .load_transcript(session_id)
        .await
        .expect("incomplete turn session should load");
    assert_eq!(saved.len(), 2);
    let marker = saved[1].text_content();
    assert!(
        marker.starts_with("<turn_incomplete reason=\"stalled\">"),
        "{marker}"
    );
    assert!(marker.contains("No final answer was given"), "{marker}");
    assert!(
        marker.contains(&format!("it said \"{narration}\" but made no tool call")),
        "the marker names the promise, as a fact: {marker}"
    );
    assert!(
        !marker.starts_with(narration),
        "the narration is not stored as the answer"
    );
    assert_eq!(saved[1].run_id.as_deref(), Some("run-incomplete"));
    assert_eq!(saved[1].conversation_id.as_deref(), Some(session_id));
}

/// A turn that ran out of steps is saved with the model's report, trimmed of
/// the blank lines around it, and the marker after it; the stored answer is no
/// longer the marker alone.
#[tokio::test]
async fn a_turn_that_ran_out_of_steps_is_saved_as_its_report_and_the_marker() {
    let fixture = fixture("", 4_096, Vec::new());
    let session_id = "20261206-iteration-cap";
    let run: Arc<str> = Arc::from("run-cap");
    let conversation: Arc<str> = Arc::from(session_id);
    let settled = SettledTurn {
        session_id: session_id.to_string(),
        history: Vec::new(),
        text: "run the checks".to_string(),
        images: Vec::new(),
        new_messages: vec![
            Message::user("run the checks").stamped(Some(&run), Some(&conversation)),
            Message::assistant_text("Fmt and clippy passed.")
                .stamped(Some(&run), Some(&conversation)),
        ],
        output: String::new(),
        incomplete: Some(TurnIncomplete {
            reason: crate::IncompleteReason::IterationCap,
            promised: "100".to_string(),
            recovery_spent: false,
        }),
        report: "\n\nFmt and clippy passed. Tests are still running.\n\n".to_string(),
        recovered: false,
        usage: Usage::default(),
    };
    let record = fixture.bundle.record_turn(settled).await;
    assert!(matches!(
        fixture.bundle.save_turn(record).await,
        Some(Ok(_))
    ));
    let saved = fixture
        .store
        .load_transcript(session_id)
        .await
        .expect("the session loads");
    let answer = saved[1].text_content();
    assert!(
        answer.starts_with("Fmt and clippy passed. Tests are still running.\n\n<turn_incomplete reason=\"iteration_cap\">"),
        "{answer}"
    );
    assert!(
        answer.contains("it used up its 100 steps for one turn"),
        "{answer}"
    );
    // The report is the answer: the marker does not say none was given, nor
    // that every call ran.
    assert!(!answer.contains("No final answer was given"), "{answer}");
    assert!(
        !answer.contains("any tool calls from that turn did run"),
        "{answer}"
    );
    assert!(answer.contains("was held and did not run"), "{answer}");
}
