use capabilities_core::RecoverPoisonedLock;

use super::*;
use crate::op_loop::approval::approval_channel;

/// An event sender whose receiver is gone: for ops that emit nothing the
/// test looks at.
fn discard_events() -> mpsc::Sender<AgentEvent> {
    mpsc::channel(1).0
}

/// A live-setting change mid-turn is applied at once, never deferred to the
/// idle boundary like `Slash` or `SetModel`: it writes the session's state,
/// which the running turn shares, confirms it, and touches no other session.
#[tokio::test]
async fn set_session_setting_is_applied_at_once_while_busy() {
    let mut agent = test_agent_with_capability(Arc::new(
        capability_permission::PermissionCapability::default(),
    ));
    let (event_tx, mut event_rx) = mpsc::channel(4);
    let running_turn = agent.bundle.session_context("s-1");
    let (reply, answer) = tokio::sync::oneshot::channel();

    let disposition = agent
        .serve_busy_op(
            AgentOp::SetSessionSetting {
                session_id: "s-1".to_string(),
                name: "mode".to_string(),
                value: "BYPASS".to_string(),
                reply,
            },
            &event_tx,
        )
        .await;

    assert!(matches!(disposition, ControlFlow::Continue(())));
    assert!(agent.deferred.ops.is_empty(), "never deferred");
    assert_eq!(
        answer.await.unwrap().map_err(|error| error.to_string()),
        Ok("bypass".to_string())
    );
    assert!(matches!(
        event_rx.try_recv(),
        Ok(AgentEvent::SessionSettingChanged { session_id, name, value, .. })
            if session_id == "s-1" && name == "mode" && value == "bypass"
    ));
    assert_eq!(
        running_turn.session.state.live_setting("mode").as_deref(),
        Some("bypass"),
        "the running turn's context sees the change"
    );
    assert_eq!(agent.bundle.session_setting("s-1", "mode"), Some("bypass"));
    assert_eq!(agent.bundle.session_setting("s-2", "mode"), Some("manual"));
}

/// An unknown name or value is rejected with a reason, and nothing changes.
#[tokio::test]
async fn set_session_setting_rejects_an_unknown_name_or_value() {
    let mut agent = test_agent_with_capability(Arc::new(
        capability_permission::PermissionCapability::default(),
    ));
    let (event_tx, mut event_rx) = mpsc::channel(4);
    for (name, value, reason) in [
        (
            "colour",
            "red",
            "unknown setting `colour`; known settings: profile, mode",
        ),
        (
            "mode",
            "yolo",
            "`yolo` is not a value of `mode`; use one of: manual, auto, bypass",
        ),
    ] {
        let (reply, answer) = tokio::sync::oneshot::channel();
        let _ = agent
            .serve_busy_op(
                AgentOp::SetSessionSetting {
                    session_id: "s-1".to_string(),
                    name: name.to_string(),
                    value: value.to_string(),
                    reply,
                },
                &event_tx,
            )
            .await;
        assert_eq!(
            answer.await.unwrap().map_err(|error| error.to_string()),
            Err(reason.to_string())
        );
    }
    assert!(event_rx.try_recv().is_err(), "a rejection confirms nothing");
    assert_eq!(agent.bundle.session_setting("s-1", "mode"), Some("manual"));
}

#[tokio::test]
async fn approval_ids_do_not_repeat_and_stale_responses_do_not_route() {
    use model::ApprovalDecision;

    let agent = test_agent();
    let (event_tx, mut event_rx) = mpsc::channel::<AgentEvent>(16);

    let (first_provider, _) = approval_channel(&agent, &event_tx);
    let first_task = tokio::spawn(async move {
        let args = serde_json::json!({"path": "old.txt"});
        first_provider
            .approve("write", &args, "call-test", &[])
            .await
    });
    let first_id = match event_rx.recv().await.expect("first approval event") {
        AgentEvent::ApprovalRequest { approval_id, .. } => approval_id,
        other => panic!("unexpected event: {other:?}"),
    };
    assert_eq!(agent.approvals.pending.lock().recover_poisoned().len(), 1);

    agent.drain_pending_approvals();
    assert!(
        agent.approvals.pending.lock().recover_poisoned().is_empty(),
        "turn boundary must drop unanswered approvals"
    );
    agent.route_approval(first_id, ApprovalAnswer::AllowOnce);
    assert!(
        matches!(
            first_task.await.expect("first approval task"),
            ApprovalDecision::Deny(_)
        ),
        "dropped approval oneshot must deny, not allow"
    );

    let (second_provider, _) = approval_channel(&agent, &event_tx);
    let second_task = tokio::spawn(async move {
        let args = serde_json::json!({"path": "new.txt"});
        second_provider
            .approve("write", &args, "call-test", &[])
            .await
    });
    let second_id = match event_rx.recv().await.expect("second approval event") {
        AgentEvent::ApprovalRequest { approval_id, .. } => approval_id,
        other => panic!("unexpected event: {other:?}"),
    };
    assert!(
        second_id > first_id,
        "approval ids must be agent-lifetime monotonic"
    );

    agent.route_approval(first_id, ApprovalAnswer::AllowOnce);
    assert!(
        agent
            .approvals
            .pending
            .lock()
            .recover_poisoned()
            .contains_key(&second_id),
        "late response for old id must not resolve the new approval"
    );
    agent.route_approval(second_id, ApprovalAnswer::Deny);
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
    assert_eq!(agent.deferred.ops.len(), 0);
    let disp = agent
        .serve_busy_op(
            AgentOp::RefreshConfig {
                session_id: String::new(),
                cfg: config::Config::default(),
            },
            &discard_events(),
        )
        .await;
    assert!(matches!(disp, ControlFlow::Continue(())));
    assert_eq!(
        agent.deferred.ops.len(),
        1,
        "RefreshConfig must be deferred"
    );
    assert!(matches!(
        agent.deferred.ops.front(),
        Some(AgentOp::RefreshConfig { .. })
    ));
}

// A concurrent user turn submitted while busy must be DEFERRED, not dropped;
// dropping it silently loses the TUI message or wedges the ACP prompt waiting
// for events from a turn that never started.
#[tokio::test]
async fn chat_is_deferred_while_busy() {
    let mut agent = test_agent();
    assert_eq!(agent.deferred.ops.len(), 0);
    let disp = agent
        .serve_busy_op(
            AgentOp::Chat {
                session_id: String::new(),
                text: "next turn".to_string(),
                images: Vec::new(),
            },
            &discard_events(),
        )
        .await;
    assert!(matches!(disp, ControlFlow::Continue(())));
    assert_eq!(
        agent.deferred.ops.len(),
        1,
        "Chat must be deferred, not dropped"
    );
    assert!(matches!(
        agent.deferred.ops.front(),
        Some(AgentOp::Chat { .. })
    ));
}

#[tokio::test]
async fn status_snapshot_is_served_inline_while_busy() {
    let mut agent = test_agent();
    let (reply, response) = tokio::sync::oneshot::channel();

    let disposition = agent
        .serve_busy_op(
            AgentOp::StatusSnapshot {
                session_id: String::new(),
                reply,
            },
            &discard_events(),
        )
        .await;
    let report = response.await.expect("status reply stays live");

    assert!(matches!(disposition, ControlFlow::Continue(())));
    assert!(agent.deferred.ops.is_empty());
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
        .serve_busy_op(
            AgentOp::Chat {
                session_id: String::new(),
                text: "must not run".to_string(),
                images: Vec::new(),
            },
            &discard_events(),
        )
        .await;
    let _ = agent
        .serve_busy_op(
            AgentOp::LoadSession {
                session_id: "old-session".to_string(),
                reply: load_tx,
            },
            &discard_events(),
        )
        .await;
    let _ = agent
        .serve_busy_op(
            AgentOp::RefreshConfig {
                session_id: String::new(),
                cfg: config::Config::default(),
            },
            &discard_events(),
        )
        .await;

    let disposition = agent
        .serve_busy_op(AgentOp::NewSession, &discard_events())
        .await;

    assert!(matches!(
        disposition,
        ControlFlow::Break(Interrupted::Cancelled)
    ));
    assert!(matches!(
        agent.deferred.ops.front(),
        Some(AgentOp::NewSession)
    ));
    assert!(agent
        .deferred
        .ops
        .iter()
        .all(|pending| !matches!(pending, AgentOp::Chat { .. } | AgentOp::LoadSession { .. })));
    assert!(agent
        .deferred
        .ops
        .iter()
        .any(|pending| matches!(pending, AgentOp::RefreshConfig { .. })));
    assert!(matches!(
        load_rx.try_recv(),
        Err(tokio::sync::oneshot::error::TryRecvError::Closed)
    ));
}

/// A reset drops the conversation work held behind it, and answers the
/// held compaction and command that they did not run, in words, not with a
/// closed channel.
#[tokio::test]
async fn a_reset_answers_the_held_compact_and_command_it_drops() {
    let mut agent = test_agent();
    let (compact_tx, mut compact_rx) = tokio::sync::oneshot::channel();
    let (slash_tx, mut slash_rx) = tokio::sync::oneshot::channel();
    for op in [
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
            agent.serve_busy_op(op, &discard_events()).await,
            ControlFlow::Continue(())
        ));
    }

    let _ = agent
        .serve_busy_op(AgentOp::NewSession, &discard_events())
        .await;

    assert_eq!(
        compact_rx
            .try_recv()
            .map(|answer| answer.map_err(|error| error.to_string())),
        Ok(Err("compaction cancelled".to_string()))
    );
    assert_eq!(
        slash_rx
            .try_recv()
            .map(|answer| answer.map(|_| ()).map_err(|error| error.to_string())),
        Ok(Err(
            "/skills did not run: a new conversation started.".to_string()
        ))
    );
    assert!(matches!(
        agent.deferred.ops.front(),
        Some(AgentOp::NewSession)
    ));
    assert_eq!(agent.deferred.ops.len(), 1);
}

// Reply-bearing settings rebuilds are deferred while busy so a selection made
// during an active turn is not rejected or lost.
#[tokio::test]
async fn reload_config_is_deferred_while_busy() {
    let mut agent = test_agent();
    let (tx, mut rx) = tokio::sync::oneshot::channel();
    let disp = agent
        .serve_busy_op(
            AgentOp::ReloadConfig {
                session_id: String::new(),
                cfg: config::Config::default(),
                renames: Vec::new(),
                reply: tx,
            },
            &discard_events(),
        )
        .await;
    assert!(matches!(disp, ControlFlow::Continue(())));
    assert_eq!(agent.deferred.ops.len(), 1, "ReloadConfig must be deferred");
    assert!(matches!(
        agent.deferred.ops.front(),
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
        .serve_busy_op(
            AgentOp::SetModel {
                session_id: String::new(),
                model: "openai:test".parse().unwrap(),
                cfg: Some(config::Config::default()),
                reply: tx,
            },
            &discard_events(),
        )
        .await;

    assert!(matches!(disp, ControlFlow::Continue(())));
    assert!(matches!(
        agent.deferred.ops.front(),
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
    let (reset_tx, mut reset_rx) = tokio::sync::oneshot::channel();
    let (compact_tx, mut compact_rx) = tokio::sync::oneshot::channel();
    let (slash_tx, mut slash_rx) = tokio::sync::oneshot::channel();

    for op in [
        AgentOp::LoadSession {
            session_id: "saved".to_string(),
            reply: load_tx,
        },
        AgentOp::ResetSession {
            session_id: "unsaved".to_string(),
            reply: reset_tx,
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
            agent.serve_busy_op(op, &discard_events()).await,
            ControlFlow::Continue(())
        ));
    }

    assert_eq!(agent.deferred.ops.len(), 4);
    assert!(matches!(
        load_rx.try_recv(),
        Err(tokio::sync::oneshot::error::TryRecvError::Empty)
    ));
    assert!(matches!(
        reset_rx.try_recv(),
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
