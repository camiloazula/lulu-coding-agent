//! Every event has its place in the router, and a cancel stops what is in flight.

use super::*;

/// Every event variant goes through the router without a panic, and only
/// the turn's own reach the turn: the rest have no ACP wire equivalent.
#[tokio::test]
async fn every_event_variant_has_its_place_in_the_router() {
    let sample = one_of_each_event();
    let mut names: Vec<&str> = sample.iter().map(|(name, _)| *name).collect();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), sample.len(), "one of each");

    let (agent_tx, agent_rx) = mpsc::channel(sample.len());
    let (turn_tx, mut turn_rx) = mpsc::channel(sample.len());
    let mut forwarded = Vec::new();
    for (name, event) in sample {
        if is_turn_event(&event) {
            forwarded.push(name);
        }
        agent_tx.send(event).await.unwrap();
    }
    drop(agent_tx);
    route_agent_events(
        agent_rx,
        turn_tx,
        Arc::new(StdMutex::new(Vec::new())),
        Arc::new(StdMutex::new(None)),
        SessionSettings::default(),
        std::sync::Weak::new(),
    )
    .await;

    let mut reached = Vec::new();
    while let Ok(event) = turn_rx.try_recv() {
        reached.push(event);
    }
    assert_eq!(reached.len(), forwarded.len());
    assert_eq!(
        forwarded,
        [
            "TextDelta",
            "ThinkingDelta",
            "ToolStart",
            "ToolArgsRewritten",
            "ToolEnd",
            "DraftRejected",
            "TurnIncomplete",
            "RequestStart",
            "RequestEnd",
            "Done",
            "TurnIdle",
            "Error",
            "Compacted",
            "Compacting",
            "PromptCut",
            "ThinkingCut",
            "ThinkingRepeat",
            "RepeatCut",
            "Nudged",
            "Shed",
            "ApprovalRequest",
        ]
    );
}

/// `session/cancel` stops an `/aside` waiting on its side agent: the
/// answer is dropped (`None`), as the TUI's `esc` drops the card, and the
/// prompt ends at once instead of when the model answers.
#[tokio::test]
async fn a_cancel_stops_an_aside_in_flight() {
    // A provider that takes the request and never answers.
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .unwrap();
    let base_url = format!("http://{}/v1", listener.local_addr().unwrap());
    let held = tokio::spawn(async move {
        let mut sockets = Vec::new();
        while let Ok((socket, _)) = listener.accept().await {
            sockets.push(socket);
        }
    });
    let mut cfg = Config::default();
    let provider = cfg.providers.entry(ProviderName::openai()).or_default();
    provider.base_url = Some(base_url);
    provider
        .models
        .insert("alpha".to_string(), agent::config::ModelSettings::default());
    let (op_tx, mut op_rx) = mpsc::channel(4);
    let (_event_tx, event_rx) = mpsc::channel(1);
    let state = AcpState::new(StateSeed {
        op_tx,
        event_rx,
        model: Some("openai:alpha".parse().unwrap()),
        cfg: Arc::new(cfg.clone()),
        global_config: GlobalConfig::new(Arc::new(cfg), scratch_config()),
        memory: test_memory(),
        registry: Arc::new(agent::Registry::new()),
    });
    let thread = SessionId::new("thread-a");
    let running = state.queue.mark_running(&thread);
    let asking = Arc::clone(&state);
    let aside = tokio::spawn(async move { aside_command(&asking, &running, "", "why?").await });
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(!aside.is_finished(), "the provider never answers");

    state.cancel_prompt(&thread).await;
    let answer = tokio::time::timeout(Duration::from_secs(30), aside)
        .await
        .expect("the cancel stops the aside")
        .unwrap();
    assert_eq!(answer, None);
    assert!(matches!(op_rx.recv().await, Some(AgentOp::Cancel)));
    held.abort();
}

/// A cancel that lands after a run was started in the shell record but before
/// the run began waiting is not lost: the run ends at once, `Cancelled`, and a
/// command it would have run is never started.
#[tokio::test]
async fn a_cancel_before_a_run_waits_still_stops_it() {
    let folder = std::env::temp_dir().join(format!("lulu-acp-cancel-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let thread = SessionId::new("thread-a");
    let (state, running, mut op_rx) = state_running(&thread);
    let command = "touch started; sleep 100";
    let run = running
        .start_shell(command, folder.clone(), agent::shell::TIMEOUT)
        .expect("not cancelled yet");
    state.cancel_prompt(&thread).await;
    let (fields, stop) = tokio::time::timeout(
        Duration::from_secs(30),
        terminal::settle_local_shell(&running, command, &folder, run),
    )
    .await
    .expect("the cancel stops the run");
    assert_eq!(stop, StopReason::Cancelled);
    assert_eq!(fields.status, Some(ToolCallStatus::Failed));
    assert!(matches!(op_rx.recv().await, Some(AgentOp::Cancel)));
    let started = folder.join("started").exists();
    std::fs::remove_dir_all(&folder).unwrap();
    assert!(!started, "a run that was cancelled first never starts");
}

/// A cancel that finds the prompt running before its first step marks it, and
/// the step is not taken: no run starts, no watch is taken. A cancel for
/// another thread marks nothing, and the mark lasts as long as the prompt: the
/// next one is not cancelled.
#[tokio::test]
async fn a_cancel_before_the_first_step_keeps_it_from_starting() {
    let (thread, other) = (SessionId::new("thread-a"), SessionId::new("thread-b"));
    let (state, running, mut op_rx) = state_running(&thread);
    state.cancel_prompt(&other).await;
    assert!(running.begin_step(|_| ()).is_some(), "another thread's");
    state.cancel_prompt(&thread).await;
    assert!(matches!(op_rx.recv().await, Some(AgentOp::Cancel)));
    assert!(running.begin_step(|_| ()).is_none());
    let folder = std::env::temp_dir();
    assert!(running
        .start_shell("touch never", folder, agent::shell::TIMEOUT)
        .is_none());
    drop(running);
    let next = state.queue.mark_running(&thread);
    assert!(next.begin_step(|_| ()).is_some(), "a new prompt");
    assert!(op_rx.try_recv().is_err(), "only the one `Cancel`");
}

/// A cancel waits for room on the agent's queue outside the mutex, and a
/// prompt that ended while it waited is not marked: a prompt of the thread that
/// runs by then was sent after the cancel and is left alone.
#[tokio::test]
async fn a_cancel_waiting_for_room_misses_a_prompt_sent_after_it() {
    let thread = SessionId::new("thread-a");
    let (op_tx, mut op_rx) = mpsc::channel(1);
    let (_event_tx, event_rx) = mpsc::channel(1);
    let state = AcpState::new(StateSeed {
        op_tx: op_tx.clone(),
        event_rx,
        model: None,
        cfg: Arc::new(Config::default()),
        global_config: GlobalConfig::new(Arc::new(Config::default()), scratch_config()),
        memory: test_memory(),
        registry: Arc::new(agent::Registry::new()),
    });
    let running = state.queue.mark_running(&thread);
    // The queue is full, so the cancel waits for room.
    op_tx.send(AgentOp::NewSession).await.unwrap();
    // A prompt of the thread waiting for the lock: the cancel marks it in the
    // same hold of the mutex in which it finds the running prompt, so its
    // wake says the cancel has found the old one.
    let waiting = state.queue.queue_prompt(&thread);
    let cancelling = Arc::clone(&state);
    let waiting_thread = thread.clone();
    let cancel = tokio::spawn(async move { cancelling.cancel_prompt(&waiting_thread).await });
    tokio::time::timeout(Duration::from_secs(30), waiting.cancelled())
        .await
        .expect("the cancel found the running prompt");
    assert!(!cancel.is_finished(), "no room yet");
    drop(waiting);
    // The prompt ends, and another of the thread runs, before there is room.
    drop(running);
    let later = state.queue.mark_running(&thread);
    assert!(matches!(op_rx.recv().await, Some(AgentOp::NewSession)));
    tokio::time::timeout(Duration::from_secs(30), cancel)
        .await
        .expect("the cancel gets its room")
        .unwrap();
    assert!(later.begin_step(|_| ()).is_some(), "sent after the cancel");
    assert!(
        op_rx.try_recv().is_err(),
        "no `Cancel` for a prompt it missed"
    );
}
