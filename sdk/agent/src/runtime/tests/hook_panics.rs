use super::*;

/// A capability that panics in exactly one named hook (and behaves normally
/// in the others) — used to prove a hook panic is isolated, not fatal.
struct PanickyCap {
    at: &'static str,
}
#[async_trait::async_trait]
impl Capability for PanickyCap {
    #[allow(clippy::unnecessary_literal_bound)]
    fn name(&self) -> &str {
        "panicky"
    }
    async fn before_turn(&self, _ctx: &CapabilityContext) -> Result<(), String> {
        assert!(self.at != "before_turn", "boom");
        Ok(())
    }
    async fn before_request(&self, _ctx: &CapabilityContext, _e: &mut RequestEdit<'_>) {
        assert!(self.at != "before_request", "boom");
    }
    async fn before_tool(
        &self,
        _ctx: &CapabilityContext,
        _n: &str,
        _ro: bool,
        _a: &mut serde_json::Value,
    ) -> ToolGate {
        assert!(self.at != "before_tool", "boom");
        ToolGate::Allow
    }
    async fn after_tool(
        &self,
        _ctx: &CapabilityContext,
        _n: &str,
        _a: &serde_json::Value,
        _r: &mut String,
    ) {
        assert!(self.at != "after_tool", "boom");
    }
    async fn before_finish(&self, _ctx: &CapabilityContext, _o: &str) -> OutputVerdict {
        assert!(self.at != "before_finish", "boom");
        OutputVerdict::Accept
    }
    async fn after_finish(&self, _ctx: &CapabilityContext, _a: &mut String) {
        assert!(self.at != "after_finish", "boom");
    }
    async fn after_turn(&self, _ctx: &CapabilityContext) {
        assert!(self.at != "after_turn", "boom");
    }
}

#[tokio::test]
async fn panicking_non_gate_hooks_are_isolated_turn_completes() {
    // A panic in any of these hooks must be caught and the turn must still
    // complete normally (not unwind the run-loop task into a silent end).
    for at in [
        "before_request",
        "after_tool",
        "before_finish",
        "after_finish",
        "after_turn",
    ] {
        let seen = Arc::new(HookMutex::new(None));
        let model = ScriptedModel::new(vec![call_turn("c1", "do_it", "{}"), text_turn("done")]);
        let agent = Arc::new(
            Runner::<CapabilityContext, String>::builder()
                .model_arc(Arc::new(model))
                .system_prompt("sys")
                .tool(recording_tool(seen.clone()))
                .capabilities(vec![Arc::new(PanickyCap { at })])
                .build()
                .expect("test agent has a model"),
        );
        let out = agent
            .run(CapabilityContext::detached(), "go", &[])
            .await
            .unwrap_or_else(|e| panic!("hook `{at}` panic must not fail the turn: {e:?}"));
        assert_eq!(
            *out.output().expect("the run finished"),
            "done",
            "hook `{at}` panic must be isolated"
        );
    }
}

#[tokio::test]
async fn panicking_before_turn_aborts_turn_before_model() {
    let model = ScriptedModel::new(vec![text_turn("should not reach")]);
    let calls = model.calls.clone();
    let agent = Arc::new(
        Runner::<CapabilityContext, String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .capabilities(vec![Arc::new(PanickyCap { at: "before_turn" })])
            .build()
            .expect("test agent has a model"),
    );
    let res = agent.run(CapabilityContext::detached(), "go", &[]).await;
    assert!(res.is_err(), "a panicking before_turn must abort the turn");
    assert_eq!(
        calls.load(HookOrdering::SeqCst),
        0,
        "the model must not be called after before_turn aborts"
    );
}

#[tokio::test]
async fn panicking_before_tool_denies_writable_tool() {
    // A panicking gate grants no authorization → the writable-tool backstop
    // denies (fail-safe), and the tool does not run.
    let seen = Arc::new(HookMutex::new(None));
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
    ); // writable (not read_only)
    let model = ScriptedModel::new(vec![call_turn("c1", "do_it", "{}"), text_turn("done")]);
    let agent = Arc::new(
        Runner::<CapabilityContext, String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .tool(writable)
            .capabilities(vec![Arc::new(PanickyCap { at: "before_tool" })])
            .build()
            .expect("test agent has a model"),
    );
    agent
        .run(CapabilityContext::detached(), "go", &[])
        .await
        .expect("turn completes");
    assert!(
        seen.lock().expect("seen lock").is_none(),
        "a panicking gate must not authorize a writable tool"
    );
}
