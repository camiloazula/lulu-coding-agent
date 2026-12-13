//! Dispatch tests of the hook traits: a capability that names a trait in `hooks()` is asked
//! through it and never through the `Capability` method; one that names none is asked as before;
//! a `hooks()` that panics is that hook's panic, held to its fail-safe value.

use super::*;
use capabilities_core::{
    FinishHooks, Hooks, Lifecycle, RequestHooks, SessionEndReason, SlashCommands, ToolGates,
    ToolResultHooks, TurnAbort, TurnHooks,
};

/// A capability that names all seven hook traits and logs `"traits:{hook}"`
/// from each. Its `Capability` hook methods panic: a call to one is a
/// dispatcher that did not ask the trait, and its fail-safe value shows.
struct TraitCap {
    log: Log,
}

impl TraitCap {
    fn push(&self, hook: &str) {
        self.log
            .lock()
            .expect("log lock")
            .push(format!("traits:{hook}"));
    }
}

const OLD: &str = "a Capability hook method was asked although hooks() names its trait";

#[async_trait::async_trait]
impl Capability for TraitCap {
    fn name(&self) -> &'static str {
        "traits"
    }
    fn hooks(&self) -> Hooks<'_> {
        Hooks {
            turn: Some(self),
            request: Some(self),
            gates: Some(self),
            results: Some(self),
            finish: Some(self),
            slash: Some(self),
            lifecycle: Some(self),
        }
    }
    async fn reset_session(&self, _source: SessionSource) {
        panic!("{OLD}");
    }
    async fn shutdown(&self, _reason: SessionEndReason) {
        panic!("{OLD}");
    }
    fn slash_commands(&self) -> &[SlashCmd] {
        panic!("{OLD}");
    }
    fn dynamic_slash_commands(&self, _ctx: &CapabilityContext) -> Vec<SlashCommandSpec> {
        panic!("{OLD}");
    }
    async fn handle_slash(
        &self,
        _verb: &str,
        _arg: &str,
        _ctx: &CapabilityContext,
    ) -> SlashOutcome {
        panic!("{OLD}");
    }
    async fn before_turn(&self, _ctx: &CapabilityContext) -> Result<(), String> {
        panic!("{OLD}");
    }
    async fn after_turn(&self, _ctx: &CapabilityContext) {
        panic!("{OLD}");
    }
    async fn before_request(&self, _ctx: &CapabilityContext, _edit: &mut RequestEdit<'_>) {
        panic!("{OLD}");
    }
    async fn before_tool(
        &self,
        _ctx: &CapabilityContext,
        _name: &str,
        _read_only: bool,
        _args: &mut serde_json::Value,
    ) -> ToolGate {
        panic!("{OLD}");
    }
    async fn before_tool_interactive(
        &self,
        _ctx: &CapabilityContext,
        _name: &str,
        _read_only: bool,
        _args: &mut serde_json::Value,
    ) -> ToolGate {
        panic!("{OLD}");
    }
    async fn before_tool_egress(
        &self,
        _ctx: &CapabilityContext,
        _name: &str,
        _read_only: bool,
        _args: &mut serde_json::Value,
    ) -> ToolGate {
        panic!("{OLD}");
    }
    async fn tool_hooks_skip(&self, _ctx: &CapabilityContext, _from: &str, _to: &str) -> bool {
        panic!("{OLD}");
    }
    async fn after_tool(
        &self,
        _ctx: &CapabilityContext,
        _name: &str,
        _args: &serde_json::Value,
        _result: &mut String,
    ) {
        panic!("{OLD}");
    }
    async fn before_finish(&self, _ctx: &CapabilityContext, _output: &str) -> OutputVerdict {
        panic!("{OLD}");
    }
    async fn after_finish(&self, _ctx: &CapabilityContext, _answer: &mut String) {
        panic!("{OLD}");
    }
    async fn finish_note(&self, _ctx: &CapabilityContext, _answer: &str) -> Option<String> {
        panic!("{OLD}");
    }
}

#[async_trait::async_trait]
impl TurnHooks for TraitCap {
    async fn before_turn(&self, _ctx: &CapabilityContext) -> Result<(), TurnAbort> {
        self.push("before_turn");
        Ok(())
    }
    async fn after_turn(&self, _ctx: &CapabilityContext) {
        self.push("after_turn");
    }
}

#[async_trait::async_trait]
impl RequestHooks for TraitCap {
    async fn before_request(&self, _ctx: &CapabilityContext, edit: &mut RequestEdit<'_>) {
        self.push("before_request");
        edit.system_suffix.push_str("[traits]");
    }
}

#[async_trait::async_trait]
impl ToolGates for TraitCap {
    async fn before_tool(
        &self,
        _ctx: &CapabilityContext,
        _name: &str,
        _read_only: bool,
        _args: &mut serde_json::Value,
    ) -> ToolGate {
        self.push("before_tool");
        ToolGate::Proceed
    }
    async fn before_tool_interactive(
        &self,
        _ctx: &CapabilityContext,
        _name: &str,
        _read_only: bool,
        _args: &mut serde_json::Value,
    ) -> ToolGate {
        self.push("before_tool_interactive");
        ToolGate::Allow
    }
    async fn before_tool_egress(
        &self,
        _ctx: &CapabilityContext,
        _name: &str,
        _read_only: bool,
        _args: &mut serde_json::Value,
    ) -> ToolGate {
        self.push("before_tool_egress");
        ToolGate::Proceed
    }
    async fn tool_hooks_skip(&self, _ctx: &CapabilityContext, _from: &str, _to: &str) -> bool {
        self.push("tool_hooks_skip");
        false
    }
}

#[async_trait::async_trait]
impl ToolResultHooks for TraitCap {
    async fn after_tool(
        &self,
        _ctx: &CapabilityContext,
        _name: &str,
        _args: &serde_json::Value,
        result: &mut String,
    ) {
        self.push("after_tool");
        result.push_str(" [traits]");
    }
}

#[async_trait::async_trait]
impl FinishHooks for TraitCap {
    async fn before_finish(&self, _ctx: &CapabilityContext, _output: &str) -> OutputVerdict {
        self.push("before_finish");
        OutputVerdict::Retry("again".into())
    }
    async fn after_finish(&self, _ctx: &CapabilityContext, answer: &mut String) {
        self.push("after_finish");
        answer.push_str(" [traits]");
    }
    async fn finish_note(&self, _ctx: &CapabilityContext, _answer: &str) -> Option<String> {
        self.push("finish_note");
        Some("noted".into())
    }
}

#[async_trait::async_trait]
impl SlashCommands for TraitCap {
    fn slash_commands(&self) -> &[SlashCmd] {
        X_COMMANDS
    }
    fn dynamic_slash_commands(&self, _ctx: &CapabilityContext) -> Vec<SlashCommandSpec> {
        vec![SlashCommandSpec::new("later", "dynamic")]
    }
    async fn handle_slash(&self, verb: &str, arg: &str, _ctx: &CapabilityContext) -> SlashOutcome {
        self.push("handle_slash");
        SlashOutcome::SysMsg(format!("{verb} {arg}"))
    }
}

#[async_trait::async_trait]
impl Lifecycle for TraitCap {
    async fn reset_session(&self, source: SessionSource) {
        self.push(&format!("reset_session:{source:?}"));
    }
    async fn shutdown(&self, reason: SessionEndReason) {
        self.push(&format!("shutdown:{reason:?}"));
    }
}

/// A capability whose `hooks()` panics, with no hook of its own.
struct PanicHooks;

impl Capability for PanicHooks {
    fn name(&self) -> &'static str {
        "panics"
    }
    fn hooks(&self) -> Hooks<'_> {
        panic!("hooks() panicked");
    }
}

/// A set of `first`, then `OrderCap` `"old"`, which names no trait.
fn set_of(first: Arc<dyn Capability>, log: &Log) -> CapabilitySet {
    CapabilitySet::from(vec![first, OrderCap::arc("old", log)])
}

fn taken(log: &Log) -> Vec<String> {
    std::mem::take(&mut *log.lock().expect("log lock"))
}

#[tokio::test]
async fn a_named_trait_is_asked_and_a_capability_naming_none_is_asked_as_before() {
    let log: Log = Arc::default();
    let set = set_of(Arc::new(TraitCap { log: log.clone() }), &log);
    let ctx = CapabilityContext::detached();

    assert!(set.before_turn(&ctx).await.is_ok());
    assert!(matches!(gate(&set, false).await, GateOutcome::Allowed));
    let mut result = "out".to_string();
    set.after_tool(&ctx, "do_it", &serde_json::json!({}), &mut result)
        .await;
    assert_eq!(result, "out [traits]");
    assert!(!set.tool_hooks_skip(&ctx, "bash", "read").await);
    let veto = set.before_finish(&ctx, "done").await.expect("a retry");
    assert_eq!(
        (veto.capability.as_str(), veto.feedback.as_str()),
        ("traits", "again")
    );
    let mut answer = "done".to_string();
    set.after_finish(&ctx, &mut answer).await;
    assert_eq!(answer, "done [traits] [old]");
    assert_eq!(
        set.finish_notes(&ctx, &answer).await,
        ["noted", "old saw done [traits] [old]"]
    );
    set.after_turn(&ctx, "after_turn").await;
    assert_eq!(
        taken(&log),
        [
            "traits:before_turn",
            "old:before_turn",
            "traits:before_tool",
            "old:before_tool",
            "traits:before_tool_interactive",
            "traits:before_tool_egress",
            "traits:after_tool",
            "old:after_tool",
            "traits:tool_hooks_skip",
            "traits:before_finish",
            "traits:after_finish",
            "old:after_finish",
            "traits:finish_note",
            "old:finish_note",
            "old:after_turn",
            "traits:after_turn",
        ]
    );

    let listed: Vec<String> = set
        .slash_commands(&ctx)
        .into_iter()
        .map(|command| command.name)
        .collect();
    assert_eq!(listed, ["x", "later"]);
    let handled = set.handle_slash("ex", "arg", &ctx).await;
    assert!(matches!(handled, Ok(SlashOutcome::SysMsg(text)) if text == "x arg"));
    set.reset_session(SessionSource::Resume).await;
    set.shutdown(ShutdownBoundary::BundleRebuild).await;
    assert_eq!(
        taken(&log),
        [
            "traits:handle_slash",
            "traits:reset_session:Resume",
            "traits:shutdown:BundleRebuild",
        ]
    );
}

#[tokio::test]
async fn a_named_request_hook_edits_the_request_before_the_next_capability() {
    let log: Log = Arc::default();
    let agent = Runner::<CapabilityContext, String>::builder()
        .model_arc(Arc::new(ScriptedModel::new(vec![text_turn("done")])))
        .system_prompt("sys")
        .capabilities(vec![
            Arc::new(TraitCap { log: log.clone() }) as Arc<dyn Capability>,
            OrderCap::arc("old", &log),
        ])
        .build()
        .expect("test agent has a model");
    let (preview, _tools) = agent
        .preview_request(&CapabilityContext::detached(), &[])
        .await;
    let system = preview.first().expect("a system message").text_content();
    assert!(system.ends_with("[traits] [old]"), "got {system:?}");
    assert_eq!(taken(&log), ["traits:before_request", "old:before_request"]);
}

#[tokio::test]
async fn a_panicking_hooks_is_each_hooks_panic_and_not_the_runs() {
    let log: Log = Arc::default();
    let set = set_of(Arc::new(PanicHooks), &log);
    let ctx = CapabilityContext::detached();

    let abort = set.before_turn(&ctx).await.expect_err("the turn aborts");
    assert_eq!(
        (abort.capability.as_str(), abort.reason.as_str()),
        ("panics", "hook panicked")
    );
    let GateOutcome::Denied { reason, .. } = gate(&set, true).await else {
        panic!("a gate whose hooks() panics denies the call");
    };
    assert!(
        reason.contains("the panics gate failed (before_tool panicked)"),
        "{reason}"
    );
    let mut result = "out".to_string();
    set.after_tool(&ctx, "do_it", &serde_json::json!({}), &mut result)
        .await;
    assert_eq!(result, "out");
    assert!(set.tool_hooks_skip(&ctx, "bash", "read").await);
    assert!(set.before_finish(&ctx, "done").await.is_none());
    let mut answer = "done".to_string();
    set.after_finish(&ctx, &mut answer).await;
    assert_eq!(answer, "done [old]");
    assert_eq!(
        set.finish_notes(&ctx, &answer).await,
        ["old saw done [old]"]
    );
    assert!(set.slash_commands(&ctx).is_empty());
    let handled = set.handle_slash("ex", "arg", &ctx).await;
    assert!(
        matches!(&handled, Err(text) if text == "Unknown command: /ex"),
        "a listing that panics owns no verb: {handled:?}"
    );
    set.reset_session(SessionSource::New).await;
    set.shutdown(ShutdownBoundary::AgentShutdown).await;
    set.after_turn(&ctx, "after_turn").await;
    assert_eq!(
        taken(&log),
        [
            "old:after_tool",
            "old:before_finish",
            "old:after_finish",
            "old:finish_note",
            "old:after_turn"
        ],
        "the capability beside it is asked as before"
    );
}

#[tokio::test]
async fn a_panicking_hooks_leaves_the_request_to_the_next_capability() {
    let log: Log = Arc::default();
    let agent = Runner::<CapabilityContext, String>::builder()
        .model_arc(Arc::new(ScriptedModel::new(vec![text_turn("done")])))
        .system_prompt("sys")
        .capabilities(vec![
            Arc::new(PanicHooks) as Arc<dyn Capability>,
            OrderCap::arc("old", &log),
        ])
        .build()
        .expect("test agent has a model");
    let (preview, _tools) = agent
        .preview_request(&CapabilityContext::detached(), &[])
        .await;
    let system = preview.first().expect("a system message").text_content();
    assert!(system.ends_with("[old]"), "got {system:?}");
    assert_eq!(taken(&log), ["old:before_request"]);
}
