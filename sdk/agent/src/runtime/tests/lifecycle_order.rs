#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
use super::*;
use capabilities_core::{Hooks, ToolGates, ToolResultHooks, TurnAbort, TurnHooks};

#[tokio::test]
async fn lifecycle_hooks_fire_in_turn_order() {
    let log = Arc::new(HookMutex::new(Vec::new()));
    let seen = Arc::new(HookMutex::new(None));
    let cap = Arc::new(RecordingCap::new(log.clone()));
    let model = ScriptedModel::new(vec![
        call_turn("c1", "do_it", "{}"),
        text_turn("final answer"),
    ]);
    let agent = Arc::new(
        Runner::<CapabilityContext, String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .tool(recording_tool(seen))
            .capabilities(vec![cap])
            .build()
            .expect("test agent has a model"),
    );
    let out = agent
        .run_request(CapabilityContext::detached(), RunRequest::prompt("go"))
        .await
        .expect("run should succeed");
    assert_eq!(*out.output().expect("the run finished"), "final answer");
    let events = log.lock().expect("log lock").clone();
    assert_eq!(
        events,
        vec![
            "before_turn",
            "before_request",
            "before_tool:do_it",
            "after_tool:do_it",
            "before_request",
            "before_finish",
            "after_finish",
            "after_turn",
        ]
    );
}

#[tokio::test]
async fn capability_context_state_and_call_id_flow_into_tool() {
    const OWNER: &str = "state-test";
    const VALUE: &str = "value";

    struct StateCap;

    #[async_trait::async_trait]
    impl Capability for StateCap {
        fn name(&self) -> &'static str {
            OWNER
        }

        fn hooks(&self) -> Hooks<'_> {
            Hooks {
                turn: Some(self),
                gates: Some(self),
                ..Hooks::none()
            }
        }
    }

    #[async_trait::async_trait]
    impl ToolGates for StateCap {
        async fn before_tool(
            &self,
            ctx: &CapabilityContext,
            _name: &str,
            _read_only: bool,
            _args: &mut serde_json::Value,
        ) -> ToolGate {
            let got = ctx
                .session
                .state
                .get::<String>(OWNER, VALUE)
                .map(|v| v.as_str().to_string());
            assert_eq!(got.as_deref(), Some("from-before-turn"));
            ToolGate::Proceed
        }
    }

    #[async_trait::async_trait]
    impl TurnHooks for StateCap {
        async fn before_turn(&self, ctx: &CapabilityContext) -> Result<(), TurnAbort> {
            ctx.session
                .state
                .set(OWNER, VALUE, "from-before-turn".to_string());
            Ok(())
        }
    }

    let seen = Arc::new(HookMutex::new(None));
    let seen_for_tool = seen.clone();
    let tool = Tool::from_def(
        ToolDef::new(
            "state_tool",
            "reads state",
            serde_json::json!({"type":"object","properties":{}}),
        ),
        move |ctx: CapabilityContext, _args: serde_json::Value| {
            let seen = seen_for_tool.clone();
            async move {
                let state = ctx
                    .session
                    .state
                    .get::<String>(OWNER, VALUE)
                    .map(|v| v.as_str().to_string());
                *seen.lock().expect("seen lock") =
                    state.map(|value| (value, ctx.call.id.to_string()));
                Ok::<String, String>("{}".to_string())
            }
        },
    )
    .read_only();
    let model = ScriptedModel::new(vec![call_turn("c1", "state_tool", "{}"), text_turn("done")]);
    let agent = Arc::new(
        Runner::<CapabilityContext, String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .tool(tool)
            .capabilities(vec![Arc::new(StateCap)])
            .build()
            .expect("test agent has a model"),
    );

    let ctx = CapabilityContext::detached();
    agent
        .run_request(ctx, RunRequest::prompt("go"))
        .await
        .expect("run succeeds");
    assert_eq!(
        seen.lock().expect("seen lock").clone(),
        Some(("from-before-turn".to_string(), "c1".to_string()))
    );
}

#[tokio::test]
async fn before_tool_deny_blocks_dispatch() {
    let log = Arc::new(HookMutex::new(Vec::new()));
    let seen = Arc::new(HookMutex::new(None));
    let cap = Arc::new(RecordingCap {
        deny_tool: Some("do_it"),
        ..RecordingCap::new(log)
    });
    let model = ScriptedModel::new(vec![
        call_turn("c1", "do_it", "{}"),
        text_turn("after deny"),
    ]);
    let agent = Arc::new(
        Runner::<CapabilityContext, String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .tool(recording_tool(seen.clone()))
            .capabilities(vec![cap])
            .build()
            .expect("test agent has a model"),
    );
    let out = agent
        .run_request(CapabilityContext::detached(), RunRequest::prompt("go"))
        .await
        .expect("run should succeed");
    assert_eq!(*out.output().expect("the run finished"), "after deny");
    assert!(
        seen.lock().expect("seen lock").is_none(),
        "a denied tool must not execute"
    );
}

#[tokio::test]
async fn writable_tool_denied_when_no_capability_authorizes() {
    // Fail-safe backstop: a capability is present but abstains (Proceed) on
    // a WRITABLE tool, and nothing else authorizes it — the run loop must
    // deny rather than run it.
    let log = Arc::new(HookMutex::new(Vec::new()));
    let seen = Arc::new(HookMutex::new(None));
    let cap = Arc::new(RecordingCap::new(log)); // abstains on do_it
    let seen_for_tool = seen.clone();
    let writable = Tool::from_def(
        ToolDef::new(
            "do_it",
            "does it",
            serde_json::json!({"type":"object","properties":{}}),
        ),
        move |_ctx: CapabilityContext, args: serde_json::Value| {
            let seen = seen_for_tool.clone();
            async move {
                *seen.lock().expect("seen lock") = Some(args);
                Ok::<String, String>("{}".to_string())
            }
        },
    ); // NOT read_only → writable
    let model = ScriptedModel::new(vec![call_turn("c1", "do_it", "{}"), text_turn("done")]);
    let agent = Arc::new(
        Runner::<CapabilityContext, String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .tool(writable)
            .capabilities(vec![cap])
            .build()
            .expect("test agent has a model"),
    );
    agent
        .run_request(CapabilityContext::detached(), RunRequest::prompt("go"))
        .await
        .expect("run should succeed");
    assert!(
        seen.lock().expect("seen lock").is_none(),
        "a writable tool with no authorizing gate must be denied"
    );
}

#[tokio::test]
async fn writable_tool_denied_without_capability_context() {
    use std::sync::atomic::{AtomicU32, Ordering};

    let executed = Arc::new(AtomicU32::new(0));
    let executed_for_tool = executed.clone();
    let writable = Tool::from_def(
        ToolDef::new(
            "do_it",
            "does it",
            serde_json::json!({"type":"object","properties":{}}),
        ),
        move |counter: Arc<AtomicU32>, _args: serde_json::Value| {
            let executed = executed_for_tool.clone();
            async move {
                counter.fetch_add(1, Ordering::SeqCst);
                executed.fetch_add(1, Ordering::SeqCst);
                Ok::<String, String>("{}".to_string())
            }
        },
    );
    let model = ScriptedModel::new(vec![call_turn("c1", "do_it", "{}"), text_turn("done")]);
    let requests = model.requests.clone();
    let agent = Arc::new(
        Runner::<Arc<AtomicU32>, String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .tool(writable)
            .build()
            .expect("test agent has a model"),
    );

    let deps = Arc::new(AtomicU32::new(0));
    let out = agent
        .run_request(deps.clone(), RunRequest::prompt("go"))
        .await
        .expect("run should succeed");
    assert_eq!(*out.output().expect("the run finished"), "done");
    assert_eq!(
        deps.load(Ordering::SeqCst),
        0,
        "the writable tool must not execute through generic deps"
    );
    assert_eq!(
        executed.load(Ordering::SeqCst),
        0,
        "the writable tool closure must not execute without CapabilityContext"
    );

    let reqs = requests.lock().expect("requests lock");
    assert_eq!(reqs.len(), 2, "denial should be fed back before retry");
    let second_request_text =
        serde_json::to_string(&reqs[1].messages).expect("second request serializes");
    assert!(
        second_request_text.contains("no capability context available")
            && second_request_text.contains("fail-safe deny"),
        "second request should include fail-safe denial, got: {second_request_text}"
    );
}

#[tokio::test]
async fn read_only_tool_runs_without_capability_context() {
    use std::sync::atomic::{AtomicU32, Ordering};

    let readonly = Tool::from_def(
        ToolDef::new(
            "do_it",
            "does it",
            serde_json::json!({"type":"object","properties":{}}),
        ),
        move |counter: Arc<AtomicU32>, _args: serde_json::Value| async move {
            counter.fetch_add(1, Ordering::SeqCst);
            Ok::<String, String>("{}".to_string())
        },
    )
    .read_only();
    let model = ScriptedModel::new(vec![call_turn("c1", "do_it", "{}"), text_turn("done")]);
    let agent = Arc::new(
        Runner::<Arc<AtomicU32>, String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .tool(readonly)
            .build()
            .expect("test agent has a model"),
    );

    let deps = Arc::new(AtomicU32::new(0));
    let out = agent
        .run_request(deps.clone(), RunRequest::prompt("go"))
        .await
        .expect("run should succeed");
    assert_eq!(*out.output().expect("the run finished"), "done");
    assert_eq!(
        deps.load(Ordering::SeqCst),
        1,
        "read-only tools should still run through generic deps"
    );
}

#[tokio::test]
async fn before_tool_can_rewrite_args() {
    let log = Arc::new(HookMutex::new(Vec::new()));
    let seen = Arc::new(HookMutex::new(None));
    let cap = Arc::new(RecordingCap {
        inject_arg: true,
        ..RecordingCap::new(log)
    });
    let model = ScriptedModel::new(vec![call_turn("c1", "do_it", "{}"), text_turn("ok")]);
    let agent = Arc::new(
        Runner::<CapabilityContext, String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .tool(recording_tool(seen.clone()))
            .capabilities(vec![cap])
            .build()
            .expect("test agent has a model"),
    );
    agent
        .run_request(CapabilityContext::detached(), RunRequest::prompt("go"))
        .await
        .expect("run should succeed");
    let got = seen.lock().expect("seen lock").clone();
    assert_eq!(got, Some(serde_json::json!({"injected": true})));
}

/// `after_tool` is told which call the result came from, as the gates were.
#[tokio::test]
async fn after_tool_sees_the_calls_id() {
    struct IdCap(Arc<HookMutex<Vec<String>>>);

    #[async_trait::async_trait]
    impl Capability for IdCap {
        fn name(&self) -> &'static str {
            "ids"
        }
        fn hooks(&self) -> Hooks<'_> {
            Hooks {
                gates: Some(self),
                results: Some(self),
                ..Hooks::none()
            }
        }
    }

    #[async_trait::async_trait]
    impl ToolResultHooks for IdCap {
        async fn after_tool(
            &self,
            ctx: &CapabilityContext,
            _name: &str,
            _args: &serde_json::Value,
            _result: &mut String,
        ) {
            self.0
                .lock()
                .expect("ids lock")
                .push(format!("result:{}", ctx.call.id));
        }
    }

    #[async_trait::async_trait]
    impl ToolGates for IdCap {
        async fn before_tool(
            &self,
            ctx: &CapabilityContext,
            _name: &str,
            _read_only: bool,
            _args: &mut serde_json::Value,
        ) -> ToolGate {
            self.0
                .lock()
                .expect("ids lock")
                .push(format!("gate:{}", ctx.call.id));
            ToolGate::Proceed
        }
    }

    let ids = Arc::new(HookMutex::new(Vec::new()));
    let model = ScriptedModel::new(vec![call_turn("c-7", "do_it", "{}"), text_turn("ok")]);
    let agent = Arc::new(
        Runner::<CapabilityContext, String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .tool(recording_tool(Arc::new(HookMutex::new(None))))
            .capabilities(vec![Arc::new(IdCap(ids.clone()))])
            .build()
            .expect("test agent has a model"),
    );
    agent
        .run_request(CapabilityContext::detached(), RunRequest::prompt("go"))
        .await
        .expect("run should succeed");
    assert_eq!(
        *ids.lock().expect("ids lock"),
        vec!["gate:c-7", "result:c-7"]
    );
}
