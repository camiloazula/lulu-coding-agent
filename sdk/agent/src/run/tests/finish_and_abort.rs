use super::*;
use capabilities_core::{Hooks, TurnAbort, TurnHooks};

#[tokio::test]
async fn before_finish_retry_reinvokes_then_accepts() {
    let log = Arc::new(HookMutex::new(Vec::new()));
    let capability = Arc::new(RecordingCap {
        retries: Arc::new(HookU32::new(1)),
        ..RecordingCap::new(log.clone())
    });
    let model = ScriptedModel::new(vec![text_turn("first"), text_turn("second")]);
    let calls = model.calls.clone();
    let agent = Arc::new(
        Runner::<CapabilityContext, String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .capabilities(vec![capability])
            .build()
            .expect("test agent has a model"),
    );
    let out = agent
        .run_request(CapabilityContext::detached(), RunRequest::prompt("go"))
        .await
        .expect("run should succeed");
    assert_eq!(
        *out.output().expect("the run finished"),
        "second",
        "the retried answer should win"
    );
    assert_eq!(
        calls.load(HookOrdering::SeqCst),
        2,
        "before_finish Retry must re-invoke the model"
    );
    assert_eq!(
        finish_hooks(&log),
        ["before_finish", "before_finish", "after_finish"],
        "only the accepted answer is tidied, never the rejected draft"
    );
}

/// The `before_finish` and `after_finish` entries of a [`RecordingCap`] log.
fn finish_hooks(log: &HookMutex<Vec<String>>) -> Vec<String> {
    log.lock()
        .expect("log lock")
        .iter()
        .filter(|hook| hook.ends_with("_finish"))
        .cloned()
        .collect()
}

#[tokio::test]
async fn before_finish_retry_is_bounded() {
    // A validator that always retries is capped at FINISH_RETRY_LIMIT, after
    // which the loop accepts the output regardless (anti-runaway).
    let log = Arc::new(HookMutex::new(Vec::new()));
    let capability = Arc::new(RecordingCap {
        retries: Arc::new(HookU32::new(u32::MAX)),
        ..RecordingCap::new(log.clone())
    });
    let model = ScriptedModel::new(vec![
        text_turn("a1"),
        text_turn("a2"),
        text_turn("a3"),
        text_turn("a4"),
    ]);
    let calls = model.calls.clone();
    let agent = Arc::new(
        Runner::<CapabilityContext, String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .capabilities(vec![capability])
            .build()
            .expect("test agent has a model"),
    );
    let out = agent
        .run_request(CapabilityContext::detached(), RunRequest::prompt("go"))
        .await
        .expect("run should succeed");
    // 1 initial + FINISH_RETRY_LIMIT retries = FINISH_RETRY_LIMIT + 1 calls.
    assert_eq!(calls.load(HookOrdering::SeqCst), FINISH_RETRY_LIMIT + 1);
    assert_eq!(*out.output().expect("the run finished"), "a4");
    // The answer accepted unchecked is still tidied, once.
    let hooks = finish_hooks(&log);
    assert_eq!(hooks.last().map(String::as_str), Some("after_finish"));
    assert_eq!(
        hooks.iter().filter(|hook| *hook == "after_finish").count(),
        1
    );
}

/// A reply cut off at the length limit and its continuation form one answer;
/// once that answer is vetoed, the rewrite stands alone. The cut-off text must
/// not be put in front of it.
#[tokio::test]
async fn a_rewrite_after_a_veto_drops_the_cut_off_prefix() {
    let log = Arc::new(HookMutex::new(Vec::new()));
    let capability = Arc::new(RecordingCap {
        retries: Arc::new(HookU32::new(1)),
        ..RecordingCap::new(log)
    });
    let cut_off = vec![
        StreamEvent::TextDelta("CUT-".into()),
        StreamEvent::Done {
            usage: Usage::default(),
            stop: Some(StopReason::MaxTokens),
        },
    ];
    let model = ScriptedModel::new(vec![
        cut_off,
        text_turn("rest"),
        text_turn("rewritten answer"),
        text_turn("never requested"),
    ]);
    let requests = model.requests.clone();
    let agent = Arc::new(
        Runner::<CapabilityContext, String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .capabilities(vec![capability])
            .build()
            .expect("test agent has a model"),
    );

    let out = agent
        .run_request(CapabilityContext::detached(), RunRequest::prompt("go"))
        .await
        .expect("run should succeed");

    assert_eq!(*out.output().expect("the run finished"), "rewritten answer");
    let requests = requests.lock().expect("requests lock").clone();
    assert_eq!(requests.len(), 3, "cut off, continued, vetoed, rewritten");
    let continued = &requests[1].messages;
    assert_eq!(
        continued.last().map(Message::text_content),
        Some(notice(
            crate::NudgeKind::LengthContinue,
            finish::MAX_TOKENS_CONTINUE_NUDGE
        )),
        "the second request asks for the rest"
    );
    let vetoed = &requests[2].messages;
    assert_eq!(
        vetoed.last().map(Message::text_content),
        Some(sent_back_note(&reply::bounce::note(
            "try again",
            reply::bounce::BounceForm::Text
        ))),
        "the third request carries the veto of the continued answer"
    );
}

#[tokio::test]
async fn each_before_finish_rejection_streams_one_notice_after_its_draft() {
    // A frontend learns a streamed answer was a draft from FinishRejected:
    // one per veto, each after that draft's text and before the next pass.
    let log = Arc::new(HookMutex::new(Vec::new()));
    let capability = Arc::new(RecordingCap {
        retries: Arc::new(HookU32::new(u32::MAX)),
        ..RecordingCap::new(log)
    });
    let agent = Arc::new(
        Runner::<CapabilityContext, String>::builder()
            .model_arc(Arc::new(ScriptedModel::new(vec![
                text_turn("a1"),
                text_turn("a2"),
                text_turn("a3"),
                text_turn("a4"),
            ])))
            .system_prompt("sys")
            .capabilities(vec![capability])
            .build()
            .expect("test agent has a model"),
    );
    let (mut rx, handle) = agent.run_stream(CapabilityContext::detached(), "go", vec![]);
    let mut seen = Vec::new();
    while let Some(event) = rx.recv().await {
        match event {
            RunEvent::TextDelta(text) => seen.push(text),
            RunEvent::FinishRejected {
                capability, reason, ..
            } => {
                seen.push(format!("<{capability}: {reason}>"));
            }
            RunEvent::FinalOutput(output) => seen.push(format!("final {output}")),
            _ => {}
        }
    }
    handle
        .await
        .expect("run task joins")
        .expect("run should succeed");
    assert_eq!(
        seen,
        [
            "a1",
            "<recording: try again>",
            "a2",
            "<recording: try again>",
            "a3",
            "<recording: try again>",
            "a4",
            "final a4",
        ],
        "FINISH_RETRY_LIMIT vetoes, then the unchecked answer"
    );
}

#[tokio::test]
async fn before_finish_rejection_is_journalled() {
    // A veto must leave a trace: the session journal names the capability
    // that sent the answer back and the first line of its reason.
    let workspace = AgentWorkspaceGuard::new("finish-rejected").await;
    let session_id = "20260926-finish-rejected";
    let log = Arc::new(HookMutex::new(Vec::new()));
    let capability = Arc::new(RecordingCap {
        retries: Arc::new(HookU32::new(1)),
        ..RecordingCap::new(log)
    });
    let agent = Arc::new(
        Runner::<CapabilityContext, String>::builder()
            .model_arc(Arc::new(ScriptedModel::new(vec![
                text_turn("first"),
                text_turn("second"),
            ])))
            .system_prompt("sys")
            .capabilities(vec![capability])
            .build()
            .expect("test agent has a model"),
    );
    let home = tempfile::TempDir::new().unwrap();
    let memory: Arc<dyn capabilities_core::SessionMemory> =
        Arc::new(capability_memory::FileMemory::at(home.path().to_path_buf()));
    let layout = memory.layout(session_id).expect("valid test session id");
    let mut ctx = CapabilityContext::detached();
    ctx.session.id = Arc::from(session_id);
    ctx.session.workspace_dirs = Arc::from([workspace.path().to_path_buf()]);
    ctx.session.memory = Some(memory);

    let out = agent
        .run_request(ctx, RunRequest::prompt("go"))
        .await
        .expect("run should succeed");
    assert_eq!(*out.output().expect("the run finished"), "second");

    let events = history::read_events_nofollow(workspace.path(), &layout)
        .expect("journal should be readable");
    let rejected: Vec<_> = events
        .iter()
        .filter(|event| event.kind == history::HistoryKind::FinishRejected)
        .collect();
    assert_eq!(rejected.len(), 1, "one veto, one event: {events:?}");
    assert_eq!(rejected[0].summary.as_deref(), Some("recording: try again"));
}

#[tokio::test]
async fn before_finish_retry_never_resends_empty_assistant_message() {
    // Regression: a before_finish Retry on a 2nd+ empty terminal turn must
    // backfill the empty-parts assistant message before pushing the user
    // nudge — otherwise some providers 400 on the [Assistant{[]}, User] tail.
    fn empty_turn() -> Vec<StreamEvent> {
        vec![StreamEvent::Done {
            usage: Usage::default(),
            stop: Some(StopReason::EndTurn),
        }]
    }
    let log = Arc::new(HookMutex::new(Vec::new()));
    let capability = Arc::new(RecordingCap {
        retries: Arc::new(HookU32::new(u32::MAX)), // always Retry until the loop cap
        ..RecordingCap::new(log)
    });
    // Several empty turns: turn 1 trips the empty-turn nudge, turns 2+ reach
    // the before_finish Retry path. ScriptedModel returns empty Done frames
    // after the scripted turns are exhausted.
    let model = ScriptedModel::new(vec![empty_turn(), empty_turn(), empty_turn()]);
    let requests = model.requests.clone();
    let agent = Arc::new(
        Runner::<CapabilityContext, String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .capabilities(vec![capability])
            .build()
            .expect("test agent has a model"),
    );
    agent
        .run_request(CapabilityContext::detached(), RunRequest::prompt("go"))
        .await
        .expect("run should succeed");

    // No request may carry an empty-parts assistant message immediately
    // followed by a user message.
    let reqs = requests.lock().expect("requests lock");
    for request in reqs.iter() {
        for pair in request.messages.windows(2) {
            let bad = pair[0].role == Role::Assistant
                && pair[0].parts.is_empty()
                && pair[1].role == Role::User;
            assert!(
                !bad,
                "empty-parts assistant must never precede a user message"
            );
        }
    }
}

#[tokio::test]
async fn after_turn_runs_on_abort() {
    // A model whose stream never completes: the run loop hangs after
    // before_turn. Aborting the task drops the run-loop future; the
    // after_turn drop-guard must still fire (detached).
    struct HangingModel;
    #[async_trait::async_trait]
    impl Model for HangingModel {
        #[expect(
            clippy::unnecessary_literal_bound,
            reason = "the trait method returns &str, and this type's name is a fixed literal"
        )]
        fn name(&self) -> &str {
            "hang"
        }
        async fn complete(
            &self,
            _request: CompletionRequest,
        ) -> Result<model::CompletionResponse, model::ModelError> {
            Err(model::ModelError::stream(
                model::StreamErrorKind::Provider,
                "unused",
                false,
            ))
        }
        fn stream(&self, _request: CompletionRequest) -> model::BoxStream {
            Box::pin(futures::stream::pending::<
                Result<StreamEvent, model::ModelError>,
            >())
        }
    }

    let log = Arc::new(HookMutex::new(Vec::new()));
    let capability = Arc::new(RecordingCap::new(log.clone()));
    let agent = Arc::new(
        Runner::<CapabilityContext, String>::builder()
            .model_arc(Arc::new(HangingModel))
            .system_prompt("sys")
            .capabilities(vec![capability])
            .build()
            .expect("test agent has a model"),
    );
    let (rx, handle) = agent.run_stream(CapabilityContext::detached(), "go", vec![]);

    // Let the loop run up to its hang (before_turn must have fired).
    for _ in 0..100 {
        if log
            .lock()
            .expect("log lock")
            .iter()
            .any(|event| event == "before_turn")
        {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
    assert!(log
        .lock()
        .expect("log lock")
        .iter()
        .any(|event| event == "before_turn"));

    drop(rx);
    handle.abort();

    // The detached after_turn should run shortly after the abort.
    let mut ran = false;
    for _ in 0..100 {
        if log
            .lock()
            .expect("log lock")
            .iter()
            .any(|event| event == "after_turn")
        {
            ran = true;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
    assert!(ran, "after_turn must run on the abort path");
}

struct FailingStartCap {
    after_done: Arc<std::sync::atomic::AtomicBool>,
}

impl Capability for FailingStartCap {
    #[expect(
        clippy::unnecessary_literal_bound,
        reason = "the trait method returns &str, and this type's name is a fixed literal"
    )]
    fn name(&self) -> &str {
        "failing-start"
    }

    fn hooks(&self) -> Hooks<'_> {
        Hooks {
            turn: Some(self),
            ..Hooks::none()
        }
    }
}

#[async_trait::async_trait]
impl TurnHooks for FailingStartCap {
    async fn before_turn(&self, _ctx: &CapabilityContext) -> Result<(), TurnAbort> {
        Err("start failed".to_string().into())
    }

    async fn after_turn(&self, _ctx: &CapabilityContext) {
        tokio::task::yield_now().await;
        self.after_done.store(true, HookOrdering::SeqCst);
    }
}

#[tokio::test]
async fn run_with_events_waits_for_error_teardown_and_journal() {
    let workspace = AgentWorkspaceGuard::new("f13-error").await;
    let session_id = "20260702-f13-error";
    let after_done = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let agent = Arc::new(
        Runner::<CapabilityContext, String>::builder()
            .model_arc(Arc::new(ScriptedModel::new(vec![text_turn(
                "should not be called",
            )])))
            .system_prompt("sys")
            .capabilities(vec![Arc::new(FailingStartCap {
                after_done: after_done.clone(),
            })])
            .build()
            .expect("test agent has a model"),
    );
    let home = tempfile::TempDir::new().unwrap();
    let memory: Arc<dyn capabilities_core::SessionMemory> =
        Arc::new(capability_memory::FileMemory::at(home.path().to_path_buf()));
    let layout = memory.layout(session_id).expect("valid test session id");
    let mut ctx = CapabilityContext::detached();
    ctx.session.id = Arc::from(session_id);
    ctx.session.workspace_dirs = Arc::from([workspace.path().to_path_buf()]);
    ctx.session.memory = Some(memory);

    let Err(err) = agent.run_request(ctx, RunRequest::prompt("go")).await else {
        panic!("before_turn failure should surface as the existing error");
    };
    assert!(
        matches!(&err, RunError::BeforeTurn { capability, reason } if capability == "failing-start" && reason == "start failed")
            && err
                .to_string()
                .contains("capability 'failing-start' could not start the turn: start failed"),
        "unexpected error: {err}"
    );
    assert!(
        after_done.load(HookOrdering::SeqCst),
        "run_with_events must wait for awaited after_turn before returning Err"
    );

    let events = history::read_events_nofollow(workspace.path(), &layout)
        .expect("journal should be readable");
    assert!(
        events.iter().any(|event| {
            event.kind == history::HistoryKind::TurnErrored
                && event
                    .summary
                    .as_deref()
                    .is_some_and(|summary| summary.contains("failing-start"))
        }),
        "TurnErrored journal event should be written before Err returns: {events:?}"
    );
}

#[tokio::test]
async fn dropping_run_future_cancels_model_work_and_runs_cleanup() {
    struct HangingModel;
    #[async_trait::async_trait]
    impl Model for HangingModel {
        #[expect(
            clippy::unnecessary_literal_bound,
            reason = "the trait method returns &str, and this type's name is a fixed literal"
        )]
        fn name(&self) -> &str {
            "hang"
        }

        async fn complete(
            &self,
            _request: CompletionRequest,
        ) -> Result<model::CompletionResponse, model::ModelError> {
            Err(model::ModelError::stream(
                model::StreamErrorKind::Provider,
                "unused",
                false,
            ))
        }

        fn stream(&self, _request: CompletionRequest) -> model::BoxStream {
            Box::pin(futures::stream::pending::<
                Result<StreamEvent, model::ModelError>,
            >())
        }
    }

    let log = Arc::new(HookMutex::new(Vec::new()));
    let capability = Arc::new(RecordingCap::new(log.clone()));
    let agent = Arc::new(
        Runner::<CapabilityContext, String>::builder()
            .model_arc(Arc::new(HangingModel))
            .system_prompt("sys")
            .capabilities(vec![capability])
            .build()
            .expect("test agent has a model"),
    );
    let run_agent = agent.clone();
    let run_task = tokio::spawn(async move {
        run_agent
            .run_request(CapabilityContext::detached(), RunRequest::prompt("go"))
            .await
    });

    for _ in 0..100 {
        if log
            .lock()
            .expect("log lock")
            .iter()
            .any(|event| event == "before_turn")
        {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
    assert!(log
        .lock()
        .expect("log lock")
        .iter()
        .any(|event| event == "before_turn"));

    run_task.abort();
    let _ = run_task.await;

    let mut ran = false;
    for _ in 0..100 {
        if log
            .lock()
            .expect("log lock")
            .iter()
            .any(|event| event == "after_turn")
        {
            ran = true;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
    assert!(
        ran,
        "dropping the run future must still abort and run cleanup"
    );
}

/// A veto judges the whole answer, a continued reply joined to its rest: its
/// rejection names no part of the text, so a frontend takes back all of it
/// (the rewrite stands alone, see above).
#[tokio::test]
async fn a_veto_after_a_continuation_rejects_the_whole_text() {
    let log = Arc::new(HookMutex::new(Vec::new()));
    let capability = Arc::new(RecordingCap {
        retries: Arc::new(HookU32::new(1)),
        ..RecordingCap::new(log)
    });
    let cut_off = vec![
        StreamEvent::TextDelta("CUT-".into()),
        StreamEvent::Done {
            usage: Usage::default(),
            stop: Some(StopReason::MaxTokens),
        },
    ];
    let agent = Arc::new(
        Runner::<CapabilityContext, String>::builder()
            .model_arc(Arc::new(ScriptedModel::new(vec![
                cut_off,
                text_turn("rest"),
                text_turn("rewritten answer"),
            ])))
            .system_prompt("sys")
            .capabilities(vec![capability])
            .build()
            .expect("test agent has a model"),
    );
    let (mut rx, handle) = agent.run_stream(CapabilityContext::detached(), "go", vec![]);
    let mut rejections = Vec::new();
    while let Some(event) = rx.recv().await {
        if let RunEvent::FinishRejected { draft_bytes, .. } = event {
            rejections.push(draft_bytes);
        }
    }
    handle
        .await
        .expect("run task joins")
        .expect("run should succeed");
    assert_eq!(rejections, [None]);
}
