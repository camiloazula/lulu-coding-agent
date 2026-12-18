//! The ops a frontend reaches the session's write record with
//! (`WorkingSet`, `FileSides`, `RevertChange`).

use super::*;
use crate::RevertError;
use capability_io::LocalIo;
use serde_json::json;

struct Workspace {
    dir: tempfile::TempDir,
    io: LocalIo,
}

impl Workspace {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let io = LocalIo::with_workspace(vec![dir.path().to_path_buf()])
            .unwrap()
            .without_sandbox();
        Self { dir, io }
    }

    /// An agent with the real io and permission capabilities.
    fn agent(&self) -> Agent {
        test_agent_with_capabilities(vec![
            Arc::new(self.io.clone()),
            capability_permission::register(),
        ])
    }

    /// The session's tool call `name`, as the run loop would make it.
    async fn tool(
        &self,
        ctx: &capabilities_core::CapabilityContext,
        name: &str,
        args: serde_json::Value,
    ) {
        let tools = capabilities_core::Capability::tools(&self.io);
        let tool = tools.iter().find(|tool| tool.def.name == name).unwrap();
        (tool.handler)(ctx.clone(), args).await.unwrap();
    }

    fn text(&self, name: &str) -> Option<String> {
        std::fs::read_to_string(self.dir.path().join(name)).ok()
    }
}

#[tokio::test]
async fn the_record_is_answered_at_once_while_a_turn_runs() {
    let workspace = Workspace::new();
    std::fs::write(workspace.dir.path().join("a.txt"), "base\n").unwrap();
    let mut agent = workspace.agent();
    let ctx = agent.bundle.session_context("s");
    workspace
        .tool(
            &ctx,
            "write",
            json!({"path": "a.txt", "content": "edited\n"}),
        )
        .await;

    let (event_tx, _events) = mpsc::channel(4);
    let (reply, changes) = tokio::sync::oneshot::channel();
    let disposition = agent
        .serve_busy_op(
            AgentOp::WorkingSet {
                session_id: "s".into(),
                reply,
            },
            &event_tx,
        )
        .await;
    assert!(matches!(disposition, ControlFlow::Continue(())));
    assert!(agent.deferred.ops.is_empty());
    let changes = changes.await.unwrap();
    assert_eq!(changes.len(), 1);
    assert_eq!(
        (
            changes[0].path.as_str(),
            changes[0].added,
            changes[0].removed
        ),
        ("a.txt", 1, 1)
    );

    let (reply, sides) = tokio::sync::oneshot::channel();
    let _ = agent
        .serve_busy_op(
            AgentOp::FileSides {
                session_id: "s".into(),
                path: "a.txt".into(),
                reply,
            },
            &event_tx,
        )
        .await;
    let sides = sides.await.unwrap().unwrap();
    assert_eq!(sides.base.as_deref(), Some(b"base\n".as_slice()));
    assert_eq!(sides.current.as_deref(), Some(b"edited\n".as_slice()));
}

/// A revert waits for the running turn to settle (the idle boundary), so a
/// tool still writing the file cannot undo it; the frontend's channel stays
/// unanswered until then.
#[tokio::test]
async fn a_revert_waits_for_the_running_turn() {
    let workspace = Workspace::new();
    let mut agent = workspace.agent();
    let (event_tx, mut events) = mpsc::channel(4);
    let (reply, mut answer) = tokio::sync::oneshot::channel();

    let disposition = agent
        .serve_busy_op(
            AgentOp::RevertChange {
                session_id: "s".into(),
                path: "a.txt".into(),
                call_id: "revert-1".into(),
                reply,
            },
            &event_tx,
        )
        .await;

    assert!(matches!(disposition, ControlFlow::Continue(())));
    assert!(matches!(
        agent.deferred.ops.front(),
        Some(AgentOp::RevertChange { .. })
    ));
    assert!(answer.try_recv().is_err(), "not answered while busy");
    assert!(events.try_recv().is_err(), "nothing is asked while busy");
}

/// At idle a revert asks the session's approval route like a tool call: the
/// request names the revert, the frontend's answer decides, and the record
/// keeps what was written.
#[tokio::test]
async fn a_revert_asks_over_the_approval_route_and_is_recorded() {
    let workspace = Workspace::new();
    std::fs::write(workspace.dir.path().join("a.txt"), "base\n").unwrap();
    let agent = workspace.agent();
    let bundle = agent.bundle.clone();
    let (op_tx, mut events, task) = agent.start();
    // The agent resets every session's state as it starts, before its first
    // event: the session writes after that.
    assert!(matches!(
        events.recv().await,
        Some(AgentEvent::ContextUsage { .. })
    ));
    workspace
        .tool(
            &bundle.session_context("s"),
            "write",
            json!({"path": "a.txt", "content": "edited\n"}),
        )
        .await;

    let approval_id_of = |event: AgentEvent| match event {
        AgentEvent::ApprovalRequest {
            approval_id,
            tool_name,
            args,
            session_rule,
            call_id,
            ..
        } => {
            assert_eq!(tool_name, "revert");
            assert_eq!(
                call_id, "revert-1",
                "the question names the frontend's step"
            );
            assert_eq!(args["action"], "restore");
            assert_eq!(session_rule, None, "a revert is asked every time");
            Some(approval_id)
        }
        _ => None,
    };

    let (reply, denied) = tokio::sync::oneshot::channel();
    op_tx
        .send(AgentOp::RevertChange {
            session_id: "s".into(),
            path: "a.txt".into(),
            call_id: "revert-1".into(),
            reply,
        })
        .await
        .unwrap();
    let approval_id = loop {
        let event = events.recv().await.expect("the agent is running");
        if let Some(id) = approval_id_of(event) {
            break id;
        }
    };
    op_tx
        .send(AgentOp::ApprovalResponse {
            approval_id,
            answer: ApprovalAnswer::Deny,
        })
        .await
        .unwrap();
    assert!(matches!(denied.await.unwrap(), Err(RevertError::Denied(_))));
    assert_eq!(workspace.text("a.txt").as_deref(), Some("edited\n"));

    let (reply, done) = tokio::sync::oneshot::channel();
    op_tx
        .send(AgentOp::RevertChange {
            session_id: "s".into(),
            path: "a.txt".into(),
            call_id: "revert-1".into(),
            reply,
        })
        .await
        .unwrap();
    let approval_id = loop {
        let event = events.recv().await.expect("the agent is running");
        if let Some(id) = approval_id_of(event) {
            break id;
        }
    };
    op_tx
        .send(AgentOp::ApprovalResponse {
            approval_id,
            answer: ApprovalAnswer::AllowOnce,
        })
        .await
        .unwrap();
    done.await.unwrap().unwrap();
    assert_eq!(workspace.text("a.txt").as_deref(), Some("base\n"));

    let (reply, changes) = tokio::sync::oneshot::channel();
    op_tx
        .send(AgentOp::WorkingSet {
            session_id: "s".into(),
            reply,
        })
        .await
        .unwrap();
    assert!(changes.await.unwrap().is_empty());
    task.request_shutdown();
    task.await.unwrap();
}

/// A model that answers with fixed text and keeps every request it was sent.
/// While `fail_next` is set, the next stream fails (and the flag is cleared).
struct Recording {
    requests: Arc<Mutex<Vec<model::CompletionRequest>>>,
    fail_next: Arc<std::sync::atomic::AtomicBool>,
}

/// A maintainer that says it folded the conversation and touches nothing.
struct Folds;

#[async_trait::async_trait]
impl capabilities_core::HistoryMaintainer for Folds {
    async fn maintain(
        &self,
        _ctx: &capabilities_core::HistoryMaintenanceContext,
    ) -> capabilities_core::HistoryMaintenanceOutcome {
        capabilities_core::HistoryMaintenanceOutcome::Replaced {
            before: 4,
            after: 2,
            summary: None,
        }
    }
}

struct FoldsCap;

impl capabilities_core::Capability for FoldsCap {
    fn name(&self) -> &'static str {
        "test-folds"
    }

    fn provide(&self, out: &mut capabilities_core::Provided) {
        out.provide::<dyn capabilities_core::HistoryMaintainer>(Arc::new(Folds));
    }
}

#[async_trait::async_trait]
impl model::Model for Recording {
    #[expect(
        clippy::unnecessary_literal_bound,
        reason = "the trait method returns &str, and this type's name is a fixed literal"
    )]
    fn name(&self) -> &str {
        "recording-test-model"
    }

    fn limits(&self) -> model::ModelLimits {
        model::ModelLimits::with_window(32_768, model::LimitSource::Engine)
    }

    async fn complete(
        &self,
        request: model::CompletionRequest,
    ) -> Result<model::CompletionResponse, model::ModelError> {
        self.requests.lock().unwrap().push(request);
        Ok(model::CompletionResponse {
            message: Message::assistant_text("ok"),
            usage: model::Usage::default(),
            stop_reason: model::StopReason::EndTurn,
        })
    }

    fn stream(&self, request: model::CompletionRequest) -> model::BoxStream {
        self.requests.lock().unwrap().push(request);
        if self
            .fail_next
            .swap(false, std::sync::atomic::Ordering::SeqCst)
        {
            return Box::pin(futures::stream::iter(vec![Err(
                model::ModelError::ServerOutOfMemory {
                    status: 507,
                    message: "no room".to_string(),
                },
            )]));
        }
        Box::pin(futures::stream::iter(vec![
            Ok(model::StreamEvent::TextDelta("ok".to_string())),
            Ok(model::StreamEvent::Done {
                usage: model::Usage::default(),
                stop: Some(model::StopReason::EndTurn),
            }),
        ]))
    }
}

/// The text of a request that is not history: the system message and what
/// capabilities and the run loop added to the last user message.
fn request_text(request: &model::CompletionRequest) -> String {
    request
        .messages
        .iter()
        .flat_map(|message| &message.parts)
        .filter_map(|part| match part {
            model::Part::Text { content } => Some(content.to_string()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Revert `path` and allow the question it asks, once.
async fn revert_allowed(
    op_tx: &mpsc::Sender<AgentOp>,
    events: &mut mpsc::Receiver<AgentEvent>,
    path: &str,
) {
    let (reply, done) = tokio::sync::oneshot::channel();
    op_tx
        .send(AgentOp::RevertChange {
            session_id: "s".into(),
            path: path.into(),
            call_id: "revert-1".into(),
            reply,
        })
        .await
        .unwrap();
    let approval_id = loop {
        if let AgentEvent::ApprovalRequest { approval_id, .. } =
            events.recv().await.expect("the agent is running")
        {
            break approval_id;
        }
    };
    op_tx
        .send(AgentOp::ApprovalResponse {
            approval_id,
            answer: ApprovalAnswer::AllowOnce,
        })
        .await
        .unwrap();
    done.await.unwrap().unwrap();
}

/// Send `text` as a turn of the session and wait for it to settle.
async fn chat(op_tx: &mpsc::Sender<AgentOp>, events: &mut mpsc::Receiver<AgentEvent>, text: &str) {
    op_tx
        .send(AgentOp::Chat {
            session_id: "s".into(),
            text: text.into(),
            images: Vec::new(),
        })
        .await
        .unwrap();
    while !matches!(events.recv().await, Some(AgentEvent::TurnIdle)) {}
}

/// A revert is told to the model with the request that follows it, until the
/// model has answered one: the
/// file's name and that its content is as the session first saw it, so the
/// next edit does not build on content that is gone. A file the session
/// created is told as removed.
#[tokio::test]
async fn the_request_after_a_revert_carries_a_note_once() {
    let workspace = Workspace::new();
    std::fs::write(workspace.dir.path().join("a.txt"), "base\n").unwrap();
    let requests = Arc::new(Mutex::new(Vec::new()));
    let fail_next = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let agent = test_agent_with_model_and_capabilities(
        Arc::new(Recording {
            requests: requests.clone(),
            fail_next: fail_next.clone(),
        }),
        vec![workspace.dir.path().to_path_buf()],
        vec![
            Arc::new(workspace.io.clone()),
            capability_permission::register(),
            Arc::new(FoldsCap),
            Arc::new(capability_memory::MemoryCapability::with_file_backend(
                workspace.dir.path().join(".sessions"),
            )),
        ],
    );
    let bundle = agent.bundle.clone();
    let (op_tx, mut events, task) = agent.start();
    assert!(matches!(
        events.recv().await,
        Some(AgentEvent::ContextUsage { .. })
    ));
    let ctx = bundle.session_context("s");
    workspace
        .tool(
            &ctx,
            "write",
            json!({"path": "a.txt", "content": "edited\n"}),
        )
        .await;
    workspace
        .tool(&ctx, "write", json!({"path": "b.txt", "content": "new\n"}))
        .await;

    revert_allowed(&op_tx, &mut events, "a.txt").await;
    revert_allowed(&op_tx, &mut events, "b.txt").await;
    assert!(
        requests.lock().unwrap().is_empty(),
        "a revert makes no request"
    );

    // The first request gets no answer (the stream fails), and the
    // conversation is compacted before the next: neither costs the note.
    fail_next.store(true, std::sync::atomic::Ordering::SeqCst);
    chat(&op_tx, &mut events, "go on").await;
    let (reply, folded) = tokio::sync::oneshot::channel();
    op_tx
        .send(AgentOp::Compact {
            session_id: "s".into(),
            reply,
        })
        .await
        .unwrap();
    assert_eq!(
        folded.await.unwrap().map_err(|error| error.to_string()),
        Ok((4, 2))
    );
    chat(&op_tx, &mut events, "try again").await;
    chat(&op_tx, &mut events, "and again").await;
    task.request_shutdown();
    task.await.unwrap();

    let requests = requests.lock().unwrap();
    assert_eq!(requests.len(), 3);
    let failed = request_text(&requests[0]);
    assert!(
        failed.contains(&crate::present::reverted("a.txt")),
        "{failed}"
    );
    let first = request_text(&requests[1]);
    assert!(
        first.contains(&crate::present::reverted("a.txt")),
        "{first}"
    );
    assert!(first.contains(&crate::present::removed("b.txt")), "{first}");
    assert!(
        first.contains("first saw") && first.contains("a.txt"),
        "the note names the file and says it is as the session first saw it"
    );
    let second = request_text(&requests[2]);
    assert!(
        !second.contains("first saw"),
        "the note goes once, with the request the model answered: {second}"
    );
}

/// A watcher hears each write as an event of its session, mid-turn or not,
/// and one watch per session: asking again replaces it.
#[tokio::test]
async fn a_watch_forwards_each_change_to_the_record_as_an_event() {
    let workspace = Workspace::new();
    std::fs::write(workspace.dir.path().join("a.txt"), "base\n").unwrap();
    let mut agent = workspace.agent();
    let ctx = agent.bundle.session_context("s");
    let (event_tx, mut events) = mpsc::channel(8);

    for _ in 0..2 {
        let disposition = agent
            .serve_busy_op(
                AgentOp::WatchChanges {
                    session_id: "s".into(),
                },
                &event_tx,
            )
            .await;
        assert!(matches!(disposition, ControlFlow::Continue(())));
    }
    workspace
        .tool(
            &ctx,
            "write",
            json!({"path": "a.txt", "content": "edited\n"}),
        )
        .await;

    let Some(AgentEvent::WorkingSetChanged { session_id, change }) = events.recv().await else {
        panic!("the write is told");
    };
    assert_eq!((session_id.as_str(), change.path.as_str()), ("s", "a.txt"));
    assert_eq!(
        change.file.map(|file| (file.added, file.removed)),
        Some((1, 1))
    );
    // The second watch replaced the first: one event for one write.
    assert!(events.try_recv().is_err());
}

/// Two watches of one session and one write: the second watch ended the
/// first, so the write is told once, and nothing follows however long the
/// frontend waits (the earlier watch's task was aborted, not left to send).
#[tokio::test]
async fn a_second_watch_of_a_session_ends_the_first() {
    let workspace = Workspace::new();
    std::fs::write(workspace.dir.path().join("a.txt"), "base\n").unwrap();
    let mut agent = workspace.agent();
    let ctx = agent.bundle.session_context("s");
    let (event_tx, mut events) = mpsc::channel(8);
    for _ in 0..2 {
        let _ = agent
            .serve_busy_op(
                AgentOp::WatchChanges {
                    session_id: "s".into(),
                },
                &event_tx,
            )
            .await;
    }
    workspace
        .tool(
            &ctx,
            "write",
            json!({"path": "a.txt", "content": "edited\n"}),
        )
        .await;

    assert!(matches!(
        events.recv().await,
        Some(AgentEvent::WorkingSetChanged { .. })
    ));
    let next = tokio::time::timeout(std::time::Duration::from_millis(300), events.recv()).await;
    assert!(next.is_err(), "one event for one write: {next:?}");
}
