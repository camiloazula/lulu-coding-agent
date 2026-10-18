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
        let io = LocalIo::with_workspace(vec![dir.path().to_path_buf()]).unwrap();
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
        .handle_busy_op(
            AgentOp::WorkingSet {
                session_id: "s".into(),
                reply,
            },
            &event_tx,
        )
        .await;
    assert!(matches!(disposition, BusyDisposition::Handled));
    assert!(agent.deferred.is_empty());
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
    agent
        .handle_busy_op(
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
        .handle_busy_op(
            AgentOp::RevertChange {
                session_id: "s".into(),
                path: "a.txt".into(),
                call_id: "revert-1".into(),
                reply,
            },
            &event_tx,
        )
        .await;

    assert!(matches!(disposition, BusyDisposition::Handled));
    assert!(matches!(
        agent.deferred.front(),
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
            assert_eq!(session_rule.as_deref(), Some("revert"));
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
