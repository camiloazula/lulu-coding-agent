//! Session tests of what a boundary's source is, and when context usage is refreshed.

use capabilities_core::{Hooks, RecoverPoisonedLock};

use super::*;

/// A capability that records the source of every boundary it is told of.
struct SourceLogCap(Arc<Mutex<Vec<SessionSource>>>);

#[async_trait::async_trait]
impl capabilities_core::Capability for SourceLogCap {
    fn name(&self) -> &'static str {
        "source-log"
    }
    fn hooks(&self) -> Hooks<'_> {
        Hooks {
            lifecycle: Some(self),
            ..Hooks::none()
        }
    }
}

#[async_trait::async_trait]
impl capabilities_core::Lifecycle for SourceLogCap {
    async fn reset_session(&self, source: SessionSource) {
        self.0.lock().recover_poisoned().push(source);
    }
}

#[tokio::test]
async fn only_loading_a_session_is_a_resume_boundary() {
    let workspace = WorkspaceGuard::new("session-source");
    let sources = Arc::new(Mutex::new(Vec::new()));
    let memory = workspace.memory();
    memory
        .handle()
        .save_transcript(
            "20260926-saved",
            &[Message::user("hi")],
            "text-test-model",
            ".",
        )
        .await
        .unwrap();
    let agent = test_agent_with_text_model_and_capabilities(
        "ok",
        8_192,
        vec![workspace.path().to_path_buf()],
        vec![memory, Arc::new(SourceLogCap(sources.clone()))],
    );
    let (op_tx, mut event_rx, agent_task) = agent.start();

    let (reply, loaded) = tokio::sync::oneshot::channel();
    op_tx
        .send(AgentOp::LoadSession {
            session_id: "20260926-saved".to_string(),
            reply,
        })
        .await
        .unwrap();
    loaded.await.unwrap().expect("the session loads");
    op_tx.send(AgentOp::NewSession).await.unwrap();
    let (reply, reset) = tokio::sync::oneshot::channel();
    op_tx
        .send(AgentOp::ResetSession {
            session_id: "20260926-saved".to_string(),
            reply,
        })
        .await
        .unwrap();
    reset.await.unwrap();
    op_tx.send(AgentOp::Shutdown).await.unwrap();
    while event_rx.recv().await.is_some() {}
    agent_task.await.unwrap();

    assert_eq!(
        *sources.lock().recover_poisoned(),
        vec![
            SessionSource::New,
            SessionSource::Resume,
            SessionSource::New,
            SessionSource::New
        ],
        "the agent starting, a load, a new session, a reset"
    );
}

#[tokio::test]
async fn only_current_model_metadata_completion_refreshes_context_usage() {
    let agent = test_agent_with_text_model("ok", 32_768);
    let (op_tx, mut event_rx, agent_task) = agent.start();

    let initial = event_rx
        .recv()
        .await
        .expect("startup usage should be emitted");
    assert!(matches!(
        initial,
        AgentEvent::ContextUsage {
            window_tokens: 32_768,
            ..
        }
    ));

    op_tx
        .send(AgentOp::ModelMetadataReady {
            generation: 0,
            session_id: String::new(),
        })
        .await
        .unwrap();
    op_tx
        .send(AgentOp::ModelMetadataReady {
            generation: 1,
            session_id: String::new(),
        })
        .await
        .unwrap();

    let event = tokio::time::timeout(std::time::Duration::from_secs(1), event_rx.recv())
        .await
        .expect("current metadata completion should refresh usage")
        .expect("agent event channel should remain open");
    assert!(matches!(
        event,
        AgentEvent::ContextUsage {
            window_tokens: 32_768,
            ..
        }
    ));
    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(25), event_rx.recv())
            .await
            .is_err(),
        "stale metadata completion must not emit a second refresh"
    );

    op_tx.send(AgentOp::Shutdown).await.unwrap();
    agent_task.await.unwrap();
}
