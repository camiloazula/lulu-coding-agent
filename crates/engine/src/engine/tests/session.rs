#![allow(dead_code)]

use super::*;

#[test]
fn new_session_id_caps_and_sanitizes_project_slug() {
    let path =
        std::path::Path::new("/tmp/a very-long-project-name-that-would-overflow-a-path-component");
    let id = new_session_id(path);
    let slug = id.splitn(3, '-').nth(2).unwrap();
    assert!(slug.len() <= 24);
    assert!(id
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || b"-_".contains(&byte)));

    let prefixed = new_session_id(std::path::Path::new(
        "/tmp/........................still-a-project",
    ));
    assert!(prefixed.ends_with("-still-a-project"));
}

// A real bundle built offline: `build_agent` only constructs a provider
// client (no network) and discovers the built-in capabilities, so this is
// a fast, deterministic way to get an `Engine` for the busy-op tests.
fn test_engine() -> Engine {
    let bundle = build_agent(build_main_agent_options(
        "openai:test-model".into(),
        config::Config::default(),
        None,
    ));
    Engine::new(bundle)
}

/// An engine whose model reports the given context window — set via the
/// per-model `context_window` config (there's no runtime override anymore).
fn test_engine_with_window(window: usize) -> Engine {
    test_engine_with_window_and_registry(window, None)
}

fn test_engine_with_window_and_registry(
    window: usize,
    registry: Option<Arc<capabilities_core::Registry>>,
) -> Engine {
    let mut cfg = config::Config::default();
    cfg.set_model_settings(
        "openai:test-model",
        model::ModelSettings {
            context_window: Some(window),
            ..model::ModelSettings::default()
        },
    );
    let mut opts = build_main_agent_options("openai:test-model".into(), cfg, None);
    opts.registry = registry;
    let bundle = build_agent(opts);
    Engine::new(bundle)
}

struct TextModel {
    text: String,
    context_window: usize,
}

#[async_trait::async_trait]
impl model::Model for TextModel {
    #[allow(clippy::unnecessary_literal_bound)]
    fn name(&self) -> &str {
        "text-test-model"
    }

    fn context_window_tokens(&self) -> usize {
        self.context_window
    }

    async fn complete(
        &self,
        _req: model::CompletionRequest,
    ) -> Result<model::CompletionResponse, model::ModelError> {
        Ok(model::CompletionResponse {
            message: Message::assistant_text(self.text.clone()),
            usage: model::Usage::default(),
            stop_reason: model::StopReason::EndTurn,
        })
    }

    fn stream(&self, _req: model::CompletionRequest) -> model::BoxStream {
        let events = vec![
            Ok(model::StreamEvent::TextDelta(self.text.clone())),
            Ok(model::StreamEvent::Done {
                usage: model::Usage::default(),
                stop: Some(model::StopReason::EndTurn),
            }),
        ];
        Box::pin(futures::stream::iter(events))
    }
}

struct ResetCountingCap {
    resets: Arc<std::sync::atomic::AtomicUsize>,
}

impl capabilities_core::Capability for ResetCountingCap {
    fn name(&self) -> &'static str {
        "reset-counting"
    }
    fn reset_session(&self) {
        self.resets
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }
}

fn test_engine_with_text_model(text: impl Into<String>, context_window: usize) -> Engine {
    let model = Arc::new(TextModel {
        text: text.into(),
        context_window,
    });
    let agent = Arc::new(
        agent::Agent::<agent::CapabilityContext, String>::builder()
            .model_arc(model)
            .system_prompt("sys")
            .build(),
    );
    Engine::new(AgentBundle {
        agent,
        config: Arc::new(config::Config::default()),
        model_name: "text-test-model".into(),
        registry: None,
    })
}

struct WorkspaceGuard {
    _lock: tokio::sync::OwnedMutexGuard<()>,
    old: Vec<std::path::PathBuf>,
    root: std::path::PathBuf,
}

impl WorkspaceGuard {
    async fn new(label: &str) -> Self {
        static WORKSPACE_LOCK: std::sync::OnceLock<Arc<tokio::sync::Mutex<()>>> =
            std::sync::OnceLock::new();
        let lock = WORKSPACE_LOCK
            .get_or_init(|| Arc::new(tokio::sync::Mutex::new(())))
            .clone()
            .lock_owned()
            .await;
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::SystemTime::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let root = std::env::temp_dir().join(format!(
            "lulu-engine-{label}-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&root).expect("create temp workspace");
        let old = capabilities_core::workspace_dirs();
        capabilities_core::set_workspace_dirs(vec![root.clone()]);
        Self {
            _lock: lock,
            old,
            root,
        }
    }

    fn path(&self) -> &std::path::Path {
        &self.root
    }
}

impl Drop for WorkspaceGuard {
    fn drop(&mut self) {
        capabilities_core::set_workspace_dirs(self.old.clone());
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

#[tokio::test]
async fn record_and_persist_spills_oversized_assistant_answer() {
    let workspace = WorkspaceGuard::new("spill").await;
    let session_id = "20260702-f4-spill";
    let mut engine = test_engine_with_text_model("", 4_096);
    engine.session_id = Some(session_id.into());
    let huge = format!("# Big answer\n{}", "detail ".repeat(3_000));

    let (_op_tx, mut op_rx) = mpsc::channel::<EngineOp>(4);
    let (event_tx, _event_rx) = mpsc::channel::<EngineEvent>(16);
    let span = tracing::info_span!("test.turn");
    let flow = engine
        .record_and_persist(
            TurnOutcome {
                output: huge.clone(),
                usage: model::Usage::default(),
            },
            "expanded user",
            Vec::new(),
            workspace.path(),
            &span,
            &mut op_rx,
            &event_tx,
        )
        .await;

    assert!(matches!(flow, TurnFlow::Continue));
    let durable = engine.messages[1].text_content();
    assert!(durable.starts_with("# Big answer"));
    assert!(durable.contains(".lulu/sessions/20260702-f4-spill/artifacts/answer-"));
    assert!(
        durable.chars().count() < huge.chars().count(),
        "durable response should be the spill view, not the full answer"
    );

    let saved = sessions::load_session(session_id)
        .await
        .expect("saved session should load");
    assert_eq!(saved[1].text_content(), durable);
    let _ = sessions::delete_session(session_id).await;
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
            .build(),
    );
    let engine = Engine::new(AgentBundle {
        agent,
        config: Arc::new(config::Config::default()),
        model_name: "text-test-model".into(),
        registry: None,
    });
    let (op_tx, op_rx) = mpsc::channel::<EngineOp>(4);
    let (event_tx, mut event_rx) = mpsc::channel::<EngineEvent>(4);
    let handle = tokio::spawn(engine.run(op_rx, event_tx));

    op_tx.send(EngineOp::NewSession).await.unwrap();
    assert!(matches!(
        event_rx.recv().await,
        Some(EngineEvent::SessionCleared)
    ));
    op_tx.send(EngineOp::Shutdown).await.unwrap();
    handle.await.unwrap();

    assert_eq!(resets.load(std::sync::atomic::Ordering::SeqCst), 1);
}

#[test]
fn reset_capability_session_state_clears_store() {
    let mut engine = test_engine();
    engine
        .session_state
        .set("test-cap", "value", "session value".to_string());
    assert!(engine
        .session_state
        .get::<String>("test-cap", "value")
        .is_some());

    engine.reset_capability_session_state();

    assert!(engine
        .session_state
        .get::<String>("test-cap", "value")
        .is_none());
}

#[tokio::test]
async fn load_session_resets_capability_session_state() {
    let session_id = "20260702-f14-load-reset";
    sessions::save_session(&[], "text-test-model", ".", Some(session_id))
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
            .capabilities(vec![cap])
            .build(),
    );
    let engine = Engine::new(AgentBundle {
        agent,
        config: Arc::new(config::Config::default()),
        model_name: "text-test-model".into(),
        registry: None,
    });
    let (op_tx, op_rx) = mpsc::channel::<EngineOp>(4);
    let (event_tx, _event_rx) = mpsc::channel::<EngineEvent>(4);
    let handle = tokio::spawn(engine.run(op_rx, event_tx));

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

    assert_eq!(resets.load(std::sync::atomic::Ordering::SeqCst), 1);
    let _ = sessions::delete_session(session_id).await;
}

#[tokio::test]
async fn chat_turn_persists_expanded_at_file_text() {
    let workspace = WorkspaceGuard::new("at-file").await;
    std::fs::write(workspace.path().join("note.txt"), "EXPANDED_NOTE_CONTENT")
        .expect("write @ file");
    let mut engine = test_engine_with_text_model("ok", 128_000);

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
    let persisted_user = engine.messages[0].text_content();
    assert!(persisted_user.contains("[file: note.txt]"));
    assert!(persisted_user.contains("EXPANDED_NOTE_CONTENT"));
    assert_ne!(persisted_user, "please inspect @note.txt");
    if let Some(id) = engine.session_id.clone() {
        let _ = sessions::delete_session(&id).await;
    }
}
