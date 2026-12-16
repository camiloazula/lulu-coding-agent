//! Session turn tests of the ends of a turn: for each way a turn ends, the
//! events a frontend sees once the run is over, in order, and what the store
//! holds afterwards.

use super::*;

/// What the model does with every request.
#[derive(Clone, Copy)]
enum Plays {
    /// Fails it with this error.
    Fails(fn() -> model::ModelError),
    /// Never answers.
    Waits,
    /// Panics, which ends the turn's task.
    Panics,
}

struct PlayingModel(Plays);

#[async_trait::async_trait]
impl model::Model for PlayingModel {
    #[expect(
        clippy::unnecessary_literal_bound,
        reason = "the trait method returns &str, and this type's name is a fixed literal"
    )]
    fn name(&self) -> &str {
        "playing-model"
    }

    async fn complete(
        &self,
        _request: model::CompletionRequest,
    ) -> Result<model::CompletionResponse, model::ModelError> {
        std::future::pending().await
    }

    fn stream(&self, _request: model::CompletionRequest) -> model::BoxStream {
        match self.0 {
            Plays::Fails(error) => Box::pin(futures::stream::iter(vec![Err(error())])),
            Plays::Waits => Box::pin(futures::stream::pending()),
            Plays::Panics => panic!("the model panicked"),
        }
    }
}

fn server_went_away() -> model::ModelError {
    model::ModelError::stream(
        model::StreamErrorKind::Provider,
        "the model server went away",
        false,
    )
}

fn out_of_memory() -> model::ModelError {
    model::ModelError::ServerOutOfMemory {
        status: 507,
        message: "Model does not fit under the dynamic memory ceiling".into(),
    }
}

/// An agent over `workspace`'s memory whose model `plays`, started, with a
/// handle on its store.
struct Ends {
    op_tx: mpsc::Sender<AgentOp>,
    event_rx: mpsc::Receiver<AgentEvent>,
    task: AgentTask,
    store: Arc<dyn capabilities_core::SessionMemory>,
}

impl Ends {
    fn start(workspace: &WorkspaceGuard, plays: Plays) -> Self {
        let memory = workspace.memory();
        let store = memory.session_memory();
        let agent = test_agent_with_model_and_capabilities(
            Arc::new(PlayingModel(plays)),
            vec![workspace.path().to_path_buf()],
            vec![memory],
        );
        let (op_tx, event_rx, task) = agent.start();
        Self {
            op_tx,
            event_rx,
            task,
            store,
        }
    }

    async fn chat(&self, session_id: &str) {
        self.op_tx
            .send(AgentOp::Chat {
                session_id: session_id.to_string(),
                text: "the question".to_string(),
                images: Vec::new(),
            })
            .await
            .unwrap();
    }

    /// Wait for the run's first request to start.
    async fn until_the_request(&mut self) {
        tokio::time::timeout(std::time::Duration::from_secs(30), async {
            while !matches!(
                self.event_rx.recv().await,
                Some(AgentEvent::RequestStart { .. })
            ) {}
        })
        .await
        .expect("the request starts");
    }

    /// The turn's events through its `TurnIdle`, that one included.
    async fn until_idle(&mut self) -> Vec<AgentEvent> {
        let mut events = until_idle(&mut self.event_rx).await;
        events.push(AgentEvent::TurnIdle);
        events
    }

    /// What the store holds under `session_id`, as `(text, run id)`.
    async fn saved(&self, session_id: &str) -> Vec<(String, Option<String>)> {
        match self.store.load_transcript(session_id).await {
            Ok(saved) => saved
                .iter()
                .map(|message| {
                    (
                        message.text_content(),
                        message.run_id.as_deref().map(str::to_string),
                    )
                })
                .collect(),
            Err(capabilities_core::MemoryError::NotFound(_)) => Vec::new(),
            Err(error) => panic!("the store reads: {error}"),
        }
    }

    async fn shut_down(self) {
        self.task.request_shutdown();
        self.task.await.unwrap();
    }
}

/// The last `n` events, each as one line: its kind, and for an error its
/// source and words.
fn last(events: &[AgentEvent], n: usize) -> Vec<String> {
    events[events.len().saturating_sub(n)..]
        .iter()
        .map(|event| match event {
            AgentEvent::Error { message, source } => format!("Error {source:?}: {message}"),
            AgentEvent::ContextUsage { .. } => "ContextUsage".to_string(),
            AgentEvent::SessionSaved { .. } => "SessionSaved".to_string(),
            AgentEvent::TurnIdle => "TurnIdle".to_string(),
            other => format!("{other:?}"),
        })
        .collect()
}

fn saved_nothing(events: &[AgentEvent]) -> bool {
    !events
        .iter()
        .any(|event| matches!(event, AgentEvent::SessionSaved { .. }))
}

/// A turn recorded unfinished: the question, then `marker`, under one run.
fn recorded_with(saved: &[(String, Option<String>)], marker: &str) {
    assert_eq!(saved.len(), 2, "{saved:?}");
    assert_eq!(saved[0].0, "the question");
    assert!(saved[1].0.starts_with(marker), "{saved:?}");
    assert!(saved[0].1.is_some(), "{saved:?}");
    assert_eq!(saved[0].1, saved[1].1, "one run: {saved:?}");
}

/// A session another lulu process holds is not run: the error says so in
/// its own words, then the turn is idle, and nothing is recorded.
#[tokio::test]
async fn a_session_open_elsewhere_ends_on_its_words_and_records_nothing() {
    let workspace = WorkspaceGuard::new("ends-elsewhere");
    let mut ends = Ends::start(&workspace, Plays::Waits);
    let other = workspace.memory().session_memory();
    let id = other
        .reserve_session_id(workspace.path())
        .await
        .expect("the other process reserves an id");

    ends.chat(&id).await;
    let events = ends.until_idle().await;

    let words = crate::present::session_open_elsewhere();
    assert_eq!(
        last(&events, 2),
        [format!("Error Agent: {words}"), "TurnIdle".to_string()],
        "{events:?}"
    );
    assert!(saved_nothing(&events), "{events:?}");
    assert!(ends.saved(&id).await.is_empty());
    ends.shut_down().await;
}

/// A conversation that cannot be loaded ends the turn on the load's error,
/// then idle, and nothing is recorded over it.
#[tokio::test]
async fn a_conversation_that_cannot_be_loaded_ends_on_the_error_and_records_nothing() {
    let workspace = WorkspaceGuard::new("ends-unloadable");
    let mut ends = Ends::start(&workspace, Plays::Waits);

    ends.chat("../escape").await;
    let events = ends.until_idle().await;

    assert_eq!(
        last(&events, 2),
        [
            "Error Agent: failed to load the conversation: invalid session id: ../escape",
            "TurnIdle"
        ],
        "{events:?}"
    );
    assert!(saved_nothing(&events), "{events:?}");
    ends.shut_down().await;
}

/// A server out of memory: the turn is recorded unfinished (the gauge, the
/// save), then the error in the server's words, then idle.
#[tokio::test]
async fn a_server_out_of_memory_is_recorded_then_ends_on_its_words() {
    let workspace = WorkspaceGuard::new("ends-out-of-memory");
    let mut ends = Ends::start(&workspace, Plays::Fails(out_of_memory));
    let id = reserve(&ends.op_tx, workspace.path()).await;

    ends.chat(&id).await;
    let events = ends.until_idle().await;

    assert_eq!(
        last(&events, 4),
        [
            "ContextUsage",
            "SessionSaved",
            "Error OutOfMemory: Model does not fit under the dynamic memory ceiling",
            "TurnIdle"
        ],
        "{events:?}"
    );
    recorded_with(&ends.saved(&id).await, "<turn_errored>");
    ends.shut_down().await;
}

/// A run that failed: recorded unfinished, then the run's error, then idle.
#[tokio::test]
async fn a_failed_run_is_recorded_then_ends_on_its_error() {
    let workspace = WorkspaceGuard::new("ends-failed");
    let mut ends = Ends::start(&workspace, Plays::Fails(server_went_away));
    let id = reserve(&ends.op_tx, workspace.path()).await;

    ends.chat(&id).await;
    let events = ends.until_idle().await;

    assert_eq!(
        last(&events, 4),
        [
            "ContextUsage",
            "SessionSaved",
            "Error Run: model: stream error: the model server went away",
            "TurnIdle"
        ],
        "{events:?}"
    );
    recorded_with(&ends.saved(&id).await, "<turn_errored>");
    ends.shut_down().await;
}

/// A turn the person stopped: recorded unfinished with a cancelled marker,
/// then a `Cancel` error, then idle.
#[tokio::test]
async fn a_stopped_turn_is_recorded_then_ends_cancelled() {
    let workspace = WorkspaceGuard::new("ends-stopped");
    let mut ends = Ends::start(&workspace, Plays::Waits);
    let id = reserve(&ends.op_tx, workspace.path()).await;

    ends.chat(&id).await;
    ends.until_the_request().await;
    ends.op_tx.send(AgentOp::Cancel).await.unwrap();
    let events = ends.until_idle().await;

    assert_eq!(
        last(&events, 4),
        [
            "ContextUsage",
            "SessionSaved",
            "Error Cancel: Cancelled",
            "TurnIdle"
        ],
        "{events:?}"
    );
    recorded_with(&ends.saved(&id).await, "<turn_cancelled>");
    ends.shut_down().await;
}

/// A turn whose task panicked keeps the conversation as it was: the error
/// says so, then idle, and nothing is recorded.
#[tokio::test]
async fn a_panicked_turn_ends_on_an_internal_error_and_records_nothing() {
    let workspace = WorkspaceGuard::new("ends-panicked");
    let mut ends = Ends::start(&workspace, Plays::Panics);
    let id = reserve(&ends.op_tx, workspace.path()).await;

    ends.chat(&id).await;
    let events = ends.until_idle().await;

    assert_eq!(
        last(&events, 2),
        [
            "Error Agent: The turn was aborted by an internal error. Your conversation history \
             is intact.",
            "TurnIdle"
        ],
        "{events:?}"
    );
    assert!(saved_nothing(&events), "{events:?}");
    assert!(ends.saved(&id).await.is_empty());
    ends.shut_down().await;
}

/// A `Shutdown` that arrives mid-turn ends the op loop: the turn sends no
/// end of its own and records nothing, and the agent's task ends.
#[tokio::test]
async fn a_shutdown_mid_turn_ends_the_op_loop_with_no_end_of_the_turn() {
    let workspace = WorkspaceGuard::new("ends-shutdown");
    let mut ends = Ends::start(&workspace, Plays::Waits);
    let id = reserve(&ends.op_tx, workspace.path()).await;

    ends.chat(&id).await;
    ends.until_the_request().await;
    ends.op_tx.send(AgentOp::Shutdown).await.unwrap();
    let after = tokio::time::timeout(std::time::Duration::from_secs(30), async {
        let mut after = Vec::new();
        while let Some(event) = ends.event_rx.recv().await {
            after.push(event);
        }
        after
    })
    .await
    .expect("the agent closes its events");

    assert!(
        !after.iter().any(|event| matches!(
            event,
            AgentEvent::Error { .. } | AgentEvent::TurnIdle | AgentEvent::SessionSaved { .. }
        )),
        "{after:?}"
    );
    assert!(ends.saved(&id).await.is_empty());
    tokio::time::timeout(std::time::Duration::from_secs(30), ends.task)
        .await
        .expect("the agent's task ends")
        .unwrap();
}
