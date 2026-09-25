use super::*;

#[tokio::test]
async fn approval_ids_do_not_repeat_and_stale_responses_do_not_route() {
    use model::ApprovalDecision;

    let agent = test_agent();
    let (event_tx, mut event_rx) = mpsc::channel::<AgentEvent>(16);

    let first_provider = agent.approval_channel(&event_tx);
    let first_task = tokio::spawn(async move {
        let args = serde_json::json!({"path": "old.txt"});
        first_provider.approve("write", &args, "call-test").await
    });
    let first_id = match event_rx.recv().await.expect("first approval event") {
        AgentEvent::ApprovalRequest { approval_id, .. } => approval_id,
        other => panic!("unexpected event: {other:?}"),
    };
    assert_eq!(
        agent
            .approval_pending
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .len(),
        1
    );

    agent.drain_pending_approvals();
    assert!(
        agent
            .approval_pending
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_empty(),
        "turn boundary must drop unanswered approvals"
    );
    agent.route_approval(first_id, true);
    assert!(
        matches!(
            first_task.await.expect("first approval task"),
            ApprovalDecision::Deny(_)
        ),
        "dropped approval oneshot must deny, not allow"
    );

    let second_provider = agent.approval_channel(&event_tx);
    let second_task = tokio::spawn(async move {
        let args = serde_json::json!({"path": "new.txt"});
        second_provider.approve("write", &args, "call-test").await
    });
    let second_id = match event_rx.recv().await.expect("second approval event") {
        AgentEvent::ApprovalRequest { approval_id, .. } => approval_id,
        other => panic!("unexpected event: {other:?}"),
    };
    assert!(
        second_id > first_id,
        "approval ids must be agent-lifetime monotonic"
    );

    agent.route_approval(first_id, true);
    assert!(
        agent
            .approval_pending
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .contains_key(&second_id),
        "late response for old id must not resolve the new approval"
    );
    agent.route_approval(second_id, false);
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
    let mut agent = test_agent();
    assert_eq!(agent.deferred.len(), 0);
    let disp = agent
        .handle_busy_op(
            AgentOp::RefreshConfig {
                session_id: String::new(),
                cfg: config::Config::default(),
            },
            "busy",
        )
        .await;
    assert!(matches!(disp, BusyDisposition::Handled));
    assert_eq!(agent.deferred.len(), 1, "RefreshConfig must be deferred");
    assert!(matches!(
        agent.deferred.front(),
        Some(AgentOp::RefreshConfig { .. })
    ));
}

// A concurrent user turn submitted while busy must be DEFERRED, not dropped;
// dropping it silently loses the TUI message or wedges the ACP prompt waiting
// for events from a turn that never started.
#[tokio::test]
async fn chat_is_deferred_while_busy() {
    let mut agent = test_agent();
    assert_eq!(agent.deferred.len(), 0);
    let disp = agent
        .handle_busy_op(
            AgentOp::Chat {
                session_id: String::new(),
                text: "next turn".to_string(),
                images: Vec::new(),
            },
            "busy",
        )
        .await;
    assert!(matches!(disp, BusyDisposition::Handled));
    assert_eq!(
        agent.deferred.len(),
        1,
        "Chat must be deferred, not dropped"
    );
    assert!(matches!(agent.deferred.front(), Some(AgentOp::Chat { .. })));
}

#[tokio::test]
async fn status_snapshot_is_served_inline_while_busy() {
    let mut agent = test_agent();
    let (reply, response) = tokio::sync::oneshot::channel();

    let disposition = agent
        .handle_busy_op(AgentOp::StatusSnapshot { reply }, "busy")
        .await;
    let report = response.await.expect("status reply stays live");

    assert!(matches!(disposition, BusyDisposition::Handled));
    assert!(agent.deferred.is_empty());
    assert!(report
        .model
        .iter()
        .any(|row| row.field == "id" && row.value == "openai:test-model"));
}

#[tokio::test]
async fn new_session_is_a_reset_barrier_ahead_of_conversation_work() {
    let mut agent = test_agent();
    let (load_tx, mut load_rx) = tokio::sync::oneshot::channel();
    let _ = agent
        .handle_busy_op(
            AgentOp::Chat {
                session_id: String::new(),
                text: "must not run".to_string(),
                images: Vec::new(),
            },
            "busy",
        )
        .await;
    let _ = agent
        .handle_busy_op(
            AgentOp::LoadSession {
                session_id: "old-session".to_string(),
                reply: load_tx,
            },
            "busy",
        )
        .await;
    let _ = agent
        .handle_busy_op(
            AgentOp::RefreshConfig {
                session_id: String::new(),
                cfg: config::Config::default(),
            },
            "busy",
        )
        .await;

    let disposition = agent.handle_busy_op(AgentOp::NewSession, "busy").await;

    assert!(matches!(disposition, BusyDisposition::CancelWork));
    assert!(matches!(agent.deferred.front(), Some(AgentOp::NewSession)));
    assert!(agent
        .deferred
        .iter()
        .all(|pending| !matches!(pending, AgentOp::Chat { .. } | AgentOp::LoadSession { .. })));
    assert!(agent
        .deferred
        .iter()
        .any(|pending| matches!(pending, AgentOp::RefreshConfig { .. })));
    assert!(matches!(
        load_rx.try_recv(),
        Err(tokio::sync::oneshot::error::TryRecvError::Closed)
    ));
}

// Reply-bearing settings rebuilds are deferred while busy so a selection made
// during an active turn is not rejected or lost.
#[tokio::test]
async fn reload_config_is_deferred_while_busy() {
    let mut agent = test_agent();
    let (tx, mut rx) = tokio::sync::oneshot::channel();
    let disp = agent
        .handle_busy_op(
            AgentOp::ReloadConfig {
                session_id: String::new(),
                cfg: config::Config::default(),
                reply: tx,
            },
            "busy",
        )
        .await;
    assert!(matches!(disp, BusyDisposition::Handled));
    assert_eq!(agent.deferred.len(), 1, "ReloadConfig must be deferred");
    assert!(matches!(
        agent.deferred.front(),
        Some(AgentOp::ReloadConfig { .. })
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
    let mut agent = test_agent();
    let (tx, mut rx) = tokio::sync::oneshot::channel();
    let disp = agent
        .handle_busy_op(
            AgentOp::SetModel {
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
        agent.deferred.front(),
        Some(AgentOp::SetModel { model, .. }) if model.to_string() == "openai:test"
    ));
    assert!(matches!(
        rx.try_recv(),
        Err(tokio::sync::oneshot::error::TryRecvError::Empty)
    ));
}

#[tokio::test]
async fn conversation_mutations_keep_their_replies_until_idle() {
    let mut agent = test_agent();
    let (load_tx, mut load_rx) = tokio::sync::oneshot::channel();
    let (compact_tx, mut compact_rx) = tokio::sync::oneshot::channel();
    let (slash_tx, mut slash_rx) = tokio::sync::oneshot::channel();

    for op in [
        AgentOp::LoadSession {
            session_id: "saved".to_string(),
            reply: load_tx,
        },
        AgentOp::Compact {
            session_id: String::new(),
            reply: compact_tx,
        },
        AgentOp::Slash {
            session_id: String::new(),
            verb: "skills".to_string(),
            arg: "reload".to_string(),
            reply: slash_tx,
        },
    ] {
        assert!(matches!(
            agent.handle_busy_op(op, "busy").await,
            BusyDisposition::Handled
        ));
    }

    assert_eq!(agent.deferred.len(), 3);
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
