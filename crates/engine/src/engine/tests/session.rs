#![allow(dead_code)]

use super::*;

/// Reserve a fresh session id through the engine, the way a frontend does
/// before its first turn.
async fn reserve(op_tx: &mpsc::Sender<EngineOp>, cwd: &std::path::Path) -> String {
    let (reply_tx, reply_rx) = tokio::sync::oneshot::channel();
    op_tx
        .send(EngineOp::ReserveSessionId {
            cwd: cwd.to_string_lossy().to_string(),
            reply: reply_tx,
        })
        .await
        .unwrap();
    reply_rx.await.unwrap().expect("memory reserves an id")
}

/// Send one `Chat` in `session_id` and wait for its `TurnIdle`, returning the
/// id the turn reported saving under (if any).
async fn chat_until_idle(
    op_tx: &mpsc::Sender<EngineOp>,
    event_rx: &mut mpsc::Receiver<EngineEvent>,
    session_id: &str,
    text: &str,
) -> Option<String> {
    op_tx
        .send(EngineOp::Chat {
            session_id: session_id.to_string(),
            text: text.to_string(),
            images: Vec::new(),
        })
        .await
        .unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        let mut saved = None;
        loop {
            match event_rx.recv().await {
                Some(EngineEvent::SessionSaved { session_id }) => saved = Some(session_id),
                Some(EngineEvent::TurnIdle) => return saved,
                Some(_) => {}
                None => panic!("engine closed early"),
            }
        }
    })
    .await
    .expect("the turn settles")
}

#[tokio::test]
async fn turn_idle_follows_output_and_session_persistence() {
    let workspace = WorkspaceGuard::new("turn-idle");
    let (engine, store) = workspace.engine_with_memory("finished", 128_000);
    let (op_tx, mut event_rx, _engine_task) = engine.start();
    let id = reserve(&op_tx, workspace.path()).await;
    op_tx
        .send(EngineOp::Chat {
            session_id: id.clone(),
            text: "hello".to_string(),
            images: Vec::new(),
        })
        .await
        .unwrap();

    let mut saw_done = false;
    let mut saved_session = None;
    loop {
        let event = tokio::time::timeout(std::time::Duration::from_secs(5), event_rx.recv())
            .await
            .expect("turn should reach idle")
            .expect("engine event channel should stay open");
        match event {
            EngineEvent::Done { .. } => saw_done = true,
            EngineEvent::SessionSaved { session_id } => {
                assert!(
                    saw_done,
                    "output completion precedes persistence acknowledgement"
                );
                saved_session = Some(session_id);
            }
            EngineEvent::TurnIdle => {
                assert!(saw_done);
                assert!(
                    saved_session.is_some(),
                    "idle must follow session persistence"
                );
                break;
            }
            _ => {}
        }
    }

    op_tx.send(EngineOp::Shutdown).await.unwrap();
    let session_id = saved_session.expect("the turn was saved");
    assert_eq!(session_id, id, "the turn saves under the id the op named");
    assert_eq!(store.load_transcript(&session_id).await.unwrap().len(), 2);
}

#[tokio::test]
async fn engine_holds_an_exclusive_session_claim_until_first_persistence() {
    let workspace = WorkspaceGuard::new("reserved-id");
    let sessions_dir = workspace.path().join("session-records");
    let agent = Arc::new(
        agent::Agent::<agent::CapabilityContext, String>::builder()
            .model_arc(Arc::new(PendingModel))
            .system_prompt("sys")
            .capabilities(vec![workspace.memory()])
            .build()
            .expect("test agent has a model"),
    );
    let engine = Engine::new(
        AgentBundle::new(
            agent,
            Arc::new(config::Config::default()),
            Some(ModelRef::new(Provider::OpenAi, "pending-test-model")),
            None,
            vec![workspace.path().to_path_buf()],
        )
        .expect("test bundle is valid"),
    );
    let (op_tx, mut event_rx, engine_task) = engine.start();
    assert!(matches!(
        event_rx.recv().await,
        Some(EngineEvent::ContextUsage { .. })
    ));
    let reserved = reserve(&op_tx, workspace.path()).await;
    op_tx
        .send(EngineOp::Chat {
            session_id: reserved.clone(),
            text: "wait".to_string(),
            images: Vec::new(),
        })
        .await
        .expect("engine accepts turn");

    let claimed_id = tokio::time::timeout(std::time::Duration::from_secs(2), async {
        loop {
            let mut entries = match tokio::fs::read_dir(&sessions_dir).await {
                Ok(entries) => entries,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    tokio::task::yield_now().await;
                    continue;
                }
                Err(error) => panic!("session directory is readable: {error}"),
            };
            while let Some(entry) = entries.next_entry().await.expect("entry is readable") {
                let name = entry.file_name().to_string_lossy().to_string();
                if let Some(id) = name
                    .strip_prefix('.')
                    .and_then(|name| name.strip_suffix(".reserve"))
                {
                    return id.to_string();
                }
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("the reserved id stays claimed while the pending model runs");
    assert_eq!(claimed_id, reserved);
    assert!(!sessions_dir.join(format!("{claimed_id}.json")).exists());

    op_tx
        .send(EngineOp::Cancel)
        .await
        .expect("pending turn can be cancelled");
    let saved_id = tokio::time::timeout(std::time::Duration::from_secs(2), async {
        let mut saved = None;
        loop {
            match event_rx.recv().await {
                Some(EngineEvent::SessionSaved { session_id }) => saved = Some(session_id),
                Some(EngineEvent::Error {
                    source: crate::EngineErrorSource::Cancel,
                    ..
                }) => return saved.expect("cancelled turn was persisted"),
                Some(_) => {}
                None => panic!("engine event channel closed before persistence"),
            }
        }
    })
    .await
    .expect("cancelled turn reaches its persistence boundary");

    assert_eq!(saved_id, claimed_id);
    assert!(sessions_dir.join(format!("{claimed_id}.json")).exists());
    assert!(!sessions_dir.join(format!(".{claimed_id}.reserve")).exists());

    // `TurnIdle` is documented as THE boundary a frontend waits on before
    // releasing its prompt lock, but every failed/cancelled turn used to return
    // without it. No frontend hung, because each also treats `Error` as terminal
    // — so the invariant was unenforced, and every frontend had to carry its own
    // second terminator. This pins it for the cancel path so one can stop.
    tokio::time::timeout(std::time::Duration::from_secs(2), async {
        loop {
            match event_rx.recv().await {
                Some(EngineEvent::TurnIdle) => return,
                Some(_) => {}
                None => panic!("engine closed its events without publishing TurnIdle"),
            }
        }
    })
    .await
    .expect("a cancelled turn must still publish the TurnIdle boundary");

    engine_task.request_shutdown();
    engine_task.await.expect("engine shuts down cleanly");
}

#[tokio::test]
async fn record_and_persist_spills_oversized_assistant_answer() {
    let workspace = WorkspaceGuard::new("spill");
    let session_id = "20260702-f4-spill";
    let (mut engine, store) = workspace.engine_with_memory("", 4_096);
    let layout = store.layout(session_id).expect("valid test session id");
    let huge = format!("# Big answer\n{}", "detail ".repeat(3_000));
    std::fs::write(workspace.path().join("source.rs"), "fn observed() {}").unwrap();
    let roots = vec![workspace.path().to_path_buf()];
    let args = serde_json::json!({"path": "source.rs"});
    let basis = capabilities_core::spill::capture_tool_basis(&roots, "read", &args);
    let provenance = capabilities_core::spill::finish_provenance(
        basis.clone(),
        basis,
        Some(&args),
        "read result",
    );
    let mut observation = capabilities_core::history::tool_event_from_result(
        session_id,
        "source-run",
        1,
        "read",
        &args,
        r#"{"code":"ok","summary":"read"}"#,
    );
    observation.provenance = Some(provenance);
    let observation_id = observation.record_id.clone();
    capabilities_core::history::append_event_nofollow(workspace.path(), &layout, &observation)
        .unwrap();

    let (_op_tx, mut op_rx) = mpsc::channel::<EngineOp>(4);
    let (event_tx, _event_rx) = mpsc::channel::<EngineEvent>(16);
    let span = tracing::info_span!("test.turn");
    let run: Arc<str> = Arc::from("run-spill");
    let conversation: Arc<str> = Arc::from(session_id);
    let flow = engine
        .record_and_persist(
            session_id,
            TurnOutcome {
                output: huge.clone(),
                usage: model::Usage::default(),
                new_messages: vec![
                    Message::user("expanded user").stamped(Some(&run), Some(&conversation)),
                    Message::assistant_text(huge.clone()).stamped(Some(&run), Some(&conversation)),
                ],
            },
            Vec::new(),
            "expanded user",
            Vec::new(),
            workspace.path(),
            &span,
            &mut op_rx,
            &event_tx,
        )
        .await;

    assert!(matches!(flow, TurnFlow::Continue));
    let saved = store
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
    let manifest = std::fs::read_to_string(workspace.path().join(&layout.manifest)).unwrap();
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
async fn cancelled_turn_is_saved_as_interrupted_pair() {
    let workspace = WorkspaceGuard::new("cancelled");
    let session_id = "20260708-cancelled-turn";
    let (engine, store) = workspace.engine_with_memory("", 4_096);

    let (event_tx, event_rx) = mpsc::channel::<EngineEvent>(16);
    let span = tracing::info_span!("test.turn");
    engine
        .record_cancelled_turn(
            session_id,
            Vec::new(),
            "please refactor the parser",
            Vec::new(),
            workspace.path(),
            &span,
            &event_tx,
        )
        .await;
    drop(event_rx);

    let saved = store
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
    }
}

#[tokio::test]
async fn new_session_resets_capability_session_state() {
    let resets = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let cap = Arc::new(ResetCountingCap {
        resets: resets.clone(),
    });
    let agent = Arc::new(
        agent::Agent::<agent::CapabilityContext, String>::builder()
            .model_arc(Arc::new(TextModel {
                text: "ok".into(),
                context_window: 128_000,
            }))
            .system_prompt("sys")
            .capabilities(vec![cap.clone()])
            .build()
            .expect("test agent has a model"),
    );
    let engine = Engine::new(
        AgentBundle::new(
            agent,
            Arc::new(config::Config::default()),
            Some(ModelRef::new(Provider::OpenAi, "text-test-model")),
            None,
            test_workspace_dirs(),
        )
        .expect("test bundle has unambiguous singleton resources"),
    );
    let (op_tx, op_rx) = mpsc::channel::<EngineOp>(4);
    let (event_tx, mut event_rx) = mpsc::channel::<EngineEvent>(4);
    let (_shutdown_tx, shutdown_rx) = watch::channel(false);
    let handle = tokio::spawn(engine.run(op_rx, event_tx, shutdown_rx));

    op_tx.send(EngineOp::NewSession).await.unwrap();
    assert!(matches!(
        event_rx.recv().await,
        Some(EngineEvent::ContextUsage { .. })
    ));
    assert!(matches!(
        event_rx.recv().await,
        Some(EngineEvent::SessionCleared)
    ));
    op_tx.send(EngineOp::Shutdown).await.unwrap();
    handle.await.unwrap();

    assert_eq!(resets.load(std::sync::atomic::Ordering::SeqCst), 2);
}

/// Per-session state lives in the bundle, keyed by the id on the op; the
/// `NewSession` boundary drops it.
#[tokio::test]
async fn new_session_drops_state_the_bundle_keyed_by_session_id() {
    let engine = test_engine();
    let bundle = engine.bundle.clone();
    bundle.session_context("s1").session_state.set(
        "test-cap",
        "value",
        "session value".to_string(),
    );
    assert!(bundle
        .session_context("s1")
        .session_state
        .get::<String>("test-cap", "value")
        .is_some());

    let (op_tx, mut event_rx, engine_task) = engine.start();
    op_tx.send(EngineOp::NewSession).await.unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        while !matches!(event_rx.recv().await, Some(EngineEvent::SessionCleared)) {}
    })
    .await
    .expect("the boundary is published");

    assert!(bundle
        .session_context("s1")
        .session_state
        .get::<String>("test-cap", "value")
        .is_none());
    engine_task.request_shutdown();
    engine_task.await.unwrap();
}

#[tokio::test]
async fn load_session_resets_capability_session_state() {
    let workspace = WorkspaceGuard::new("load-reset");
    let memory = workspace.memory();
    let store = memory.handle();
    let session_id = "20260702-f14-load-reset";
    store
        .save_transcript(session_id, &[], "text-test-model", ".")
        .await
        .expect("save session");

    let resets = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let cap = Arc::new(ResetCountingCap {
        resets: resets.clone(),
    });
    let agent = Arc::new(
        agent::Agent::<agent::CapabilityContext, String>::builder()
            .model_arc(Arc::new(TextModel {
                text: "ok".into(),
                context_window: 128_000,
            }))
            .system_prompt("sys")
            .capabilities(vec![cap, memory])
            .build()
            .expect("test agent has a model"),
    );
    let engine = Engine::new(
        AgentBundle::new(
            agent,
            Arc::new(config::Config::default()),
            Some(ModelRef::new(Provider::OpenAi, "text-test-model")),
            None,
            test_workspace_dirs(),
        )
        .expect("test bundle has unambiguous singleton resources"),
    );
    let (op_tx, op_rx) = mpsc::channel::<EngineOp>(4);
    let (event_tx, _event_rx) = mpsc::channel::<EngineEvent>(4);
    let (_shutdown_tx, shutdown_rx) = watch::channel(false);
    let handle = tokio::spawn(engine.run(op_rx, event_tx, shutdown_rx));

    let (reply_tx, reply_rx) = tokio::sync::oneshot::channel();
    op_tx
        .send(EngineOp::LoadSession {
            session_id: session_id.into(),
            reply: reply_tx,
        })
        .await
        .unwrap();
    assert_eq!(reply_rx.await.unwrap(), Ok(()));
    op_tx.send(EngineOp::Shutdown).await.unwrap();
    handle.await.unwrap();

    assert_eq!(resets.load(std::sync::atomic::Ordering::SeqCst), 2);
}

#[tokio::test]
async fn chat_turn_persists_expanded_at_file_text() {
    let workspace = WorkspaceGuard::new("at-file");
    std::fs::write(workspace.path().join("note.txt"), "EXPANDED_NOTE_CONTENT")
        .expect("write @ file");
    let (mut engine, store) = workspace.engine_with_memory("ok", 128_000);
    let id = "20260925-at-file";

    let (_op_tx, mut op_rx) = mpsc::channel::<EngineOp>(4);
    let (event_tx, _event_rx) = mpsc::channel::<EngineEvent>(32);
    let flow = engine
        .run_chat_turn(
            id,
            "please inspect @note.txt".into(),
            Vec::new(),
            &mut op_rx,
            &event_tx,
        )
        .await;

    assert!(matches!(flow, TurnFlow::Continue));
    let saved = store.load_transcript(id).await.unwrap();
    let persisted_user = saved[0].text_content();
    assert!(persisted_user.contains("[file: note.txt]"));
    assert!(persisted_user.contains("EXPANDED_NOTE_CONTENT"));
    assert_ne!(persisted_user, "please inspect @note.txt");
}

#[tokio::test]
async fn reserved_id_is_the_id_the_first_turn_saves_under() {
    let workspace = WorkspaceGuard::new("reserve-op");
    let (engine, store) = workspace.engine_with_memory("ok", 128_000);
    let (op_tx, mut event_rx, engine_task) = engine.start();
    let reserved = reserve(&op_tx, workspace.path()).await;
    let saved = chat_until_idle(&op_tx, &mut event_rx, &reserved, "hello").await;
    assert_eq!(saved.as_deref(), Some(reserved.as_str()));
    assert_eq!(store.list_sessions(10).await.len(), 1);
    engine_task.request_shutdown();
    engine_task.await.unwrap();
}

/// Roadmap PR 6 acceptance: a conversation resumes by sending a second `Chat`
/// with the same id to a freshly constructed engine. Nothing is carried in
/// process and no `LoadSession` is sent: the id on the op is enough.
#[tokio::test]
async fn a_fresh_engine_resumes_a_conversation_from_the_id_on_the_op() {
    let workspace = WorkspaceGuard::new("resume");
    let (engine, _) = workspace.engine_with_memory("first answer", 128_000);
    let (op_tx, mut event_rx, engine_task) = engine.start();
    let id = reserve(&op_tx, workspace.path()).await;
    let saved = chat_until_idle(&op_tx, &mut event_rx, &id, "first question").await;
    assert_eq!(saved.as_deref(), Some(id.as_str()));
    engine_task.request_shutdown();
    engine_task.await.unwrap();

    // A new engine and a new memory backend on the same directory.
    let (engine, store) = workspace.engine_with_memory("second answer", 128_000);
    let (op_tx, mut event_rx, engine_task) = engine.start();
    let context_for = |session_id: &str| {
        let op_tx = op_tx.clone();
        let session_id = session_id.to_string();
        async move {
            let (reply_tx, reply_rx) = tokio::sync::oneshot::channel();
            op_tx
                .send(EngineOp::ContextReport {
                    session_id,
                    reply: reply_tx,
                })
                .await
                .unwrap();
            reply_rx.await.unwrap().used_tokens
        }
    };
    assert!(
        context_for(&id).await > context_for("").await,
        "the saved conversation is part of the next request in that session"
    );
    let saved = chat_until_idle(&op_tx, &mut event_rx, &id, "second question").await;
    assert_eq!(saved.as_deref(), Some(id.as_str()));

    let transcript = store.load_transcript(&id).await.unwrap();
    let texts: Vec<String> = transcript.iter().map(Message::text_content).collect();
    assert_eq!(
        texts,
        [
            "first question",
            "first answer",
            "second question",
            "second answer"
        ]
    );
    for message in &transcript {
        assert_eq!(message.conversation_id.as_deref(), Some(id.as_str()));
        assert!(
            message.run_id.is_some(),
            "every saved message names its run"
        );
    }
    assert_eq!(transcript[0].run_id, transcript[1].run_id);
    assert_eq!(transcript[2].run_id, transcript[3].run_id);
    assert_ne!(
        transcript[0].run_id, transcript[2].run_id,
        "each turn is its own run"
    );
    engine_task.request_shutdown();
    engine_task.await.unwrap();
}

/// `LoadSession` checks the transcript reads and republishes the gauge for
/// that conversation, so a frontend that switches sessions sees its size.
#[tokio::test]
async fn load_session_publishes_the_loaded_conversations_gauge() {
    let workspace = WorkspaceGuard::new("load-gauge");
    let (engine, store) = workspace.engine_with_memory("ok", 128_000);
    let id = "20260925-load-gauge";
    let long: Vec<Message> = (0..20)
        .map(|n| Message::user(format!("message {n} {}", "word ".repeat(40))))
        .collect();
    store
        .save_transcript(id, &long, "text-test-model", ".")
        .await
        .unwrap();
    let (op_tx, mut event_rx, engine_task) = engine.start();
    let Some(EngineEvent::ContextUsage {
        used_tokens: empty, ..
    }) = event_rx.recv().await
    else {
        panic!("the startup gauge comes first");
    };
    let (reply_tx, reply_rx) = tokio::sync::oneshot::channel();
    op_tx
        .send(EngineOp::LoadSession {
            session_id: id.into(),
            reply: reply_tx,
        })
        .await
        .unwrap();
    assert_eq!(reply_rx.await.unwrap(), Ok(()));
    let loaded = tokio::time::timeout(std::time::Duration::from_secs(5), async {
        loop {
            if let Some(EngineEvent::ContextUsage { used_tokens, .. }) = event_rx.recv().await {
                return used_tokens;
            }
        }
    })
    .await
    .unwrap();
    assert!(loaded > empty);
    engine_task.request_shutdown();
    engine_task.await.unwrap();
}

/// Ops name their session, so one engine serves two conversations without
/// switching: each turn loads and saves only the session it names.
#[tokio::test]
async fn interleaved_sessions_keep_separate_transcripts() {
    let workspace = WorkspaceGuard::new("interleaved");
    let (engine, store) = workspace.engine_with_memory("an answer", 128_000);
    let (op_tx, mut event_rx, engine_task) = engine.start();
    let a = reserve(&op_tx, workspace.path()).await;
    let b = reserve(&op_tx, workspace.path()).await;
    chat_until_idle(&op_tx, &mut event_rx, &a, "a one").await;
    chat_until_idle(&op_tx, &mut event_rx, &b, "b one").await;
    chat_until_idle(&op_tx, &mut event_rx, &a, "a two").await;

    let in_a: Vec<String> = store
        .load_transcript(&a)
        .await
        .unwrap()
        .iter()
        .map(Message::text_content)
        .collect();
    assert_eq!(in_a, ["a one", "an answer", "a two", "an answer"]);
    let in_b = store.load_transcript(&b).await.unwrap();
    assert_eq!(in_b.len(), 2);
    assert_eq!(in_b[0].text_content(), "b one");
    assert_eq!(in_b[0].conversation_id.as_deref(), Some(b.as_str()));
    engine_task.request_shutdown();
    engine_task.await.unwrap();
}

#[tokio::test]
async fn without_a_memory_capability_turns_run_but_nothing_is_saved() {
    let workspace = WorkspaceGuard::new("no-memory");
    let engine =
        test_engine_with_text_model_in("ok", 128_000, vec![workspace.path().to_path_buf()]);
    let (op_tx, mut event_rx, engine_task) = engine.start();
    let saved = chat_until_idle(&op_tx, &mut event_rx, "anything", "hello").await;
    assert!(saved.is_none(), "nothing can be saved");
    let (reply_tx, reply_rx) = tokio::sync::oneshot::channel();
    op_tx
        .send(EngineOp::LoadSession {
            session_id: "anything".into(),
            reply: reply_tx,
        })
        .await
        .unwrap();
    assert!(reply_rx
        .await
        .unwrap()
        .unwrap_err()
        .contains("no memory capability"));
    engine_task.request_shutdown();
    engine_task.await.unwrap();
}

/// A turn with an empty session id runs but is neither loaded nor saved,
/// even with a memory capability loaded.
#[tokio::test]
async fn a_turn_without_a_session_id_is_not_saved() {
    let workspace = WorkspaceGuard::new("no-id");
    let (engine, store) = workspace.engine_with_memory("ok", 128_000);
    let (op_tx, mut event_rx, engine_task) = engine.start();
    let saved = chat_until_idle(&op_tx, &mut event_rx, "", "hello").await;
    assert!(saved.is_none());
    assert!(store.list_sessions(10).await.is_empty());
    engine_task.request_shutdown();
    engine_task.await.unwrap();
}

/// The engine holds no history between turns: the second turn's prefix comes
/// from session memory, so the saved transcript grows pair by pair and the
/// next-request estimate grows with it.
#[tokio::test]
async fn two_turns_on_one_engine_carry_history_through_the_store() {
    let workspace = WorkspaceGuard::new("two-turns");
    let (engine, store) = workspace.engine_with_memory("an answer", 128_000);
    let (op_tx, mut event_rx, engine_task) = engine.start();
    let id = reserve(&op_tx, workspace.path()).await;

    let mut used_after = Vec::new();
    for question in ["first question", "second question"] {
        let saved = chat_until_idle(&op_tx, &mut event_rx, &id, question).await;
        assert_eq!(saved.as_deref(), Some(id.as_str()));
        let (reply_tx, reply_rx) = tokio::sync::oneshot::channel();
        op_tx
            .send(EngineOp::ContextReport {
                session_id: id.clone(),
                reply: reply_tx,
            })
            .await
            .unwrap();
        used_after.push(reply_rx.await.unwrap().used_tokens);
    }

    let saved = store.load_transcript(&id).await.unwrap();
    assert_eq!(saved.len(), 4, "both pairs are in the store");
    assert_eq!(saved[0].text_content(), "first question");
    assert_eq!(saved[2].text_content(), "second question");
    assert!(
        used_after[1] > used_after[0],
        "the second turn's history includes the first"
    );
    engine_task.request_shutdown();
    engine_task.await.unwrap();
}

/// A headless frontend keeps naming the same id after `/clear` (an editor
/// thread's id is fixed). The clear deletes what is saved under it, so the
/// next turn starts from an empty conversation instead of reloading the old
/// one.
#[tokio::test]
async fn headless_clear_empties_the_named_session_before_its_next_turn() {
    let workspace = WorkspaceGuard::new("headless-clear");
    let (engine, store) = workspace.engine_with_memory("an answer", 128_000);
    let (op_tx, mut event_rx, engine_task) = engine.start();
    let id = reserve(&op_tx, workspace.path()).await;
    chat_until_idle(&op_tx, &mut event_rx, &id, "before clear").await;
    let layout = store.layout(&id).expect("valid id");
    assert!(
        workspace.path().join(&layout.root).exists(),
        "the first turn wrote session state to the workspace"
    );

    let (reply_tx, reply_rx) = tokio::sync::oneshot::channel();
    op_tx
        .send(EngineOp::Slash {
            session_id: id.clone(),
            verb: "clear".into(),
            arg: String::new(),
            reply: reply_tx,
        })
        .await
        .unwrap();
    assert!(matches!(
        reply_rx.await.unwrap(),
        Ok(capabilities_core::SlashOutcome::SysMsg(_))
    ));
    assert!(matches!(
        store.load_transcript(&id).await,
        Err(capabilities_core::MemoryError::NotFound(_))
    ));
    assert!(!workspace.path().join(&layout.root).exists());

    let saved = chat_until_idle(&op_tx, &mut event_rx, &id, "after clear").await;
    assert_eq!(
        saved.as_deref(),
        Some(id.as_str()),
        "the thread keeps its id"
    );
    let texts: Vec<String> = store
        .load_transcript(&id)
        .await
        .unwrap()
        .iter()
        .map(Message::text_content)
        .collect();
    assert_eq!(texts, ["after clear", "an answer"]);
    engine_task.request_shutdown();
    engine_task.await.unwrap();
}
