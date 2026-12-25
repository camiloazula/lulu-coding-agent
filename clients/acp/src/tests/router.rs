//! The event router: state updates, a cancel, and a permission request's wait.

use crate::turn::{TurnRelay, Wire};

use super::*;

struct PendingPermission {
    dropped: Arc<AtomicBool>,
}

impl std::future::Future for PendingPermission {
    type Output = Result<ApprovalAnswer>;

    fn poll(
        self: std::pin::Pin<&mut Self>,
        _cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Self::Output> {
        std::task::Poll::Pending
    }
}

impl Drop for PendingPermission {
    fn drop(&mut self) {
        self.dropped.store(true, Ordering::SeqCst);
    }
}

#[tokio::test]
async fn event_router_drains_state_updates_and_refreshes_commands() {
    let (op_tx, _op_rx) = mpsc::channel(1);
    let (event_tx, event_rx) = mpsc::channel(8);
    let state = AcpState::new(StateSeed {
        op_tx,
        event_rx,
        model: None,
        cfg: Arc::new(Config::default()),
        global_config: GlobalConfig::new(Arc::new(Config::default()), scratch_config()),
        memory: test_memory(),
        registry: Arc::new(agent::Registry::new()),
    });

    // More state events than the source channel can hold proves the pump
    // runs independently of a model chat consumer.
    for used_tokens in 0..32 {
        event_tx
            .send(AgentEvent::ContextUsage {
                used_tokens,
                window_tokens: 100,
                split: agent::ContextSplit::default(),
            })
            .await
            .unwrap();
    }
    event_tx
        .send(AgentEvent::SlashCommandsUpdated {
            commands: vec![SlashCommandSpec::new("fresh-skill", "Fresh skill")],
        })
        .await
        .unwrap();
    // A mode change the agent confirmed mid-turn is state, not turn output:
    // it updates that session's mode and never reaches the prompt stream.
    event_tx
        .send(AgentEvent::SessionSettingChanged {
            session_id: "thread-a".to_string(),
            name: "mode".to_string(),
            value: "bypass".to_string(),
            was: None,
        })
        .await
        .unwrap();
    // A thread that ran before a new default keeps what it ran at: state too.
    event_tx
        .send(AgentEvent::SessionSettingKept {
            session_id: "thread-c".to_string(),
            name: "mode".to_string(),
            value: "manual".to_string(),
            provider: None,
        })
        .await
        .unwrap();
    event_tx
        .send(AgentEvent::TextDelta {
            data: "turn marker".to_string(),
        })
        .await
        .unwrap();

    let event = tokio::time::timeout(Duration::from_secs(30), async {
        state.queue.turn.lock().await.recv().await
    })
    .await
    .expect("turn event should not be blocked behind state updates")
    .expect("turn router should stay open");
    assert!(matches!(
        event,
        AgentEvent::TextDelta { ref data } if data == "turn marker"
    ));
    assert_eq!(state.session_mode("thread-a"), Mode::Bypass);
    assert_eq!(state.session_mode("thread-b"), Mode::Auto);
    assert_eq!(state.session_mode("thread-c"), Mode::Manual);
    assert_eq!(
        state.commands.parse("/fresh-skill details"),
        Some(("fresh-skill".to_string(), "details".to_string()))
    );
}

#[tokio::test]
async fn agent_cancel_interrupts_and_drops_an_outstanding_permission_request() {
    let (event_tx, mut event_rx) = mpsc::channel(1);
    event_tx
        .send(AgentEvent::Error {
            source: AgentErrorSource::Cancel,
            message: "cancelled".to_string(),
        })
        .await
        .unwrap();
    let dropped = Arc::new(AtomicBool::new(false));

    let resolution = wait_for_permission_or_terminal(
        PendingPermission {
            dropped: Arc::clone(&dropped),
        },
        &mut event_rx,
        &mut std::collections::VecDeque::new(),
    )
    .await;

    assert!(matches!(
        resolution,
        PermissionResolution::Terminal(AgentEvent::Error {
            source: AgentErrorSource::Cancel,
            ..
        })
    ));
    assert!(
        dropped.load(Ordering::SeqCst),
        "dropping the ACP request future auto-cancels the client permission dialog"
    );
}

/// An event that arrives while the permission request is open (a hook's
/// word) is kept for after the answer, in order, never dropped.
#[tokio::test]
async fn events_during_a_permission_request_are_held_for_after_it() {
    let (event_tx, mut event_rx) = mpsc::channel(4);
    for data in ["one", "two"] {
        event_tx
            .send(AgentEvent::ThinkingDelta {
                data: data.to_string(),
            })
            .await
            .unwrap();
    }
    let answer = async {
        tokio::time::sleep(Duration::from_millis(50)).await;
        Ok(ApprovalAnswer::AllowOnce)
    };
    let mut held = std::collections::VecDeque::new();

    let resolution = wait_for_permission_or_terminal(answer, &mut event_rx, &mut held).await;

    assert!(matches!(
        resolution,
        PermissionResolution::Client(Ok(ApprovalAnswer::AllowOnce))
    ));
    let held: Vec<_> = held
        .into_iter()
        .map(|(event, _)| match event {
            AgentEvent::ThinkingDelta { data } => data,
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(held, ["one", "two"]);
}

#[tokio::test]
async fn permission_failure_cancels_the_agent_and_drains_its_terminal_event() {
    let (op_tx, mut op_rx) = mpsc::channel(1);
    let (event_tx, event_rx) = mpsc::channel(1);
    let state = AcpState::new(StateSeed {
        op_tx,
        event_rx,
        model: None,
        cfg: Arc::new(Config::default()),
        global_config: GlobalConfig::new(Arc::new(Config::default()), scratch_config()),
        memory: test_memory(),
        registry: Arc::new(agent::Registry::new()),
    });
    let drain_state = Arc::clone(&state);
    let drain = tokio::spawn(async move {
        let mut rx = drain_state.queue.turn.lock().await;
        drain_state.cancel_and_drain_turn(&mut rx).await
    });

    assert!(matches!(
        tokio::time::timeout(Duration::from_secs(30), op_rx.recv())
            .await
            .expect("cancel op should not hang"),
        Some(AgentOp::Cancel)
    ));
    // The agent ends every turn with `TurnIdle`, an error's too.
    event_tx
        .send(AgentEvent::Error {
            source: AgentErrorSource::Cancel,
            message: "cancelled".to_string(),
        })
        .await
        .unwrap();
    event_tx.send(AgentEvent::TurnIdle).await.unwrap();

    let terminal = tokio::time::timeout(Duration::from_secs(30), drain)
        .await
        .expect("terminal drain should not hang")
        .expect("drain task should not panic");
    assert!(matches!(
        terminal,
        Some(AgentEvent::Error {
            source: AgentErrorSource::Cancel,
            ..
        })
    ));
    // The turn's `TurnIdle` was read too: none is left for the next prompt.
    assert!(state.queue.turn.lock().await.try_recv().is_err());
}

#[tokio::test]
async fn live_notification_failure_cancels_and_drains_through_turn_idle() {
    // Build a real SDK connection, then close its peer and drive one send
    // through the connection actor. Subsequent session notifications fail
    // synchronously, matching an editor disconnect during a live stream.
    let (transport, peer) = agent_client_protocol::Channel::duplex();
    let (connection_tx, connection_rx) = oneshot::channel();
    let connection = tokio::spawn(async move {
        Agent
            .builder()
            .connect_with(transport, async move |cx| {
                let _ = connection_tx.send(cx.clone());
                std::future::pending::<Result<()>>().await
            })
            .await
    });
    let cx = tokio::time::timeout(Duration::from_secs(30), connection_rx)
        .await
        .expect("connection should start")
        .expect("connection should be published");
    drop(peer);
    let _ = cx.send_notification(SessionNotification::new(
        SessionId::from("disconnect-probe"),
        SessionUpdate::AgentMessageChunk(text_chunk("probe")),
    ));
    let connection_result = tokio::time::timeout(Duration::from_secs(30), connection)
        .await
        .expect("closed connection should settle")
        .expect("connection task should not panic");
    assert!(connection_result.is_err());

    let (op_tx, mut op_rx) = mpsc::channel(1);
    let (event_tx, event_rx) = mpsc::channel(4);
    let state = AcpState::new(StateSeed {
        op_tx,
        event_rx,
        model: None,
        cfg: Arc::new(Config::default()),
        global_config: GlobalConfig::new(Arc::new(Config::default()), scratch_config()),
        memory: test_memory(),
        registry: Arc::new(agent::Registry::new()),
    });
    let failed_state = Arc::clone(&state);
    let failed = tokio::spawn(async move {
        let session_id = SessionId::from("lulu-test");
        let mut relay = TurnRelay {
            state: &failed_state,
            cx: &cx,
            session_id: &session_id,
            rx: failed_state.queue.turn.lock().await,
            wire: Wire::new(std::time::Instant::now()),
            cwd: None,
            held: std::collections::VecDeque::new(),
            output_done: false,
            stop: StopReason::EndTurn,
        };
        relay
            .chunk_or_cancel_turn(SessionUpdate::AgentThoughtChunk(text_chunk(
                "still working",
            )))
            .await
    });

    assert!(matches!(
        tokio::time::timeout(Duration::from_secs(30), op_rx.recv())
            .await
            .expect("notification failure should send cancel"),
        Some(AgentOp::Cancel)
    ));
    // Done is output completion only. The failure path must continue
    // draining until the agent's true TurnIdle boundary.
    event_tx
        .send(AgentEvent::Done {
            input_tokens: 1,
            output_tokens: 1,
        })
        .await
        .unwrap();
    event_tx.send(AgentEvent::TurnIdle).await.unwrap();

    let failure = tokio::time::timeout(Duration::from_secs(30), failed)
        .await
        .expect("failure drain should not hang")
        .expect("failure task should not panic");
    assert!(failure.is_err());
    assert!(matches!(
        state.queue.turn.lock().await.try_recv(),
        Err(mpsc::error::TryRecvError::Empty)
    ));
}

#[test]
fn output_done_is_not_the_agent_idle_boundary() {
    let done = AgentEvent::Done {
        input_tokens: 1,
        output_tokens: 1,
    };
    assert!(is_turn_event(&done));
    assert!(!is_terminal_event(&done));
    assert!(is_turn_event(&AgentEvent::TurnIdle));
    assert!(is_terminal_event(&AgentEvent::TurnIdle));
}

#[test]
fn a_rejected_draft_notice_belongs_to_the_turn() {
    let rejected = AgentEvent::DraftRejected {
        capability: "grounding".to_string(),
        reason: "unsupported".to_string(),
        draft_solid_bytes: None,
    };
    assert!(
        is_turn_event(&rejected),
        "dropped events never reach the editor"
    );
    assert!(!is_terminal_event(&rejected), "the retry follows");
}
