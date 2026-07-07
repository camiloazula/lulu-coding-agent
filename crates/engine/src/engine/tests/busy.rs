use super::*;

#[tokio::test]
async fn approval_ids_do_not_repeat_and_stale_responses_do_not_route() {
    use model::ApprovalDecision;

    let engine = test_engine();
    let (event_tx, mut event_rx) = mpsc::channel::<EngineEvent>(16);

    let first_provider = engine.approval_channel(&event_tx);
    let first_task = tokio::spawn(async move {
        let args = serde_json::json!({"path": "old.txt"});
        first_provider.approve("write", &args).await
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
        second_provider.approve("write", &args).await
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

// Contrast: the reply-bearing ReloadConfig is REFUSED while busy (so its
// awaiter can't hang on a deferred reply) — it is not added to `deferred`,
// and the caller receives a busy error.
#[tokio::test]
async fn reload_config_is_refused_while_busy() {
    let mut engine = test_engine();
    let (tx, mut rx) = tokio::sync::oneshot::channel();
    let disp = engine
        .handle_busy_op(
            EngineOp::ReloadConfig {
                cfg: config::Config::default(),
                reply: tx,
            },
            "busy",
        )
        .await;
    assert!(matches!(disp, BusyDisposition::Handled));
    assert_eq!(
        engine.deferred.len(),
        0,
        "ReloadConfig must not be deferred"
    );
    assert!(
        matches!(rx.try_recv(), Ok(Err(_))),
        "caller should get a busy error, not a hung channel"
    );
}
