use super::*;

#[tokio::test]
async fn approval_ids_do_not_repeat_and_stale_responses_do_not_route() {
    use model::ApprovalDecision;

    let engine = test_engine();
    let (event_tx, mut event_rx) = mpsc::channel::<EngineEvent>(16);

    let first_provider = engine.approval_channel(&event_tx);
    let first_task = tokio::spawn(async move {
        let args = serde_json::json!({"path": "old.txt"});
        first_provider.approve("write", &args, "call-test").await
    });
    let first_id = match event_rx.recv().await.expect("first approval event") {
        EngineEvent::ApprovalRequest { approval_id, .. } => approval_id,
        other => panic!("unexpected event: {other:?}"),
    };
    assert_eq!(
        engine
            .approval_pending
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .len(),
        1
    );

    engine.drain_pending_approvals();
    assert!(
        engine
            .approval_pending
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_empty(),
        "turn boundary must drop unanswered approvals"
    );
    engine.route_approval(first_id, true);
    assert!(
        matches!(
            first_task.await.expect("first approval task"),
            ApprovalDecision::Deny(_)
        ),
        "dropped approval oneshot must deny, not allow"
    );

    let second_provider = engine.approval_channel(&event_tx);
    let second_task = tokio::spawn(async move {
        let args = serde_json::json!({"path": "new.txt"});
        second_provider.approve("write", &args, "call-test").await
    });
    let second_id = match event_rx.recv().await.expect("second approval event") {
        EngineEvent::ApprovalRequest { approval_id, .. } => approval_id,
        other => panic!("unexpected event: {other:?}"),
    };
    assert!(
        second_id > first_id,
        "approval ids must be engine-lifetime monotonic"
    );

    engine.route_approval(first_id, true);
    assert!(
        engine
            .approval_pending
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .contains_key(&second_id),
        "late response for old id must not resolve the new approval"
    );
    engine.route_approval(second_id, false);
    assert!(
        matches!(
            second_task.await.expect("second approval task"),
            ApprovalDecision::Deny(_)
        ),
        "new approval should resolve only from its own id"
    );
}

// The golden rule: a capability toggle during a turn must NOT swap the
// tool set mid-run. RefreshConfig is therefore DEFERRED while busy (it
// lands at the next idle boundary → the upcoming turn), never applied now.
#[tokio::test]
async fn refresh_config_is_deferred_while_busy() {
    let mut engine = test_engine();
    assert_eq!(engine.deferred.len(), 0);
    let disp = engine
        .handle_busy_op(
            EngineOp::RefreshConfig {
                session_id: String::new(),
                cfg: config::Config::default(),
            },
            "busy",
        )
        .await;
    assert!(matches!(disp, BusyDisposition::Handled));
    assert_eq!(engine.deferred.len(), 1, "RefreshConfig must be deferred");
    assert!(matches!(
        engine.deferred.front(),
        Some(EngineOp::RefreshConfig { .. })
    ));
}

// A concurrent user turn submitted while busy must be DEFERRED, not dropped;
// dropping it silently loses the TUI message or wedges the ACP prompt waiting
// for events from a turn that never started.
#[tokio::test]
async fn chat_is_deferred_while_busy() {
    let mut engine = test_engine();
    assert_eq!(engine.deferred.len(), 0);
    let disp = engine
        .handle_busy_op(
            EngineOp::Chat {
                session_id: String::new(),
                text: "next turn".to_string(),
                images: Vec::new(),
            },
            "busy",
        )
        .await;
    assert!(matches!(disp, BusyDisposition::Handled));
    assert_eq!(
        engine.deferred.len(),
        1,
        "Chat must be deferred, not dropped"
    );
    assert!(matches!(
        engine.deferred.front(),
        Some(EngineOp::Chat { .. })
    ));
}

#[tokio::test]
async fn status_snapshot_is_served_inline_while_busy() {
    let mut engine = test_engine();
    let (reply, response) = tokio::sync::oneshot::channel();

    let disposition = engine
        .handle_busy_op(EngineOp::StatusSnapshot { reply }, "busy")
        .await;
    let report = response.await.expect("status reply stays live");

    assert!(matches!(disposition, BusyDisposition::Handled));
    assert!(engine.deferred.is_empty());
    assert!(report
        .model
        .iter()
        .any(|row| row.field == "id" && row.value == "openai:test-model"));
}

#[tokio::test]
async fn new_session_is_a_reset_barrier_ahead_of_conversation_work() {
    let mut engine = test_engine();
    let (load_tx, mut load_rx) = tokio::sync::oneshot::channel();
    let _ = engine
        .handle_busy_op(
            EngineOp::Chat {
                session_id: String::new(),
                text: "must not run".to_string(),
                images: Vec::new(),
            },
            "busy",
        )
        .await;
    let _ = engine
        .handle_busy_op(
            EngineOp::LoadSession {
                session_id: "old-session".to_string(),
                reply: load_tx,
            },
            "busy",
        )
        .await;
    let _ = engine
        .handle_busy_op(
            EngineOp::RefreshConfig {
                session_id: String::new(),
                cfg: config::Config::default(),
            },
            "busy",
        )
        .await;

    let disposition = engine.handle_busy_op(EngineOp::NewSession, "busy").await;

    assert!(matches!(disposition, BusyDisposition::CancelWork));
    assert!(matches!(
        engine.deferred.front(),
        Some(EngineOp::NewSession)
    ));
    assert!(engine.deferred.iter().all(|pending| !matches!(
        pending,
        EngineOp::Chat { .. } | EngineOp::LoadSession { .. }
    )));
    assert!(engine
        .deferred
        .iter()
        .any(|pending| matches!(pending, EngineOp::RefreshConfig { .. })));
    assert!(matches!(
        load_rx.try_recv(),
        Err(tokio::sync::oneshot::error::TryRecvError::Closed)
    ));
}

// Reply-bearing settings rebuilds are deferred while busy so a selection made
// during an active turn is not rejected or lost.
#[tokio::test]
async fn reload_config_is_deferred_while_busy() {
    let mut engine = test_engine();
    let (tx, mut rx) = tokio::sync::oneshot::channel();
    let disp = engine
        .handle_busy_op(
            EngineOp::ReloadConfig {
                session_id: String::new(),
                cfg: config::Config::default(),
                reply: tx,
            },
            "busy",
        )
        .await;
    assert!(matches!(disp, BusyDisposition::Handled));
    assert_eq!(engine.deferred.len(), 1, "ReloadConfig must be deferred");
    assert!(matches!(
        engine.deferred.front(),
        Some(EngineOp::ReloadConfig { .. })
    ));
    assert!(
        matches!(
            rx.try_recv(),
            Err(tokio::sync::oneshot::error::TryRecvError::Empty)
        ),
        "reply stays open until the deferred rebuild runs"
    );
}

#[tokio::test]
async fn set_model_is_deferred_while_busy() {
    let mut engine = test_engine();
    let (tx, mut rx) = tokio::sync::oneshot::channel();
    let disp = engine
        .handle_busy_op(
            EngineOp::SetModel {
                session_id: String::new(),
                model: "openai:test".parse().unwrap(),
                cfg: Some(config::Config::default()),
                reply: tx,
            },
            "busy",
        )
        .await;

    assert!(matches!(disp, BusyDisposition::Handled));
    assert!(matches!(
        engine.deferred.front(),
        Some(EngineOp::SetModel { model, .. }) if model.to_string() == "openai:test"
    ));
    assert!(matches!(
        rx.try_recv(),
        Err(tokio::sync::oneshot::error::TryRecvError::Empty)
    ));
}

#[tokio::test]
async fn conversation_mutations_keep_their_replies_until_idle() {
    let mut engine = test_engine();
    let (load_tx, mut load_rx) = tokio::sync::oneshot::channel();
    let (compact_tx, mut compact_rx) = tokio::sync::oneshot::channel();
    let (slash_tx, mut slash_rx) = tokio::sync::oneshot::channel();

    for op in [
        EngineOp::LoadSession {
            session_id: "saved".to_string(),
            reply: load_tx,
        },
        EngineOp::Compact {
            session_id: String::new(),
            reply: compact_tx,
        },
        EngineOp::Slash {
            session_id: String::new(),
            verb: "skills".to_string(),
            arg: "reload".to_string(),
            reply: slash_tx,
        },
    ] {
        assert!(matches!(
            engine.handle_busy_op(op, "busy").await,
            BusyDisposition::Handled
        ));
    }

    assert_eq!(engine.deferred.len(), 3);
    assert!(matches!(
        load_rx.try_recv(),
        Err(tokio::sync::oneshot::error::TryRecvError::Empty)
    ));
    assert!(matches!(
        compact_rx.try_recv(),
        Err(tokio::sync::oneshot::error::TryRecvError::Empty)
    ));
    assert!(matches!(
        slash_rx.try_recv(),
        Err(tokio::sync::oneshot::error::TryRecvError::Empty)
    ));
}
