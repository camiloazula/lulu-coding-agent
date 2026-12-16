//! A question takes its place among its run's events: the call's start, and
//! everything the run sent before it, reach the frontend before the question
//! about the call, however the turn's task was woken before it asked.

use super::*;
use crate::op_loop::approval::{ApprovalSenders, InlineApprovalProvider};
use crate::ApprovalAnswer;
use capabilities_core::RecoverPoisonedLock;
use std::sync::atomic::{AtomicUsize, Ordering};

/// Calls `write_it` once, after its task was woken `wakes` times since the
/// request, then answers.
struct CallsOnceModel {
    wakes: usize,
    requests: AtomicUsize,
}

#[async_trait::async_trait]
impl model::Model for CallsOnceModel {
    fn name(&self) -> &'static str {
        "calls-once-model"
    }

    async fn complete(
        &self,
        _request: model::CompletionRequest,
    ) -> Result<model::CompletionResponse, model::ModelError> {
        std::future::pending().await
    }

    fn stream(&self, _request: model::CompletionRequest) -> model::BoxStream {
        use futures::StreamExt as _;

        let done = |stop| model::StreamEvent::Done {
            usage: Usage::default(),
            stop: Some(stop),
        };
        if self.requests.fetch_add(1, Ordering::Relaxed) > 0 {
            let frames = [
                model::StreamEvent::TextDelta("Written.".into()),
                done(model::StopReason::EndTurn),
            ];
            return Box::pin(futures::stream::iter(frames.into_iter().map(Ok)));
        }
        let frames = [
            model::StreamEvent::ToolCallStart {
                id: "c1".into(),
                name: "write_it".into(),
            },
            model::StreamEvent::ToolCallArgsDelta {
                id: "c1".into(),
                fragment: "{}".into(),
            },
            model::StreamEvent::ToolCallEnd { id: "c1".into() },
            done(model::StopReason::ToolUse),
        ];
        let wakes = self.wakes;
        let woken = futures::stream::once(async move {
            for _ in 0..wakes {
                tokio::task::yield_now().await;
            }
        })
        .filter_map(|()| async { None });
        Box::pin(woken.chain(futures::stream::iter(frames.into_iter().map(Ok))))
    }
}

/// Asks the run's approval channel about every call, as the permission
/// capability's gate does in `manual` mode, with nothing between the call's
/// start and the question that yields.
struct AsksAboutEverything;

impl crate::Capability for AsksAboutEverything {
    fn name(&self) -> &'static str {
        "asks-about-everything"
    }

    fn hooks(&self) -> Hooks<'_> {
        Hooks {
            gates: Some(self),
            ..Hooks::none()
        }
    }
}

#[async_trait::async_trait]
impl ToolGates for AsksAboutEverything {
    async fn before_tool_interactive(
        &self,
        ctx: &CapabilityContext,
        name: &str,
        _read_only: bool,
        args: &mut serde_json::Value,
    ) -> capabilities_core::ToolGate {
        match ctx
            .run
            .approval
            .approve(name, args, &ctx.call.id, &[])
            .await
        {
            model::ApprovalDecision::Allow | model::ApprovalDecision::AllowForSession => {
                capabilities_core::ToolGate::Allow
            }
            model::ApprovalDecision::Deny(reason) => capabilities_core::ToolGate::deny(reason),
            model::ApprovalDecision::Defer => capabilities_core::ToolGate::Defer(Vec::new()),
        }
    }
}

/// Runs a turn whose one call is asked about after `wakes` wakes, allows
/// it, and gives each event the frontend saw that names the call, in order.
async fn what_the_frontend_saw(wakes: usize) -> Vec<String> {
    let tool = model::Tool::from_def(
        model::ToolDef::new(
            "write_it",
            "writes",
            serde_json::json!({"type":"object","properties":{}}),
        ),
        |_ctx: CapabilityContext, _args: serde_json::Value| async {
            Ok::<String, String>("{}".to_string())
        },
    );
    let (event_tx, mut event_rx) = mpsc::channel(256);
    let pending: ApprovalSenders = Arc::default();
    let (queue, questions) = QuestionQueue::pair();
    let approval = InlineApprovalProvider::new(
        event_tx.clone(),
        pending.clone(),
        Arc::default(),
        Arc::new(model::tool_display::ToolLabel::fallback),
    )
    .in_turn(queue);
    let turn = TurnTask {
        bundle: bundle(
            Runner::<CapabilityContext, String>::builder()
                .model_arc(Arc::new(CallsOnceModel {
                    wakes,
                    requests: AtomicUsize::new(0),
                }))
                .system_prompt("test")
                .tool(tool)
                .capabilities(vec![Arc::new(AsksAboutEverything)])
                .build()
                .expect("test agent has a model"),
        ),
        request: TurnRequest {
            approval: Arc::new(approval),
            ..request("")
        },
        questions: Some(questions),
    };
    let task = tokio::spawn(turn.run(event_tx));
    let mut seen = Vec::new();
    tokio::time::timeout(Duration::from_secs(30), async {
        while let Some(event) = event_rx.recv().await {
            match event {
                AgentEvent::ToolStart { call_id, .. } => seen.push(format!("start {call_id}")),
                AgentEvent::ToolEnd { call_id, .. } => seen.push(format!("end {call_id}")),
                AgentEvent::ApprovalRequest {
                    approval_id,
                    call_id,
                    ..
                } => {
                    seen.push(format!("asked {call_id}"));
                    let reply = pending
                        .lock()
                        .recover_poisoned()
                        .remove(&approval_id)
                        .expect("the question waits for its answer");
                    let _ = reply.send(ApprovalAnswer::AllowOnce);
                }
                _ => {}
            }
        }
    })
    .await
    .expect("the turn ends");
    task.await
        .expect("the turn's task")
        .expect("the turn settles");
    seen
}

/// The gate asks as soon as the call starts, with no yield between: the
/// frontend hears the start first whichever of the run and its forwarder
/// the turn's task polls first, an even or an odd number of wakes in.
#[tokio::test]
async fn a_calls_start_reaches_the_frontend_before_its_question() {
    for wakes in 0..4 {
        assert_eq!(
            what_the_frontend_saw(wakes).await,
            ["start c1", "asked c1", "end c1"],
            "after {wakes} wakes"
        );
    }
}
