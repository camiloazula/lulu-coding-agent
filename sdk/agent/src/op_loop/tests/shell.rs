//! `AgentOp::RunShell`: a frontend's shell command, gated as a `bash` call.

use super::*;
use crate::ShellError;
use capability_io::LocalIo;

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

    fn marker(&self) -> std::path::PathBuf {
        self.dir.path().join("ran")
    }
}

fn run_shell(
    command: &str,
) -> (
    AgentOp,
    tokio::sync::oneshot::Receiver<Result<String, ShellError>>,
) {
    let (reply, answer) = tokio::sync::oneshot::channel();
    let op = AgentOp::RunShell {
        session_id: "s".into(),
        command: command.into(),
        timeout_secs: 30,
        call_id: "shell-1".into(),
        reply,
    };
    (op, answer)
}

/// The id of the next approval request the agent raises.
async fn next_approval(events: &mut mpsc::Receiver<AgentEvent>) -> u64 {
    loop {
        if let AgentEvent::ApprovalRequest {
            approval_id,
            tool_name,
            args,
            call_id,
            ..
        } = events.recv().await.expect("the agent is running")
        {
            assert_eq!(tool_name, "bash");
            assert_eq!(call_id, "shell-1", "the question names the frontend's step");
            assert_eq!(args["command"], "touch ran");
            return approval_id;
        }
    }
}

/// A command waits for the running turn to settle (the idle boundary), so it
/// never races a tool of the turn; nothing is asked or run until then.
#[tokio::test]
async fn a_shell_run_waits_for_the_running_turn() {
    let workspace = Workspace::new();
    let mut agent = workspace.agent();
    let (event_tx, mut events) = mpsc::channel(4);
    let (op, mut answer) = run_shell("touch ran");

    let disposition = agent.serve_busy_op(op, &event_tx).await;

    assert!(matches!(disposition, ControlFlow::Continue(())));
    assert!(matches!(
        agent.deferred.ops.front(),
        Some(AgentOp::RunShell { .. })
    ));
    assert!(answer.try_recv().is_err(), "not answered while busy");
    assert!(events.try_recv().is_err(), "nothing is asked while busy");
    assert!(!workspace.marker().exists());
}

/// At idle the command asks the session's approval route like a `bash` call:
/// a denial runs nothing, an allow runs it and answers with the tool's result.
#[tokio::test]
async fn a_shell_run_asks_over_the_approval_route_and_answers_with_the_result() {
    let workspace = Workspace::new();
    let agent = workspace.agent();
    let (op_tx, mut events, task) = agent.start();
    assert!(matches!(
        events.recv().await,
        Some(AgentEvent::ContextUsage { .. })
    ));

    let (op, denied) = run_shell("touch ran");
    op_tx.send(op).await.unwrap();
    let approval_id = next_approval(&mut events).await;
    op_tx
        .send(AgentOp::ApprovalResponse {
            approval_id,
            answer: ApprovalAnswer::Deny,
        })
        .await
        .unwrap();
    assert!(matches!(denied.await.unwrap(), Err(ShellError::Denied(_))));
    assert!(
        !workspace.marker().exists(),
        "a denied command must not run"
    );

    let (op, done) = run_shell("touch ran");
    op_tx.send(op).await.unwrap();
    let approval_id = next_approval(&mut events).await;
    op_tx
        .send(AgentOp::ApprovalResponse {
            approval_id,
            answer: ApprovalAnswer::AllowOnce,
        })
        .await
        .unwrap();
    let result = done.await.unwrap().unwrap();
    let value: serde_json::Value = serde_json::from_str(&result).unwrap();
    assert_eq!(value["code"], "ok");
    assert_eq!(value["data"]["exit"], 0);
    assert!(workspace.marker().exists());

    task.request_shutdown();
    task.await.unwrap();
}

/// A `Cancel` while the command waits for an answer stops it: it is answered
/// as denied and never runs.
#[tokio::test]
async fn a_cancel_while_waiting_answers_denied_and_runs_nothing() {
    let workspace = Workspace::new();
    let agent = workspace.agent();
    let (op_tx, mut events, task) = agent.start();
    assert!(matches!(
        events.recv().await,
        Some(AgentEvent::ContextUsage { .. })
    ));

    let (op, answer) = run_shell("touch ran");
    op_tx.send(op).await.unwrap();
    next_approval(&mut events).await;
    op_tx.send(AgentOp::Cancel).await.unwrap();
    assert_eq!(
        answer.await.unwrap(),
        Err(ShellError::Denied("cancelled".into()))
    );
    assert!(!workspace.marker().exists());

    task.request_shutdown();
    task.await.unwrap();
}
