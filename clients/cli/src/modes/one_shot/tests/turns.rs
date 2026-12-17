//! How a one-shot turn runs and ends: its permission mode, approvals, retry and errors.

use super::*;

#[tokio::test]
async fn a_one_shot_permission_mode_is_set_on_its_session_before_the_turn() {
    let (op_tx, mut op_rx) = mpsc::channel(4);
    let agent = tokio::spawn(async move {
        let Some(AgentOp::SetSessionSetting {
            session_id,
            name,
            value,
            reply,
        }) = op_rx.recv().await
        else {
            panic!("expected SetSessionSetting");
        };
        let _ = reply.send(Ok(value.clone()));
        (session_id, name, value)
    });

    set_one_shot_permission_mode(&op_tx, "one-shot-id", capability_permission::Mode::Manual)
        .await
        .expect("the agent accepted the mode");
    let (session_id, name, value) = agent.await.expect("the agent task");
    assert_eq!(session_id, "one-shot-id");
    assert_eq!(name, capability_permission::MODE_SETTING);
    assert_eq!(value, "manual");
}

#[tokio::test]
async fn a_rejected_one_shot_permission_mode_fails_the_run() {
    let (op_tx, mut op_rx) = mpsc::channel(4);
    tokio::spawn(async move {
        if let Some(AgentOp::SetSessionSetting { reply, .. }) = op_rx.recv().await {
            // What the agent says when no permission capability is loaded.
            let _ = reply.send(Err(agent::SessionSettingError::Unknown {
                name: capability_permission::MODE_SETTING.to_string(),
                known: Vec::new(),
            }));
        }
    });

    let error =
        set_one_shot_permission_mode(&op_tx, "one-shot-id", capability_permission::Mode::Bypass)
            .await
            .expect_err("a rejected mode stops the one-shot run");
    let message = error.to_string();
    assert!(message.contains("`bypass` was not applied"), "{message}");
    assert!(
        message.contains("unknown setting `mode`; known settings: none"),
        "{message}"
    );

    let (closed_tx, closed_rx) = mpsc::channel(1);
    drop(closed_rx);
    let error = set_one_shot_permission_mode(&closed_tx, "id", capability_permission::Mode::Manual)
        .await
        .expect_err("a stopped agent fails the run");
    assert!(error.to_string().contains("the agent stopped"));
}

#[tokio::test]
async fn one_shot_reports_agent_errors() {
    let (op_tx, mut op_rx) = mpsc::channel(4);
    let (event_tx, mut event_rx) = mpsc::channel(4);
    event_tx
        .send(AgentEvent::Error {
            message: "provider unavailable".to_string(),
            source: AgentErrorSource::Run,
        })
        .await
        .unwrap();

    let error = run_one_shot(&op_tx, &mut event_rx, String::new(), "hello".to_string())
        .await
        .expect_err("agent error must make one-shot fail");
    // The title every frontend shows (§9.10), then the cause.
    assert_eq!(
        error.to_string(),
        format!("{}: provider unavailable", TurnProblem::Failed.title())
    );
    assert!(matches!(op_rx.recv().await, Some(AgentOp::Chat { .. })));
    assert!(matches!(op_rx.recv().await, Some(AgentOp::Shutdown)));

    // A session-layer failure is `Lulu could not run the turn`.
    let (event_tx, mut event_rx) = mpsc::channel(4);
    event_tx
        .send(AgentEvent::Error {
            message: "the conversation will not load".to_string(),
            source: AgentErrorSource::Agent,
        })
        .await
        .unwrap();
    let error = run_one_shot(&op_tx, &mut event_rx, String::new(), "hello".to_string())
        .await
        .expect_err("a session-layer error must make one-shot fail");
    assert!(error
        .to_string()
        .starts_with(&format!("{}: ", TurnProblem::NotRun.title())));

    // A server out of memory is `The server ran out of memory`, then the
    // server's words.
    let (event_tx, mut event_rx) = mpsc::channel(4);
    event_tx
        .send(AgentEvent::Error {
            message: "Model does not fit under the dynamic memory ceiling".to_string(),
            source: AgentErrorSource::OutOfMemory,
        })
        .await
        .unwrap();
    let error = run_one_shot(&op_tx, &mut event_rx, String::new(), "hello".to_string())
        .await
        .expect_err("a server out of memory must make one-shot fail");
    assert_eq!(
        error.to_string(),
        "The server ran out of memory: Model does not fit under the dynamic memory ceiling"
    );
}

/// One-shot has nobody to ask: it answers every approval `Unattended`
/// (never a person's `Deny`), even one that offers an allow for the
/// session, and the turn goes on to its answer.
#[tokio::test]
async fn one_shot_denies_every_approval() {
    let (op_tx, mut op_rx) = mpsc::channel(4);
    let (event_tx, mut event_rx) = mpsc::channel(8);
    for event in [
        AgentEvent::ApprovalRequest {
            approval_id: 3,
            tool_name: "bash".to_string(),
            label: agent::capabilities_core::tool_label(
                "bash",
                &serde_json::json!({"command": "cargo test"}),
            ),
            args: serde_json::json!({"command": "cargo test"}),
            call_id: "c1".to_string(),
            session_rule: Some("cargo test".to_string()),
            findings: Vec::new(),
        },
        AgentEvent::TextDelta {
            data: "It was denied.".to_string(),
        },
        AgentEvent::Done {
            input_tokens: 1,
            output_tokens: 1,
        },
        AgentEvent::TurnIdle,
    ] {
        event_tx.send(event).await.unwrap();
    }

    let (mut out, mut err) = (Vec::new(), Vec::new());
    run_one_shot_to(
        &op_tx,
        &mut event_rx,
        "one-shot".to_string(),
        "run the tests".to_string(),
        &mut out,
        &mut err,
    )
    .await
    .expect("a denied call still ends the turn");
    assert!(matches!(op_rx.recv().await, Some(AgentOp::Chat { .. })));
    assert!(matches!(
        op_rx.recv().await,
        Some(AgentOp::ApprovalResponse {
            approval_id: 3,
            answer: agent::ApprovalAnswer::Unattended,
        })
    ));
    assert_eq!(String::from_utf8(out).unwrap(), "It was denied.\n");
}

/// `/retry` asks the agent to run the session's last question again; the
/// turn it runs prints like any other.
#[tokio::test]
async fn one_shot_retry_runs_the_last_question_again() {
    let (op_tx, mut op_rx) = mpsc::channel(4);
    let (event_tx, mut event_rx) = mpsc::channel(4);
    for event in [
        AgentEvent::TextDelta {
            data: "the answer".to_string(),
        },
        AgentEvent::Done {
            input_tokens: 1,
            output_tokens: 1,
        },
        AgentEvent::TurnIdle,
    ] {
        event_tx.send(event).await.unwrap();
    }

    let (mut out, mut err) = (Vec::new(), Vec::new());
    run_one_shot_to(
        &op_tx,
        &mut event_rx,
        "20260926-retry".to_string(),
        " /retry ".to_string(),
        &mut out,
        &mut err,
    )
    .await
    .expect("the retried turn answers");
    assert_eq!(String::from_utf8(out).unwrap(), "the answer\n");
    assert!(matches!(
        op_rx.recv().await,
        Some(AgentOp::Retry { session_id }) if session_id == "20260926-retry"
    ));
    assert!(matches!(op_rx.recv().await, Some(AgentOp::Shutdown)));
}

/// An incomplete turn never puts its narration on stdout (text before a
/// tool call is still printed), and the run fails with the notice.
#[tokio::test]
async fn one_shot_fails_an_incomplete_turn_and_keeps_its_narration_off_stdout() {
    let (op_tx, mut op_rx) = mpsc::channel(4);
    let (event_tx, mut event_rx) = mpsc::channel(16);
    for event in [
        AgentEvent::TextDelta {
            data: "Checking.".to_string(),
        },
        AgentEvent::ToolStart {
            label: registration::label_of("read", &serde_json::json!({"path": "a.rs"})),
            name: "read".to_string(),
            args: serde_json::json!({"path": "a.rs"}),
            call_id: "call_1".to_string(),
        },
        AgentEvent::TextDelta {
            data: "Let me read the remaining crates:".to_string(),
        },
        AgentEvent::TurnIncomplete {
            ending: agent::TurnIncomplete {
                reason: agent::IncompleteReason::Stalled,
                promised: "Let me read the remaining crates:".to_string(),
                recovery_spent: false,
            },
        },
        AgentEvent::Done {
            input_tokens: 1,
            output_tokens: 1,
        },
        AgentEvent::TurnIdle,
    ] {
        event_tx.send(event).await.unwrap();
    }

    let (mut out, mut err) = (Vec::new(), Vec::new());
    let error = run_one_shot_to(
        &op_tx,
        &mut event_rx,
        String::new(),
        "hello".to_string(),
        &mut out,
        &mut err,
    )
    .await
    .expect_err("an incomplete turn is not a successful one-shot");
    let ending = agent::TurnIncomplete {
        reason: agent::IncompleteReason::Stalled,
        promised: "Let me read the remaining crates:".to_string(),
        recovery_spent: false,
    };
    assert_eq!(
        error.to_string(),
        format!(
            "{}: {}",
            TurnProblem::incomplete(&ending).title(),
            ending.detail()
        )
    );
    assert_eq!(
        String::from_utf8(out).unwrap(),
        "Checking.\n",
        "stdout never carries the narration"
    );
    assert!(err.is_empty());
    assert!(matches!(op_rx.recv().await, Some(AgentOp::Chat { .. })));
    assert!(matches!(op_rx.recv().await, Some(AgentOp::Shutdown)));

    // With nothing printed before it, stdout stays empty.
    let (event_tx, mut event_rx) = mpsc::channel(16);
    for event in [
        AgentEvent::TextDelta {
            data: "Let me look:".to_string(),
        },
        AgentEvent::TurnIncomplete {
            ending: agent::TurnIncomplete {
                reason: agent::IncompleteReason::MaxTokens,
                promised: String::new(),
                recovery_spent: true,
            },
        },
        AgentEvent::Done {
            input_tokens: 1,
            output_tokens: 1,
        },
        AgentEvent::TurnIdle,
    ] {
        event_tx.send(event).await.unwrap();
    }
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let error = run_one_shot_to(
        &op_tx,
        &mut event_rx,
        String::new(),
        "hello".to_string(),
        &mut out,
        &mut err,
    )
    .await
    .expect_err("an incomplete turn is not a successful one-shot");
    assert!(out.is_empty(), "{:?}", String::from_utf8_lossy(&out));
    // The second strike fails with its problem, in the words every
    // frontend shows.
    let ending = agent::TurnIncomplete {
        reason: agent::IncompleteReason::MaxTokens,
        promised: String::new(),
        recovery_spent: true,
    };
    assert_eq!(
        error.to_string(),
        format!(
            "{}: {}",
            TurnProblem::incomplete(&ending).title(),
            ending.detail()
        )
    );
    let title = ending.title();
    assert!(error.to_string().contains(title));
    // That title is the one `agent::present` gives every frontend.
    assert_eq!(
        title,
        TurnProblem::Incomplete { again: true }.title(),
        "the second strike's title"
    );
}

#[tokio::test]
async fn one_shot_keeps_the_text_before_an_error() {
    let (op_tx, _op_rx) = mpsc::channel(4);
    let (event_tx, mut event_rx) = mpsc::channel(8);
    for event in [
        AgentEvent::TextDelta {
            data: "Half an answer".to_string(),
        },
        AgentEvent::Error {
            source: AgentErrorSource::Run,
            message: "model unreachable".to_string(),
        },
    ] {
        event_tx.send(event).await.unwrap();
    }

    let (mut out, mut err) = (Vec::new(), Vec::new());
    let result = run_one_shot_to(
        &op_tx,
        &mut event_rx,
        String::new(),
        "hello".to_string(),
        &mut out,
        &mut err,
    )
    .await;
    assert!(result.is_err());
    assert_eq!(String::from_utf8(out).unwrap(), "Half an answer\n");
}

#[tokio::test]
async fn one_shot_reports_event_channel_closure() {
    let (op_tx, mut op_rx) = mpsc::channel(4);
    let (event_tx, mut event_rx) = mpsc::channel(1);
    drop(event_tx);

    let error = run_one_shot(&op_tx, &mut event_rx, String::new(), "hello".to_string())
        .await
        .expect_err("channel closure before Done must make one-shot fail");
    // No answer was held, so the error says nothing of one.
    assert_eq!(
        error.to_string(),
        format!(
            "{} before completing the one-shot prompt",
            TurnProblem::AgentGone.title()
        )
    );
    assert!(matches!(op_rx.recv().await, Some(AgentOp::Chat { .. })));
    assert!(matches!(op_rx.recv().await, Some(AgentOp::Shutdown)));
}

/// The agent gone before the turn ends: the error is the run's, and says the
/// text that came before was not printed; neither stream carries a byte. That
/// text was never judged, so it is dropped (`Transcript::abandon`), where an
/// `Error` event prints it (`one_shot_keeps_the_text_before_an_error`).
#[tokio::test]
async fn one_shot_writes_these_bytes_when_the_agent_is_gone() {
    let (op_tx, mut op_rx) = mpsc::channel(4);
    let (event_tx, mut event_rx) = mpsc::channel(4);
    event_tx
        .send(AgentEvent::TextDelta {
            data: "Half".to_string(),
        })
        .await
        .unwrap();
    drop(event_tx);
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let error = run_one_shot_to(
        &op_tx,
        &mut event_rx,
        "s".to_string(),
        "hello".to_string(),
        &mut out,
        &mut err,
    )
    .await
    .expect_err("the agent gone fails the run");
    assert_eq!(
        error.to_string(),
        "The agent stopped unexpectedly before completing the one-shot prompt; \
         the unfinished answer was not printed"
    );
    assert_eq!(String::from_utf8(out).unwrap(), "");
    assert_eq!(String::from_utf8(err).unwrap(), "");
    assert!(matches!(op_rx.recv().await, Some(AgentOp::Chat { .. })));
    assert!(matches!(op_rx.recv().await, Some(AgentOp::Shutdown)));
}
