//! Dispatch tests of what each run hook is handed in its context: which
//! session, run, model and call facts are set at which hook.

use super::*;
use capabilities_core::{
    FinishHooks, Hooks, RequestHooks, ToolGates, ToolResultHooks, TurnAbort, TurnHooks,
};

/// A capability that writes down, per run hook, what its context holds.
struct ContextSeen(Log);

impl ContextSeen {
    fn see(&self, hook: &str, ctx: &CapabilityContext) {
        let folders: Vec<_> = ctx
            .session
            .workspace_dirs
            .iter()
            .map(|folder| folder.display().to_string())
            .collect();
        let guarded: Vec<_> = ctx.call.guarded.iter().map(|arg| arg.arg).collect();
        let line = format!(
            "{hook}: session={} folders={folders:?} run={} step={} usage={}/{} \
             model={}/{:?} handle={} limits={} dry_run={} stop={:?} | call={} \
             decision={:?} guarded={guarded:?} owner={:?} home={:?} progress={}",
            ctx.session.id,
            ctx.run.id,
            ctx.run.step,
            ctx.run.usage.input_tokens,
            ctx.run.usage.output_tokens,
            ctx.model.name,
            ctx.model.provider.as_ref().map(ToString::to_string),
            ctx.model.handle.is_some(),
            ctx.model.limits != model::ModelLimits::UNKNOWN,
            ctx.run.dry_run,
            ctx.run.stop_reason,
            ctx.call.id,
            ctx.call.decision,
            ctx.call.owner,
            ctx.call.home,
            ctx.call.progress.is_some(),
        );
        self.0.lock().expect("log lock").push(line);
    }
}

#[async_trait::async_trait]
impl Capability for ContextSeen {
    fn name(&self) -> &'static str {
        "context-seen"
    }
    fn hooks(&self) -> Hooks<'_> {
        Hooks {
            turn: Some(self),
            request: Some(self),
            gates: Some(self),
            results: Some(self),
            finish: Some(self),
            ..Hooks::none()
        }
    }
}

#[async_trait::async_trait]
impl FinishHooks for ContextSeen {
    async fn before_finish(&self, ctx: &CapabilityContext, _output: &str) -> OutputVerdict {
        self.see("before_finish", ctx);
        OutputVerdict::Accept
    }
    async fn after_finish(&self, ctx: &CapabilityContext, _answer: &mut String) {
        self.see("after_finish", ctx);
    }
    async fn finish_note(&self, ctx: &CapabilityContext, _answer: &str) -> Option<String> {
        self.see("finish_note", ctx);
        None
    }
}

#[async_trait::async_trait]
impl ToolResultHooks for ContextSeen {
    async fn after_tool(
        &self,
        ctx: &CapabilityContext,
        _name: &str,
        _args: &serde_json::Value,
        _result: &mut String,
    ) {
        self.see("after_tool", ctx);
    }
}

#[async_trait::async_trait]
impl ToolGates for ContextSeen {
    async fn before_tool(
        &self,
        ctx: &CapabilityContext,
        _name: &str,
        _read_only: bool,
        _args: &mut serde_json::Value,
    ) -> ToolGate {
        self.see("before_tool", ctx);
        ToolGate::Proceed
    }
    async fn before_tool_interactive(
        &self,
        ctx: &CapabilityContext,
        _name: &str,
        _read_only: bool,
        _args: &mut serde_json::Value,
    ) -> ToolGate {
        self.see("before_tool_interactive", ctx);
        ToolGate::Proceed
    }
    async fn before_tool_egress(
        &self,
        ctx: &CapabilityContext,
        _name: &str,
        _read_only: bool,
        _args: &mut serde_json::Value,
    ) -> ToolGate {
        self.see("before_tool_egress", ctx);
        ToolGate::Proceed
    }
    async fn tool_hooks_skip(&self, ctx: &CapabilityContext, _from: &str, _to: &str) -> bool {
        self.see("tool_hooks_skip", ctx);
        false
    }
}

#[async_trait::async_trait]
impl RequestHooks for ContextSeen {
    async fn before_request(&self, ctx: &CapabilityContext, _edit: &mut RequestEdit<'_>) {
        self.see("before_request", ctx);
    }
}

#[async_trait::async_trait]
impl TurnHooks for ContextSeen {
    async fn before_turn(&self, ctx: &CapabilityContext) -> Result<(), TurnAbort> {
        self.see("before_turn", ctx);
        Ok(())
    }
    async fn after_turn(&self, ctx: &CapabilityContext) {
        self.see("after_turn", ctx);
    }
}

/// One turn with one tool call: the session's, the run's id and the model's
/// facts reach every hook; the step and the usage so far every hook between
/// `before_turn` and `after_turn`, which see step 0; the stop reason
/// `before_finish` only; the call's facts the three gates and `after_tool`
/// only, `after_tool` without the guarded arguments.
#[tokio::test]
async fn each_hook_is_handed_the_facts_of_its_place_in_the_run() {
    let log: Log = Arc::default();
    let tool = Tool::from_def(
        ToolDef::new(
            "look",
            "looks at a file",
            serde_json::json!({
                "type": "object",
                "properties": {"path": {"type": "string", "description": "the file"}}
            }),
        )
        .owned_by("acme")
        .at_home("acme_look")
        .guarding([model::GuardedArg::path_read("path")]),
        |_ctx: CapabilityContext, _args: serde_json::Value| async {
            Ok::<String, String>(r#"{"code":"ok"}"#.to_string())
        },
    )
    .read_only();
    let mut first = call_turn("c1", "look", r#"{"path":"a.txt"}"#);
    if let Some(StreamEvent::Done { usage, .. }) = first.last_mut() {
        usage.input_tokens = 10;
        usage.output_tokens = 5;
    }
    let model = ScriptedModel::new(vec![first, text_turn("done")]);
    let agent = Arc::new(
        Runner::<CapabilityContext, String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .tool(tool)
            .capabilities(vec![Arc::new(ContextSeen(log.clone()))])
            .build()
            .expect("test agent has a model"),
    );
    let mut ctx = CapabilityContext::detached();
    ctx.session.id = Arc::from("s1");
    ctx.run.id = Arc::from("r1");
    ctx.session.workspace_dirs = Arc::from([std::path::PathBuf::from("/work")]);
    agent
        .run_request(ctx, RunRequest::prompt("go"))
        .await
        .expect("run succeeds");

    let run = "session=s1 folders=[\"/work\"] run=r1";
    let model = "model=scripted-mock/None handle=true limits=true dry_run=false";
    let no_call = "call= decision=None guarded=[] owner=None home=None progress=false";
    let owner = "owner=Some(\"acme\") home=Some(\"acme_look\") progress=false";
    let call = format!("call=c1 decision=None guarded=[\"path\"] {owner}");
    let after_call = format!("call=c1 decision=None guarded=[] {owner}");
    let expected = [
        format!("before_turn: {run} step=0 usage=0/0 {model} stop=None | {no_call}"),
        format!("before_request: {run} step=1 usage=0/0 {model} stop=None | {no_call}"),
        format!("before_tool: {run} step=1 usage=10/5 {model} stop=None | {call}"),
        format!("before_tool_interactive: {run} step=1 usage=10/5 {model} stop=None | {call}"),
        format!("before_tool_egress: {run} step=1 usage=10/5 {model} stop=None | {call}"),
        format!("after_tool: {run} step=1 usage=10/5 {model} stop=None | {after_call}"),
        format!("before_request: {run} step=2 usage=10/5 {model} stop=None | {no_call}"),
        format!("before_finish: {run} step=2 usage=10/5 {model} stop=Some(EndTurn) | {no_call}"),
        format!("after_finish: {run} step=2 usage=10/5 {model} stop=None | {no_call}"),
        format!("finish_note: {run} step=2 usage=10/5 {model} stop=None | {no_call}"),
        format!("after_turn: {run} step=0 usage=0/0 {model} stop=None | {no_call}"),
    ];
    assert_eq!(*log.lock().expect("log lock"), expected);
}
