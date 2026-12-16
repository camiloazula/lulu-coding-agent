//! Session turn tests of a failed turn: kept for `/retry`, and a server out of memory.

use super::*;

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
        _request: model::CompletionRequest,
    ) -> Result<model::CompletionResponse, model::ModelError> {
        Err(model::ModelError::stream(
            model::StreamErrorKind::Provider,
            "unused in this test",
            false,
        ))
    }

    fn stream(&self, _request: model::CompletionRequest) -> model::BoxStream {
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

/// A failed run is saved like a cancelled one, its question and a marker, so
/// `/retry` (`AgentOp::Retry`) can run that question again, as a turn like
/// any other.
#[tokio::test]
async fn a_failed_turn_keeps_its_question_and_retry_runs_it_again() {
    let workspace = WorkspaceGuard::new("retry-after-error");
    let memory = workspace.memory();
    let store = memory.session_memory();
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
    let store = memory.session_memory();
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
