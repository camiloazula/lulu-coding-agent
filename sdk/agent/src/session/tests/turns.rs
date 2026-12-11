#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]

use super::*;
use model::ProviderName;

/// Reserve a fresh session id through the agent, the way a frontend does
/// before its first turn.
async fn reserve(op_tx: &mpsc::Sender<AgentOp>, cwd: &std::path::Path) -> String {
    let (reply_tx, reply_rx) = tokio::sync::oneshot::channel();
    op_tx
        .send(AgentOp::ReserveSessionId {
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
    op_tx: &mpsc::Sender<AgentOp>,
    event_rx: &mut mpsc::Receiver<AgentEvent>,
    session_id: &str,
    text: &str,
) -> Option<String> {
    op_tx
        .send(AgentOp::Chat {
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
                Some(AgentEvent::SessionSaved { session_id }) => saved = Some(session_id),
                Some(AgentEvent::TurnIdle) => return saved,
                Some(_) => {}
                None => panic!("agent closed early"),
            }
        }
    })
    .await
    .expect("the turn settles")
}

#[tokio::test]
async fn turn_idle_follows_output_and_session_persistence() {
    let workspace = WorkspaceGuard::new("turn-idle");
    let (agent, store) = workspace.agent_with_memory("finished", 128_000);
    let (op_tx, mut event_rx, _agent_task) = agent.start();
    let id = reserve(&op_tx, workspace.path()).await;
    op_tx
        .send(AgentOp::Chat {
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
            .expect("agent event channel should stay open");
        match event {
            AgentEvent::Done { .. } => saw_done = true,
            AgentEvent::SessionSaved { session_id } => {
                assert!(
                    saw_done,
                    "output completion precedes persistence acknowledgement"
                );
                saved_session = Some(session_id);
            }
            AgentEvent::TurnIdle => {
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

    op_tx.send(AgentOp::Shutdown).await.unwrap();
    let session_id = saved_session.expect("the turn was saved");
    assert_eq!(session_id, id, "the turn saves under the id the op named");
    assert_eq!(store.load_transcript(&session_id).await.unwrap().len(), 2);
}

#[tokio::test]
async fn agent_holds_the_reserved_ids_writer_lock_through_its_first_persistence() {
    let workspace = WorkspaceGuard::new("reserved-id");
    let sessions_dir = workspace.path().join("session-records");
    let runner = Arc::new(
        crate::Runner::<crate::CapabilityContext, String>::builder()
            .model_arc(Arc::new(PendingModel))
            .system_prompt("sys")
            .capabilities(vec![workspace.memory()])
            .build()
            .expect("test agent has a model"),
    );
    let agent = Agent::new(
        AgentBundle::new(
            runner,
            Arc::new(config::Config::default()),
            Some(ModelRef::new(ProviderName::openai(), "pending-test-model")),
            None,
            vec![workspace.path().to_path_buf()],
        )
        .expect("test bundle is valid"),
    );
    let (op_tx, mut event_rx, agent_task) = agent.start();
    assert!(matches!(
        event_rx.recv().await,
        Some(AgentEvent::ContextUsage { .. })
    ));
    let reserved = reserve(&op_tx, workspace.path()).await;
    op_tx
        .send(AgentOp::Chat {
            session_id: reserved.clone(),
            text: "wait".to_string(),
            images: Vec::new(),
        })
        .await
        .expect("agent accepts turn");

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
                if let Some(id) = name.strip_suffix(".lock") {
                    return id.to_string();
                }
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("the reserved id stays claimed while the pending model runs");
    assert_eq!(claimed_id, reserved);
    assert!(!sessions_dir.join(format!("{claimed_id}.jsonl")).exists());
    let held = || {
        let lock = std::fs::File::open(sessions_dir.join(format!("{claimed_id}.lock"))).unwrap();
        matches!(lock.try_lock(), Err(std::fs::TryLockError::WouldBlock))
    };
    assert!(held(), "the claim is the writer lock, held");

    op_tx
        .send(AgentOp::Cancel)
        .await
        .expect("pending turn can be cancelled");
    let saved_id = tokio::time::timeout(std::time::Duration::from_secs(2), async {
        let mut saved = None;
        loop {
            match event_rx.recv().await {
                Some(AgentEvent::SessionSaved { session_id }) => saved = Some(session_id),
                Some(AgentEvent::Error {
                    source: AgentErrorSource::Cancel,
                    ..
                }) => return saved.expect("cancelled turn was persisted"),
                Some(_) => {}
                None => panic!("agent event channel closed before persistence"),
            }
        }
    })
    .await
    .expect("cancelled turn reaches its persistence boundary");

    assert_eq!(saved_id, claimed_id);
    assert!(sessions_dir.join(format!("{claimed_id}.jsonl")).exists());
    assert!(held(), "the agent keeps the lock until it moves on");

    // `TurnIdle` is documented as THE boundary a frontend waits on before
    // releasing its prompt lock, but every failed/cancelled turn used to return
    // without it. No frontend hung, because each also treats `Error` as terminal
    // — so the invariant was unenforced, and every frontend had to carry its own
    // second terminator. This pins it for the cancel path so one can stop.
    tokio::time::timeout(std::time::Duration::from_secs(2), async {
        loop {
            match event_rx.recv().await {
                Some(AgentEvent::TurnIdle) => return,
                Some(_) => {}
                None => panic!("agent closed its events without publishing TurnIdle"),
            }
        }
    })
    .await
    .expect("a cancelled turn must still publish the TurnIdle boundary");

    agent_task.request_shutdown();
    agent_task.await.expect("agent shuts down cleanly");
}

#[tokio::test]
async fn new_session_resets_capability_session_state() {
    let resets = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let cap = Arc::new(ResetCountingCap {
        resets: resets.clone(),
    });
    let runner = Arc::new(
        crate::Runner::<crate::CapabilityContext, String>::builder()
            .model_arc(Arc::new(TextModel {
                text: "ok".into(),
                context_window: 128_000,
            }))
            .system_prompt("sys")
            .capabilities(vec![cap.clone()])
            .build()
            .expect("test agent has a model"),
    );
    let agent = Agent::new(
        AgentBundle::new(
            runner,
            Arc::new(config::Config::default()),
            Some(ModelRef::new(ProviderName::openai(), "text-test-model")),
            None,
            test_workspace_dirs(),
        )
        .expect("test bundle has unambiguous singleton resources"),
    );
    let (op_tx, op_rx) = mpsc::channel::<AgentOp>(4);
    let (event_tx, mut event_rx) = mpsc::channel::<AgentEvent>(4);
    let (_shutdown_tx, shutdown_rx) = watch::channel(false);
    let handle = tokio::spawn(agent.run(op_rx, event_tx, shutdown_rx));

    op_tx.send(AgentOp::NewSession).await.unwrap();
    assert!(matches!(
        event_rx.recv().await,
        Some(AgentEvent::ContextUsage { .. })
    ));
    assert!(matches!(
        event_rx.recv().await,
        Some(AgentEvent::SessionCleared)
    ));
    op_tx.send(AgentOp::Shutdown).await.unwrap();
    handle.await.unwrap();

    assert_eq!(resets.load(std::sync::atomic::Ordering::SeqCst), 2);
}

/// Per-session state lives in the bundle, keyed by the id on the op; the
/// `NewSession` boundary drops it.
#[tokio::test]
async fn new_session_drops_state_the_bundle_keyed_by_session_id() {
    let agent = test_agent();
    let bundle = agent.bundle.clone();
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

    let (op_tx, mut event_rx, agent_task) = agent.start();
    op_tx.send(AgentOp::NewSession).await.unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        while !matches!(event_rx.recv().await, Some(AgentEvent::SessionCleared)) {}
    })
    .await
    .expect("the boundary is published");

    assert!(bundle
        .session_context("s1")
        .session_state
        .get::<String>("test-cap", "value")
        .is_none());
    agent_task.request_shutdown();
    agent_task.await.unwrap();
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
    let runner = Arc::new(
        crate::Runner::<crate::CapabilityContext, String>::builder()
            .model_arc(Arc::new(TextModel {
                text: "ok".into(),
                context_window: 128_000,
            }))
            .system_prompt("sys")
            .capabilities(vec![cap, memory])
            .build()
            .expect("test agent has a model"),
    );
    let agent = Agent::new(
        AgentBundle::new(
            runner,
            Arc::new(config::Config::default()),
            Some(ModelRef::new(ProviderName::openai(), "text-test-model")),
            None,
            test_workspace_dirs(),
        )
        .expect("test bundle has unambiguous singleton resources"),
    );
    let (op_tx, op_rx) = mpsc::channel::<AgentOp>(4);
    let (event_tx, _event_rx) = mpsc::channel::<AgentEvent>(4);
    let (_shutdown_tx, shutdown_rx) = watch::channel(false);
    let handle = tokio::spawn(agent.run(op_rx, event_tx, shutdown_rx));

    let (reply_tx, reply_rx) = tokio::sync::oneshot::channel();
    op_tx
        .send(AgentOp::LoadSession {
            session_id: session_id.into(),
            reply: reply_tx,
        })
        .await
        .unwrap();
    assert_eq!(reply_rx.await.unwrap(), Ok(None));
    op_tx.send(AgentOp::Shutdown).await.unwrap();
    handle.await.unwrap();

    assert_eq!(resets.load(std::sync::atomic::Ordering::SeqCst), 2);
}

#[tokio::test]
async fn chat_turn_persists_expanded_at_file_text() {
    let workspace = WorkspaceGuard::new("at-file");
    std::fs::write(workspace.path().join("note.txt"), "EXPANDED_NOTE_CONTENT")
        .expect("write @ file");
    let (mut agent, store) = workspace.agent_with_memory("ok", 128_000);
    let id = "20260925-at-file";

    let (_op_tx, mut op_rx) = mpsc::channel::<AgentOp>(4);
    let (event_tx, _event_rx) = mpsc::channel::<AgentEvent>(32);
    let flow = agent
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
    let (agent, store) = workspace.agent_with_memory("ok", 128_000);
    let (op_tx, mut event_rx, agent_task) = agent.start();
    let reserved = reserve(&op_tx, workspace.path()).await;
    let saved = chat_until_idle(&op_tx, &mut event_rx, &reserved, "hello").await;
    assert_eq!(saved.as_deref(), Some(reserved.as_str()));
    assert_eq!(store.list_sessions(10).await.len(), 1);
    agent_task.request_shutdown();
    agent_task.await.unwrap();
}

/// A conversation resumes by sending a second `Chat`
/// with the same id to a freshly constructed agent. Nothing is carried in
/// process and no `LoadSession` is sent: the id on the op is enough.
#[tokio::test]
async fn a_fresh_engine_resumes_a_conversation_from_the_id_on_the_op() {
    let workspace = WorkspaceGuard::new("resume");
    let (agent, _) = workspace.agent_with_memory("first answer", 128_000);
    let (op_tx, mut event_rx, agent_task) = agent.start();
    let id = reserve(&op_tx, workspace.path()).await;
    let saved = chat_until_idle(&op_tx, &mut event_rx, &id, "first question").await;
    assert_eq!(saved.as_deref(), Some(id.as_str()));
    agent_task.request_shutdown();
    agent_task.await.unwrap();

    // A new agent and a new memory backend on the same directory.
    let (agent, store) = workspace.agent_with_memory("second answer", 128_000);
    let (op_tx, mut event_rx, agent_task) = agent.start();
    let context_for = |session_id: &str| {
        let op_tx = op_tx.clone();
        let session_id = session_id.to_string();
        async move {
            let (reply_tx, reply_rx) = tokio::sync::oneshot::channel();
            op_tx
                .send(AgentOp::ContextReport {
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
    agent_task.request_shutdown();
    agent_task.await.unwrap();
}

/// `LoadSession` checks the transcript reads and republishes the gauge for
/// that conversation, so a frontend that switches sessions sees its size.
#[tokio::test]
async fn load_session_publishes_the_loaded_conversations_gauge() {
    let workspace = WorkspaceGuard::new("load-gauge");
    let (agent, store) = workspace.agent_with_memory("ok", 128_000);
    let id = "20260925-load-gauge";
    let long: Vec<Message> = (0..20)
        .map(|n| Message::user(format!("message {n} {}", "word ".repeat(40))))
        .collect();
    store
        .save_transcript(id, &long, "text-test-model", ".")
        .await
        .unwrap();
    let (op_tx, mut event_rx, agent_task) = agent.start();
    let Some(AgentEvent::ContextUsage {
        used_tokens: empty, ..
    }) = event_rx.recv().await
    else {
        panic!("the startup gauge comes first");
    };
    let (reply_tx, reply_rx) = tokio::sync::oneshot::channel();
    op_tx
        .send(AgentOp::LoadSession {
            session_id: id.into(),
            reply: reply_tx,
        })
        .await
        .unwrap();
    assert_eq!(reply_rx.await.unwrap(), Ok(None));
    let loaded = tokio::time::timeout(std::time::Duration::from_secs(5), async {
        loop {
            if let Some(AgentEvent::ContextUsage { used_tokens, .. }) = event_rx.recv().await {
                return used_tokens;
            }
        }
    })
    .await
    .unwrap();
    assert!(loaded > empty);
    agent_task.request_shutdown();
    agent_task.await.unwrap();
}

/// `LoadSession` is the one way every frontend opens a session, so it takes
/// an archived one out of the archive and the reply carries the words; a
/// session that is not archived replies with none.
#[tokio::test]
async fn load_session_restores_an_archived_session_and_says_so() {
    let workspace = WorkspaceGuard::new("load-restores");
    let (agent, store) = workspace.agent_with_memory("ok", 128_000);
    let id = "20260925-load-restores";
    store
        .save_transcript(
            id,
            &[Message::user("fix the bridge")],
            "text-test-model",
            ".",
        )
        .await
        .unwrap();
    let (op_tx, _event_rx, agent_task) = agent.start();
    let load = async |op_tx: &mpsc::Sender<AgentOp>| {
        let (reply_tx, reply_rx) = tokio::sync::oneshot::channel();
        op_tx
            .send(AgentOp::LoadSession {
                session_id: id.into(),
                reply: reply_tx,
            })
            .await
            .unwrap();
        reply_rx.await.unwrap()
    };
    assert_eq!(load(&op_tx).await, Ok(None));

    store.set_archived(id, true).await.unwrap();
    assert_eq!(
        load(&op_tx).await,
        Ok(Some("Restored fix the bridge".to_string()))
    );
    assert!(!store.session_meta(id).await.unwrap().archived);
    assert_eq!(load(&op_tx).await, Ok(None), "restored once");
    agent_task.request_shutdown();
    agent_task.await.unwrap();
}

/// Ops name their session, so one agent serves two conversations without
/// switching: each turn loads and saves only the session it names.
#[tokio::test]
async fn interleaved_sessions_keep_separate_transcripts() {
    let workspace = WorkspaceGuard::new("interleaved");
    let (agent, store) = workspace.agent_with_memory("an answer", 128_000);
    let (op_tx, mut event_rx, agent_task) = agent.start();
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
    agent_task.request_shutdown();
    agent_task.await.unwrap();
}

#[tokio::test]
async fn without_a_memory_capability_turns_run_but_nothing_is_saved() {
    let workspace = WorkspaceGuard::new("no-memory");
    let agent = test_agent_with_text_model_in("ok", 128_000, vec![workspace.path().to_path_buf()]);
    let (op_tx, mut event_rx, agent_task) = agent.start();
    let saved = chat_until_idle(&op_tx, &mut event_rx, "anything", "hello").await;
    assert!(saved.is_none(), "nothing can be saved");
    let (reply_tx, reply_rx) = tokio::sync::oneshot::channel();
    op_tx
        .send(AgentOp::LoadSession {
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
    agent_task.request_shutdown();
    agent_task.await.unwrap();
}

/// A turn with an empty session id runs but is neither loaded nor saved,
/// even with a memory capability loaded.
#[tokio::test]
async fn a_turn_without_a_session_id_is_not_saved() {
    let workspace = WorkspaceGuard::new("no-id");
    let (agent, store) = workspace.agent_with_memory("ok", 128_000);
    let (op_tx, mut event_rx, agent_task) = agent.start();
    let saved = chat_until_idle(&op_tx, &mut event_rx, "", "hello").await;
    assert!(saved.is_none());
    assert!(store.list_sessions(10).await.is_empty());
    agent_task.request_shutdown();
    agent_task.await.unwrap();
}

/// The agent holds no history between turns: the second turn's prefix comes
/// from session memory, so the saved transcript grows pair by pair and the
/// next-request estimate grows with it.
#[tokio::test]
async fn two_turns_on_one_agent_carry_history_through_the_store() {
    let workspace = WorkspaceGuard::new("two-turns");
    let (agent, store) = workspace.agent_with_memory("an answer", 128_000);
    let (op_tx, mut event_rx, agent_task) = agent.start();
    let id = reserve(&op_tx, workspace.path()).await;

    let mut used_after = Vec::new();
    for question in ["first question", "second question"] {
        let saved = chat_until_idle(&op_tx, &mut event_rx, &id, question).await;
        assert_eq!(saved.as_deref(), Some(id.as_str()));
        let (reply_tx, reply_rx) = tokio::sync::oneshot::channel();
        op_tx
            .send(AgentOp::ContextReport {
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
    agent_task.request_shutdown();
    agent_task.await.unwrap();
}

/// A headless frontend keeps naming the same id after `/clear` (an editor
/// thread's id is fixed). The clear deletes what is saved under it, so the
/// next turn starts from an empty conversation instead of reloading the old
/// one.
#[tokio::test]
async fn headless_clear_empties_the_named_session_before_its_next_turn() {
    let workspace = WorkspaceGuard::new("headless-clear");
    let (agent, store) = workspace.agent_with_memory("an answer", 128_000);
    let (op_tx, mut event_rx, agent_task) = agent.start();
    let id = reserve(&op_tx, workspace.path()).await;
    chat_until_idle(&op_tx, &mut event_rx, &id, "before clear").await;
    let layout = store.layout(&id).expect("valid id");
    assert!(
        workspace.path().join(&layout.root).exists(),
        "the first turn wrote session state to the workspace"
    );

    let (reply_tx, reply_rx) = tokio::sync::oneshot::channel();
    op_tx
        .send(AgentOp::Slash {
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
    agent_task.request_shutdown();
    agent_task.await.unwrap();
}

/// Fails its first request with a provider error, then answers every later
/// one with `"an answer"`.
struct FailsOnceModel {
    calls: std::sync::atomic::AtomicU32,
    /// The error the first call fails with.
    first_error: fn() -> model::ModelError,
}

fn server_went_away() -> model::ModelError {
    model::ModelError::stream(
        model::StreamErrorKind::Provider,
        "the model server went away",
        false,
    )
}

#[async_trait::async_trait]
impl model::Model for FailsOnceModel {
    #[expect(
        clippy::unnecessary_literal_bound,
        reason = "the trait method returns &str, and this type's name is a fixed literal"
    )]
    fn name(&self) -> &str {
        "fails-once-model"
    }

    async fn complete(
        &self,
        _req: model::CompletionRequest,
    ) -> Result<model::CompletionResponse, model::ModelError> {
        Err(model::ModelError::stream(
            model::StreamErrorKind::Provider,
            "unused in this test",
            false,
        ))
    }

    fn stream(&self, _req: model::CompletionRequest) -> model::BoxStream {
        if self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0 {
            return Box::pin(futures::stream::iter(vec![Err((self.first_error)())]));
        }
        Box::pin(futures::stream::iter(vec![
            Ok(model::StreamEvent::TextDelta("an answer".to_string())),
            Ok(model::StreamEvent::Done {
                usage: model::Usage::default(),
                stop: Some(model::StopReason::EndTurn),
            }),
        ]))
    }
}

/// Wait for the turn in flight to reach `TurnIdle`, returning its events.
async fn until_idle(event_rx: &mut mpsc::Receiver<AgentEvent>) -> Vec<AgentEvent> {
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        let mut events = Vec::new();
        loop {
            match event_rx.recv().await {
                Some(AgentEvent::TurnIdle) => return events,
                Some(event) => events.push(event),
                None => panic!("agent closed early"),
            }
        }
    })
    .await
    .expect("the turn settles")
}

/// A failed run is saved like a cancelled one, its question and a marker, so
/// `/retry` (`AgentOp::Retry`) can run that question again, as a turn like
/// any other.
#[tokio::test]
async fn a_failed_turn_keeps_its_question_and_retry_runs_it_again() {
    let workspace = WorkspaceGuard::new("retry-after-error");
    let memory = workspace.memory();
    let store = memory.handle();
    let agent = test_agent_with_model_and_capabilities(
        Arc::new(FailsOnceModel {
            calls: std::sync::atomic::AtomicU32::new(0),
            first_error: server_went_away,
        }),
        vec![workspace.path().to_path_buf()],
        vec![memory],
    );
    let (op_tx, mut event_rx, agent_task) = agent.start();
    let id = reserve(&op_tx, workspace.path()).await;

    op_tx
        .send(AgentOp::Chat {
            session_id: id.clone(),
            text: "the question".to_string(),
            images: Vec::new(),
        })
        .await
        .unwrap();
    let events = until_idle(&mut event_rx).await;
    assert!(
        events.iter().any(|event| matches!(
            event,
            AgentEvent::Error { source: AgentErrorSource::Run, message } if message.contains("went away")
        )),
        "{events:?}"
    );
    let texts =
        |saved: Vec<Message>| -> Vec<String> { saved.iter().map(Message::text_content).collect() };
    let saved = texts(store.load_transcript(&id).await.unwrap());
    assert_eq!(saved.len(), 2, "{saved:?}");
    assert_eq!(saved[0], "the question");
    assert!(saved[1].starts_with("<turn_errored>"), "{saved:?}");

    op_tx
        .send(AgentOp::Retry {
            session_id: id.clone(),
        })
        .await
        .unwrap();
    let events = until_idle(&mut event_rx).await;
    assert!(
        events
            .iter()
            .any(|event| matches!(event, AgentEvent::TextDelta { data } if data == "an answer")),
        "{events:?}"
    );
    assert!(
        events.iter().any(
            |event| matches!(event, AgentEvent::SessionSaved { session_id } if *session_id == id)
        ),
        "{events:?}"
    );
    let saved = texts(store.load_transcript(&id).await.unwrap());
    assert_eq!(saved.len(), 4, "{saved:?}");
    assert_eq!(saved[2], "the question", "the question is asked again");
    assert_eq!(saved[3], "an answer");
    agent_task.request_shutdown();
    agent_task.await.unwrap();
}

/// With no question saved, `/retry` ends at once: an error, then idle.
#[tokio::test]
async fn retry_with_nothing_to_retry_ends_with_an_error() {
    let workspace = WorkspaceGuard::new("retry-nothing");
    let (agent, _store) = workspace.agent_with_memory("an answer", 128_000);
    let (op_tx, mut event_rx, agent_task) = agent.start();
    let id = reserve(&op_tx, workspace.path()).await;

    op_tx.send(AgentOp::Retry { session_id: id }).await.unwrap();
    let events = until_idle(&mut event_rx).await;
    assert!(
        events.iter().any(|event| matches!(
            event,
            AgentEvent::Error { source: AgentErrorSource::Agent, message }
                if message.starts_with("Nothing to retry")
        )),
        "{events:?}"
    );
    agent_task.request_shutdown();
    agent_task.await.unwrap();
}

/// A server out of memory ends the turn with its own source and the server's
/// words as the message (not "model: …"), and is saved like any failed run
/// so the next message or `/retry` can pick it up.
#[tokio::test]
async fn a_server_out_of_memory_fails_the_turn_with_the_servers_words() {
    fn out_of_memory() -> model::ModelError {
        model::ModelError::ServerOutOfMemory {
            status: 507,
            message: "Model does not fit under the dynamic memory ceiling".into(),
        }
    }
    let workspace = WorkspaceGuard::new("out-of-memory");
    let memory = workspace.memory();
    let store = memory.handle();
    let agent = test_agent_with_model_and_capabilities(
        Arc::new(FailsOnceModel {
            calls: std::sync::atomic::AtomicU32::new(0),
            first_error: out_of_memory,
        }),
        vec![workspace.path().to_path_buf()],
        vec![memory],
    );
    let (op_tx, mut event_rx, agent_task) = agent.start();
    let id = reserve(&op_tx, workspace.path()).await;

    op_tx
        .send(AgentOp::Chat {
            session_id: id.clone(),
            text: "the question".to_string(),
            images: Vec::new(),
        })
        .await
        .unwrap();
    let events = until_idle(&mut event_rx).await;
    assert!(
        events.iter().any(|event| matches!(
            event,
            AgentEvent::Error { source: AgentErrorSource::OutOfMemory, message }
                if message == "Model does not fit under the dynamic memory ceiling"
        )),
        "{events:?}"
    );
    let saved = store.load_transcript(&id).await.unwrap();
    assert_eq!(saved.len(), 2, "saved like a failed run: {saved:?}");
    agent_task.request_shutdown();
    agent_task.await.unwrap();
}

/// Open `session_id` through the agent, the way a frontend's `/resume` does.
async fn load(op_tx: &mpsc::Sender<AgentOp>, session_id: &str) -> Result<Option<String>, String> {
    let (reply, answer) = tokio::sync::oneshot::channel();
    op_tx
        .send(AgentOp::LoadSession {
            session_id: session_id.to_string(),
            reply,
        })
        .await
        .unwrap();
    answer.await.unwrap()
}

fn busy(result: &Result<bool, capabilities_core::MemoryError>) -> bool {
    matches!(result, Err(capabilities_core::MemoryError::Busy(_)))
}

/// One agent writes a session (`docs/design/sessions.md`, "One agent writes a
/// session"): the agent holds one lock, the session it last reserved, opened
/// or ran a turn in, and a session another lulu process holds is neither
/// opened nor run here, in one set of words.
#[tokio::test]
async fn a_session_open_elsewhere_is_neither_opened_nor_run_and_moving_on_lets_go() {
    let workspace = WorkspaceGuard::new("writer-lock");
    let (agent, _store) = workspace.agent_with_memory("finished", 128_000);
    // Another lulu process on the same store.
    let other = workspace.memory().handle();
    let (op_tx, mut event_rx, agent_task) = agent.start();
    let first = reserve(&op_tx, workspace.path()).await;
    assert!(chat_until_idle(&op_tx, &mut event_rx, &first, "one")
        .await
        .is_some());
    assert!(
        busy(&other.hold_session(&first).await),
        "the agent holds it"
    );

    // Reserving another moves the lock: the first is free.
    let second = reserve(&op_tx, workspace.path()).await;
    chat_until_idle(&op_tx, &mut event_rx, &second, "two").await;
    assert_eq!(other.hold_session(&first).await, Ok(true));
    other.let_go_sessions(None);

    // Opening the first moves it back.
    assert_eq!(load(&op_tx, &first).await, Ok(None));
    assert!(busy(&other.hold_session(&first).await));
    assert_eq!(other.hold_session(&second).await, Ok(true));

    // The second is open elsewhere now: not opened, not run, and the agent
    // keeps the first.
    assert_eq!(
        load(&op_tx, &second).await,
        Err(crate::present::session_open_elsewhere().to_string())
    );
    op_tx
        .send(AgentOp::Chat {
            session_id: second.clone(),
            text: "two".to_string(),
            images: Vec::new(),
        })
        .await
        .unwrap();
    let events = until_idle(&mut event_rx).await;
    assert!(
        events.iter().any(|event| matches!(
            event,
            AgentEvent::Error { source: AgentErrorSource::Agent, message }
                if message == crate::present::session_open_elsewhere()
        )),
        "{events:?}"
    );
    assert!(busy(&other.hold_session(&first).await));

    // A new session lets go of every lock the agent held.
    op_tx.send(AgentOp::NewSession).await.unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        while !matches!(event_rx.recv().await, Some(AgentEvent::SessionCleared)) {}
    })
    .await
    .expect("the session is cleared");
    assert_eq!(other.hold_session(&first).await, Ok(true));
    agent_task.request_shutdown();
    agent_task.await.unwrap();
}

/// ACP's one agent serves several threads: the lock moves with the thread a
/// turn runs in, a second memory can open the thread it moved off, and an
/// archived thread is let go once the next id is taken. A `ResetSession`
/// takes and lets go of nothing.
#[tokio::test]
async fn the_lock_moves_with_the_thread_a_turn_runs_in() {
    let workspace = WorkspaceGuard::new("lock-moves");
    let (agent, store) = workspace.agent_with_memory("finished", 128_000);
    let other = workspace.memory().handle();
    let (op_tx, mut event_rx, agent_task) = agent.start();
    let left = reserve(&op_tx, workspace.path()).await;
    chat_until_idle(&op_tx, &mut event_rx, &left, "left one").await;
    let right = reserve(&op_tx, workspace.path()).await;
    chat_until_idle(&op_tx, &mut event_rx, &right, "right one").await;

    for (turn, (now, before)) in [(&left, &right), (&right, &left), (&left, &right)]
        .into_iter()
        .enumerate()
    {
        chat_until_idle(&op_tx, &mut event_rx, now, &format!("turn {turn}")).await;
        assert!(busy(&other.hold_session(now).await), "turn {turn} holds it");
        // The thread it moved off opens in another process, and is let go.
        assert_eq!(other.hold_session(before).await, Ok(true));
        other.let_go_sessions(None);
    }

    // A boundary for the thread the agent left takes nothing back.
    let (reply, answer) = tokio::sync::oneshot::channel();
    op_tx
        .send(AgentOp::ResetSession {
            session_id: right.clone(),
            reply,
        })
        .await
        .unwrap();
    answer.await.unwrap();
    assert!(busy(&other.hold_session(&left).await), "still the left one");
    assert_eq!(other.hold_session(&right).await, Ok(true));
    other.let_go_sessions(None);

    // `/archive` in the left thread: the archive mark, then the thread's
    // next id. Taking it lets go of the archived session.
    assert!(matches!(
        crate::sessions::archive(store.as_ref(), &left, true, false).await,
        crate::sessions::Outcome::Archived(_)
    ));
    assert!(busy(&other.hold_session(&left).await));
    let next = reserve(&op_tx, workspace.path()).await;
    assert_eq!(other.hold_session(&left).await, Ok(true));
    assert!(busy(&other.hold_session(&next).await));
    agent_task.request_shutdown();
    agent_task.await.unwrap();
}
