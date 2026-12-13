//! A stop ends the job of the turn it stops, on the real path: the agent's
//! op loop aborts the turn task on `AgentOp::Cancel`, and `run_turn_of` ends
//! the turn's job, journals it and records the turn cancelled. The run's own
//! teardown covers a stop that lands while the run loop is still running;
//! this covers the window after it, when that teardown has already begun (the
//! guard is disarmed) and the task has not yet ended.

use std::sync::Arc;
use std::time::Duration;

use capabilities_core::jobs::JobBoard;
use capabilities_core::{history, Capability, CapabilityContext, Hooks, TurnHooks};
use model::{ModelRef, ProviderName, StopReason, StreamEvent, Usage};
use tokio::sync::Notify;

use super::live_settings::{answer, approval_id, chat, is_approval, text, until, ScriptedTurns};
use super::*;

/// A capability whose `after_turn` says it has begun and then holds the turn
/// task open until it is released: the turn's own teardown is under way and
/// the task is not over.
struct HoldsTeardown {
    entered: Arc<Notify>,
    release: Arc<Notify>,
}

#[async_trait::async_trait]
impl Capability for HoldsTeardown {
    fn name(&self) -> &'static str {
        "holds-teardown"
    }
    fn hooks(&self) -> Hooks<'_> {
        Hooks {
            turn: Some(self),
            ..Hooks::none()
        }
    }
}

#[async_trait::async_trait]
impl TurnHooks for HoldsTeardown {
    async fn after_turn(&self, _ctx: &CapabilityContext) {
        self.entered.notify_one();
        self.release.notified().await;
    }
}

fn call(id: &str, name: &str, args: &str) -> Vec<StreamEvent> {
    vec![
        StreamEvent::ToolCallStart {
            id: id.into(),
            name: name.into(),
        },
        StreamEvent::ToolCallArgsDelta {
            id: id.into(),
            fragment: args.into(),
        },
        StreamEvent::ToolCallEnd { id: id.into() },
        StreamEvent::Done {
            usage: Usage::default(),
            stop: Some(StopReason::ToolUse),
        },
    ]
}

/// A bundle whose agent runs `turns` with the real io and permission
/// capabilities in `mode`, the given memory, and `holds` when given.
fn io_bundle(
    workspace: &WorkspaceGuard,
    memory: Arc<capability_memory::MemoryCapability>,
    mode: &str,
    turns: Vec<Vec<StreamEvent>>,
    holds: Option<HoldsTeardown>,
) -> AgentBundle {
    let model = ScriptedTurns {
        turns: Mutex::new(turns.into()),
        efforts: Arc::default(),
        requests: Arc::default(),
    };
    let io = capability_io::LocalIo::with_workspace(vec![workspace.path().to_path_buf()])
        .expect("a workspace root")
        .without_sandbox()
        .with_foreground_secs(1);
    let mut builder = crate::Runner::<CapabilityContext, String>::builder()
        .model_arc(Arc::new(model))
        .system_prompt("sys");
    for tool in io.tools() {
        builder = builder.tool(tool);
    }
    let mut cfg = config::Config::default();
    capability_permission::PermissionConfigExt::set_permission_mode(&mut cfg, mode);
    let permission = capability_permission::PermissionCapability::default();
    permission.configure(&cfg);
    let mut capabilities = vec![
        Arc::new(io) as Arc<dyn Capability>,
        memory,
        Arc::new(permission),
    ];
    if let Some(holds) = holds {
        capabilities.push(Arc::new(holds));
    }
    let runner = Arc::new(
        builder
            .capabilities(capabilities)
            .build()
            .expect("test agent has a model"),
    );
    AgentBundle::new(
        runner,
        Arc::new(config::Config::default()),
        Some(ModelRef::new(ProviderName::openai(), "scripted-turns")),
        None,
        vec![workspace.path().to_path_buf()],
    )
    .expect("a valid bundle")
}

/// The turn starts a background job, waits on it (so its answer is not held
/// for it) and answers; the stop lands while the turn's `after_turn` is held.
/// The job ends with the stop, the journal names it, the saved marker says so,
/// and the next turn is not told it still runs.
#[tokio::test]
async fn a_stop_after_the_runs_own_teardown_still_ends_the_job_and_says_so() {
    let workspace = WorkspaceGuard::new("late-stop");
    let memory = workspace.memory();
    let handle = memory.handle();
    let (entered, release) = (Arc::new(Notify::new()), Arc::new(Notify::new()));
    let job = "sleep 300";
    let bundle = io_bundle(
        &workspace,
        memory,
        "bypass",
        vec![
            call(
                "b1",
                "bash",
                &serde_json::json!({ "command": job, "background": true }).to_string(),
            ),
            call("w1", "wait", "{}"),
            text("The job runs."),
        ],
        Some(HoldsTeardown {
            entered: entered.clone(),
            release: release.clone(),
        }),
    );
    let states = bundle.session_states();
    let (op_tx, mut event_rx, task) = Agent::new(bundle).start();

    chat(&op_tx, "s-1").await;
    tokio::time::timeout(Duration::from_secs(30), entered.notified())
        .await
        .expect("the turn reaches its own teardown");
    let board = JobBoard::existing(&states.get("s-1")).expect("the job had a board");
    assert!(board.running().is_some(), "the job still runs");

    op_tx.send(AgentOp::Cancel).await.expect("cancel is queued");
    // The held teardown is released after the abort has landed, so the task
    // is stopped, not finished.
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(500)).await;
        release.notify_one();
    });
    until(&mut event_rx, |event| {
        matches!(
            event,
            AgentEvent::Error {
                source: AgentErrorSource::Cancel,
                ..
            }
        )
    })
    .await;

    assert!(board.running().is_none(), "the stop ended the job");
    let news = board.take_news(&["any".to_string()]);
    assert!(news.own.is_empty() && news.other.is_empty(), "no news");

    let layout = handle.layout("s-1").expect("a layout");
    let journal =
        history::read_events_nofollow(workspace.path(), &layout).expect("the journal reads");
    let cancelled = journal
        .iter()
        .find(|event| {
            event.kind == history::HistoryKind::TurnCancelled
                && event.status.as_deref() == Some(history::JOB_STOPPED)
        })
        .expect("the journal names the job the stop ended");
    assert_eq!(cancelled.command.as_deref(), Some(job), "{cancelled:?}");

    let transcript = handle
        .load_transcript("s-1")
        .await
        .expect("the turn was saved");
    let marker = transcript.last().expect("a marker").text_content();
    assert!(marker.starts_with("<turn_cancelled>"), "{marker}");
    assert!(
        marker.contains(
            "It had started a background job, `sleep 300`; the stop killed it; do not wait for it."
        ),
        "{marker}"
    );
    stop_agent(task).await;
}

/// A deny ends the turn with a `Cancel` too, but it is not the person's stop:
/// the job the turn started stays, as a failed turn's does, with nothing named
/// in the journal or the marker; the next message resumes the turn, and a stop
/// of that turn then ends the job.
#[tokio::test]
async fn a_deny_that_ends_the_turn_keeps_its_job_and_a_later_stop_ends_it() {
    let workspace = WorkspaceGuard::new("deny-keeps");
    let memory = workspace.memory();
    let handle = memory.handle();
    let job = "sleep 300";
    let bundle = io_bundle(
        &workspace,
        memory,
        "manual",
        vec![
            call(
                "b1",
                "bash",
                &serde_json::json!({ "command": job, "background": true }).to_string(),
            ),
            call(
                "t1",
                "bash",
                &serde_json::json!({ "command": "touch denied.txt" }).to_string(),
            ),
            call(
                "t2",
                "bash",
                &serde_json::json!({ "command": "touch asked.txt" }).to_string(),
            ),
            text("done"),
        ],
        None,
    );
    let states = bundle.session_states();
    let (op_tx, mut event_rx, task) = Agent::new(bundle).start();

    chat(&op_tx, "s-1").await;
    // The job's start may ask; the touch always does.
    let request = loop {
        let (request, _) = until(&mut event_rx, is_approval).await;
        let AgentEvent::ApprovalRequest { call_id, .. } = &request else {
            unreachable!("an approval request");
        };
        if call_id == "t1" {
            break request;
        }
        answer(&op_tx, approval_id(&request), ApprovalAnswer::AllowOnce).await;
    };
    let board = JobBoard::existing(&states.get("s-1")).expect("the job had a board");
    assert!(board.running().is_some(), "the job runs");
    for op in AgentOp::answer_approval(approval_id(&request), ApprovalAnswer::Deny) {
        op_tx.send(op).await.expect("queued");
    }
    until(&mut event_rx, |event| {
        matches!(
            event,
            AgentEvent::Error {
                source: AgentErrorSource::Cancel,
                ..
            }
        )
    })
    .await;

    assert!(board.running().is_some(), "a deny is not a stop: it stays");
    assert!(!workspace.path().join("denied.txt").exists());
    let layout = handle.layout("s-1").expect("a layout");
    let journal =
        history::read_events_nofollow(workspace.path(), &layout).expect("the journal reads");
    assert!(
        !journal
            .iter()
            .any(|event| event.status.as_deref() == Some(history::JOB_STOPPED)),
        "no job is named as stopped: {journal:?}"
    );
    let marker = handle
        .load_transcript("s-1")
        .await
        .expect("the turn was saved")
        .last()
        .expect("a marker")
        .text_content();
    assert!(marker.starts_with("<turn_cancelled>"), "{marker}");
    assert!(!marker.contains("the stop killed it"), "{marker}");

    // The next message resumes the turn; the person's stop of it ends the job.
    chat(&op_tx, "s-1").await;
    loop {
        let (request, _) = until(&mut event_rx, is_approval).await;
        let AgentEvent::ApprovalRequest { call_id, .. } = &request else {
            unreachable!("an approval request");
        };
        if call_id == "t2" {
            break;
        }
        answer(&op_tx, approval_id(&request), ApprovalAnswer::AllowOnce).await;
    }
    assert!(board.running().is_some(), "still running when asked again");
    op_tx.send(AgentOp::Cancel).await.expect("queued");
    until(&mut event_rx, |event| {
        matches!(
            event,
            AgentEvent::Error {
                source: AgentErrorSource::Cancel,
                ..
            }
        )
    })
    .await;
    assert!(
        board.running().is_none(),
        "a stop ends what the denied turn kept"
    );
    stop_agent(task).await;
}

/// A deny with no stop after it (the turn carries on, the model reads the
/// refusal) is nothing to remember: the person's own stop later in the same
/// turn ends the job, as every stop does.
#[tokio::test]
async fn a_deny_that_does_not_end_the_turn_leaves_a_later_stop_a_stop() {
    let workspace = WorkspaceGuard::new("deny-carries-on");
    let memory = workspace.memory();
    let bundle = io_bundle(
        &workspace,
        memory,
        "manual",
        vec![
            call(
                "b1",
                "bash",
                &serde_json::json!({ "command": "sleep 300", "background": true }).to_string(),
            ),
            call(
                "t1",
                "bash",
                &serde_json::json!({ "command": "touch denied.txt" }).to_string(),
            ),
            call(
                "t2",
                "bash",
                &serde_json::json!({ "command": "touch asked.txt" }).to_string(),
            ),
            text("done"),
        ],
        None,
    );
    let states = bundle.session_states();
    let (op_tx, mut event_rx, task) = Agent::new(bundle).start();

    chat(&op_tx, "s-1").await;
    // The job's start may ask; the two touches always do.
    let mut denied = false;
    loop {
        let (request, _) = until(&mut event_rx, is_approval).await;
        let AgentEvent::ApprovalRequest { call_id, .. } = &request else {
            unreachable!("an approval request");
        };
        match call_id.as_str() {
            // Only the answer: no stop follows, so the turn goes on.
            "t1" => {
                denied = true;
                answer(&op_tx, approval_id(&request), ApprovalAnswer::Deny).await;
            }
            "t2" => break,
            _ => answer(&op_tx, approval_id(&request), ApprovalAnswer::AllowOnce).await,
        }
    }
    assert!(denied, "the first touch was asked and denied");
    let board = JobBoard::existing(&states.get("s-1")).expect("the job had a board");
    assert!(board.running().is_some(), "the job runs");
    assert!(!workspace.path().join("denied.txt").exists());

    op_tx.send(AgentOp::Cancel).await.expect("queued");
    until(&mut event_rx, |event| {
        matches!(
            event,
            AgentEvent::Error {
                source: AgentErrorSource::Cancel,
                ..
            }
        )
    })
    .await;
    assert!(
        board.running().is_none(),
        "a stop is a stop, whatever was denied earlier in the turn"
    );
    stop_agent(task).await;
}

async fn stop_agent(task: AgentTask) {
    task.request_shutdown();
    task.await.expect("the agent shuts down");
}
