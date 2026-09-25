#![allow(dead_code)]

use super::*;

#[tokio::test]
async fn turn_idle_follows_output_and_session_persistence() {
    let workspace = WorkspaceGuard::new("turn-idle");
    let (engine, store) = workspace.engine_with_memory("finished", 128_000);
    let (op_tx, mut event_rx, _engine_task) = engine.start();
    op_tx
        .send(EngineOp::Chat {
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
    op_tx
        .send(EngineOp::Chat {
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
    .expect("engine claims an id before the pending model finishes");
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
    engine.session_id = Some(session_id.into());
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
    let flow = engine
        .record_and_persist(
            TurnOutcome {
                output: huge.clone(),
                usage: model::Usage::default(),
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
    let (mut engine, store) = workspace.engine_with_memory("", 4_096);
    engine.session_id = Some(session_id.into());

    let (event_tx, event_rx) = mpsc::channel::<EngineEvent>(16);
    let span = tracing::info_span!("test.turn");
    engine
        .record_cancelled_turn(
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

#[tokio::test]
async fn reset_capability_session_state_clears_store() {
    let mut engine = test_engine();
    engine
        .session_state
        .set("test-cap", "value", "session value".to_string());
    assert!(engine
        .session_state
        .get::<String>("test-cap", "value")
        .is_some());

    engine.reset_capability_session_state().await;

    assert!(engine
        .session_state
        .get::<String>("test-cap", "value")
        .is_none());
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

    let (_op_tx, mut op_rx) = mpsc::channel::<EngineOp>(4);
    let (event_tx, _event_rx) = mpsc::channel::<EngineEvent>(32);
    let flow = engine
        .run_chat_turn(
            "please inspect @note.txt".into(),
            Vec::new(),
            &mut op_rx,
            &event_tx,
        )
        .await;

    assert!(matches!(flow, TurnFlow::Continue));
    let id = engine.session_id.clone().expect("the turn minted an id");
    let saved = store.load_transcript(&id).await.unwrap();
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
    let (reply_tx, reply_rx) = tokio::sync::oneshot::channel();
    op_tx
        .send(EngineOp::ReserveSessionId {
            cwd: workspace.path().to_string_lossy().to_string(),
            reply: reply_tx,
        })
        .await
        .unwrap();
    let reserved = reply_rx.await.unwrap().expect("memory reserves an id");
    op_tx
        .send(EngineOp::Chat {
            text: "hello".to_string(),
            images: Vec::new(),
        })
        .await
        .unwrap();
    let saved = tokio::time::timeout(std::time::Duration::from_secs(5), async {
        loop {
            if let Some(EngineEvent::SessionSaved { session_id }) = event_rx.recv().await {
                return session_id;
            }
        }
    })
    .await
    .expect("the turn is saved");
    assert_eq!(saved, reserved);
    assert_eq!(store.list_sessions(10).await.len(), 1);
    engine_task.request_shutdown();
    engine_task.await.unwrap();
}

#[tokio::test]
async fn a_fresh_engine_resumes_a_session_by_id() {
    let workspace = WorkspaceGuard::new("resume");
    let (engine, _) = workspace.engine_with_memory("first answer", 128_000);
    let (op_tx, mut event_rx, engine_task) = engine.start();
    op_tx
        .send(EngineOp::Chat {
            text: "first question".to_string(),
            images: Vec::new(),
        })
        .await
        .unwrap();
    let id = tokio::time::timeout(std::time::Duration::from_secs(5), async {
        loop {
            if let Some(EngineEvent::SessionSaved { session_id }) = event_rx.recv().await {
                return session_id;
            }
        }
    })
    .await
    .unwrap();
    engine_task.request_shutdown();
    engine_task.await.unwrap();

    // A new engine and a new memory backend on the same directory: nothing is
    // carried in process.
    let (engine, _) = workspace.engine_with_memory("second answer", 128_000);
    let (op_tx, _event_rx, engine_task) = engine.start();
    let used_tokens = || async {
        let (reply_tx, reply_rx) = tokio::sync::oneshot::channel();
        op_tx
            .send(EngineOp::ContextReport { reply: reply_tx })
            .await
            .unwrap();
        reply_rx.await.unwrap().used_tokens
    };
    let empty = used_tokens().await;
    let (reply_tx, reply_rx) = tokio::sync::oneshot::channel();
    op_tx
        .send(EngineOp::LoadSession {
            session_id: id.clone(),
            reply: reply_tx,
        })
        .await
        .unwrap();
    assert_eq!(reply_rx.await.unwrap(), Ok(()));
    assert!(
        used_tokens().await > empty,
        "the loaded history is part of the next request"
    );
    engine_task.request_shutdown();
    engine_task.await.unwrap();
}

#[tokio::test]
async fn without_a_memory_capability_turns_run_but_nothing_is_saved() {
    let workspace = WorkspaceGuard::new("no-memory");
    let engine =
        test_engine_with_text_model_in("ok", 128_000, vec![workspace.path().to_path_buf()]);
    let (op_tx, mut event_rx, engine_task) = engine.start();
    op_tx
        .send(EngineOp::Chat {
            text: "hello".to_string(),
            images: Vec::new(),
        })
        .await
        .unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        loop {
            match event_rx.recv().await {
                Some(EngineEvent::SessionSaved { .. }) => panic!("nothing can be saved"),
                Some(EngineEvent::TurnIdle) => return,
                Some(_) => {}
                None => panic!("engine closed early"),
            }
        }
    })
    .await
    .unwrap();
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

/// The engine holds no history between turns: the second turn's prefix comes
/// from session memory, so the saved transcript grows pair by pair and the
/// next-request estimate grows with it.
#[tokio::test]
async fn two_turns_on_one_engine_carry_history_through_the_store() {
    let workspace = WorkspaceGuard::new("two-turns");
    let (engine, store) = workspace.engine_with_memory("an answer", 128_000);
    let (op_tx, mut event_rx, engine_task) = engine.start();

    let mut used_after = Vec::new();
    let mut session_id = None;
    for question in ["first question", "second question"] {
        op_tx
            .send(EngineOp::Chat {
                text: question.to_string(),
                images: Vec::new(),
            })
            .await
            .unwrap();
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            loop {
                match event_rx.recv().await {
                    Some(EngineEvent::SessionSaved { session_id: id }) => session_id = Some(id),
                    Some(EngineEvent::TurnIdle) => return,
                    Some(_) => {}
                    None => panic!("engine closed early"),
                }
            }
        })
        .await
        .expect("the turn settles");
        let (reply_tx, reply_rx) = tokio::sync::oneshot::channel();
        op_tx
            .send(EngineOp::ContextReport { reply: reply_tx })
            .await
            .unwrap();
        used_after.push(reply_rx.await.unwrap().used_tokens);
    }

    let id = session_id.expect("both turns saved under one id");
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
