#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
use super::*;
use capabilities_core::{
    FinishHooks, Hooks, RequestHooks, ToolGates, ToolResultHooks, TurnAbort, TurnHooks,
};

/// A capability that panics in exactly one named hook (and behaves normally
/// in the others) — used to prove a hook panic is isolated, not fatal.
struct PanickyCap {
    at: &'static str,
}
impl Capability for PanickyCap {
    #[expect(
        clippy::unnecessary_literal_bound,
        reason = "the trait method returns &str, and this type's name is a fixed literal"
    )]
    fn name(&self) -> &str {
        "panicky"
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
impl FinishHooks for PanickyCap {
    async fn before_finish(&self, _ctx: &CapabilityContext, _o: &str) -> OutputVerdict {
        assert!(self.at != "before_finish", "boom");
        OutputVerdict::Accept
    }
    async fn after_finish(&self, _ctx: &CapabilityContext, _a: &mut String) {
        assert!(self.at != "after_finish", "boom");
    }
}

#[async_trait::async_trait]
impl ToolResultHooks for PanickyCap {
    async fn after_tool(
        &self,
        _ctx: &CapabilityContext,
        _n: &str,
        _a: &serde_json::Value,
        _r: &mut String,
    ) {
        assert!(self.at != "after_tool", "boom");
    }
}

#[async_trait::async_trait]
impl ToolGates for PanickyCap {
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
    async fn before_tool_interactive(
        &self,
        _ctx: &CapabilityContext,
        _n: &str,
        _ro: bool,
        _a: &mut serde_json::Value,
    ) -> ToolGate {
        assert!(self.at != "before_tool_interactive", "boom");
        ToolGate::Proceed
    }
    async fn before_tool_egress(
        &self,
        _ctx: &CapabilityContext,
        _n: &str,
        _ro: bool,
        _a: &mut serde_json::Value,
    ) -> ToolGate {
        assert!(self.at != "before_tool_egress", "boom");
        ToolGate::Proceed
    }
}

#[async_trait::async_trait]
impl RequestHooks for PanickyCap {
    async fn before_request(&self, _ctx: &CapabilityContext, _e: &mut RequestEdit<'_>) {
        assert!(self.at != "before_request", "boom");
    }
}

#[async_trait::async_trait]
impl TurnHooks for PanickyCap {
    async fn before_turn(&self, _ctx: &CapabilityContext) -> Result<(), TurnAbort> {
        assert!(self.at != "before_turn", "boom");
        Ok(())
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
            .run_request(CapabilityContext::detached(), RunRequest::prompt("go"))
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
    let result = agent
        .run_request(CapabilityContext::detached(), RunRequest::prompt("go"))
        .await;
    assert!(
        result.is_err(),
        "a panicking before_turn must abort the turn"
    );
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
        .run_request(CapabilityContext::detached(), RunRequest::prompt("go"))
        .await
        .expect("turn completes");
    assert!(
        seen.lock().expect("seen lock").is_none(),
        "a panicking gate must not authorize a writable tool"
    );
}

/// A panic in any phase of the tool gate is a denial, not an abstention: a
/// read-only tool, which runs when no gate objects, does not run past a gate
/// that failed (#629: a panic in the permission gate used to let a
/// read-only `web_fetch` through). The refusal says the gate failed.
#[tokio::test]
async fn a_panicking_gate_denies_even_a_read_only_tool_and_says_so() {
    for at in [
        "before_tool",
        "before_tool_interactive",
        "before_tool_egress",
    ] {
        let seen = Arc::new(HookMutex::new(None));
        let model = ScriptedModel::new(vec![call_turn("c1", "do_it", "{}"), text_turn("done")]);
        let agent = Arc::new(
            Runner::<CapabilityContext, String>::builder()
                .model_arc(Arc::new(model))
                .system_prompt("sys")
                .tool(recording_tool(seen.clone())) // read-only
                .capabilities(vec![Arc::new(PanickyCap { at })])
                .build()
                .expect("test agent has a model"),
        );
        agent
            .run_request(CapabilityContext::detached(), RunRequest::prompt("go"))
            .await
            .expect("turn completes");
        assert!(
            seen.lock().expect("seen lock").is_none(),
            "a panic in `{at}` must not let a read-only tool run"
        );

        let set = CapabilitySet::from(vec![Arc::new(PanickyCap { at }) as Arc<dyn Capability>]);
        for read_only in [true, false] {
            let outcome = set
                .gate(
                    &CapabilityContext::detached(),
                    "do_it",
                    read_only,
                    &mut serde_json::json!({}),
                )
                .await;
            assert!(
                matches!(&outcome, GateOutcome::Denied { reason, .. }
                    if reason.contains("gate failed") && reason.contains(at)),
                "`{at}` read_only={read_only}: {outcome:?}"
            );
        }
    }
}

/// Whether the code that is about to panic is inside a catch
/// ([`crate::panics::is_handled`]): what a process-wide panic hook would ask.
/// Recorded by the panicking code itself, so no test swaps the global hook.
static SEEN_BY_TOOL: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
static SEEN_BY_HOOK: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

/// 1 for handled, 2 for not.
fn record(into: &std::sync::atomic::AtomicU8) {
    let verdict = if crate::panics::is_handled() { 1 } else { 2 };
    into.store(verdict, HookOrdering::SeqCst);
}

/// A capability that records, then panics, in `after_tool`.
struct RecordingPanicCap;
impl Capability for RecordingPanicCap {
    #[expect(
        clippy::unnecessary_literal_bound,
        reason = "the trait method returns &str, and this type's name is a fixed literal"
    )]
    fn name(&self) -> &str {
        "recording-panic"
    }
    fn hooks(&self) -> Hooks<'_> {
        Hooks {
            results: Some(self),
            ..Hooks::none()
        }
    }
}

#[async_trait::async_trait]
impl ToolResultHooks for RecordingPanicCap {
    async fn after_tool(
        &self,
        _ctx: &CapabilityContext,
        _n: &str,
        _a: &serde_json::Value,
        _r: &mut String,
    ) {
        record(&SEEN_BY_HOOK);
        panic!("hook-panic-marker-5d21");
    }
}

fn explode() -> Result<String, String> {
    record(&SEEN_BY_TOOL);
    panic!("tool-panic-marker-7f3a")
}

/// A panic in a tool, or in a capability hook, is caught: the code that panics
/// runs inside a catch, which is what tells a frontend's panic hook to leave its
/// terminal in raw mode.
#[tokio::test]
async fn a_panic_the_dispatcher_catches_is_handled_when_it_is_raised() {
    let exploding = Tool::from_def(
        ToolDef::new(
            "do_it",
            "does it",
            serde_json::json!({"type":"object","properties":{}}),
        ),
        |_ctx: CapabilityContext, _args: serde_json::Value| async move { explode() },
    )
    .read_only();
    let model = ScriptedModel::new(vec![call_turn("c1", "do_it", "{}"), text_turn("done")]);
    let agent = Arc::new(
        Runner::<CapabilityContext, String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .tool(exploding)
            .capabilities(vec![Arc::new(RecordingPanicCap)])
            .build()
            .expect("test agent has a model"),
    );
    agent
        .run_request(CapabilityContext::detached(), RunRequest::prompt("go"))
        .await
        .expect("the turn completes");

    assert_eq!(
        SEEN_BY_TOOL.load(HookOrdering::SeqCst),
        1,
        "the tool's panic"
    );
    assert_eq!(
        SEEN_BY_HOOK.load(HookOrdering::SeqCst),
        1,
        "the hook's panic"
    );
}

/// Offers a shell, or panics in `provide` when `panics`.
struct ShellOffer {
    panics: bool,
}

struct QuietShell;

#[async_trait::async_trait]
impl capabilities_core::Shell for QuietShell {
    async fn run(&self, _ctx: &CapabilityContext, _command: &str, _timeout_secs: u32) -> String {
        String::new()
    }
}

impl Capability for ShellOffer {
    fn name(&self) -> &str {
        if self.panics {
            "panics"
        } else {
            "offers"
        }
    }
    fn provide(&self, out: &mut capabilities_core::Provided) {
        assert!(!self.panics, "provide blew up");
        out.provide::<dyn capabilities_core::Shell>(Arc::new(QuietShell));
    }
}

/// The shell lookup fails closed: when the first of two capabilities that
/// offer a shell panics in `provide`, there is no shell, not the second's.
#[test]
fn a_panicking_provide_ends_the_shell_lookup_with_none() {
    let set = CapabilitySet::from(vec![
        Arc::new(ShellOffer { panics: true }) as Arc<dyn Capability>,
        Arc::new(ShellOffer { panics: false }),
    ]);
    assert!(
        set.shell().is_none(),
        "the second capability's shell stood in"
    );
    let healthy = CapabilitySet::from(vec![
        Arc::new(ShellOffer { panics: false }) as Arc<dyn Capability>
    ]);
    assert!(
        healthy.shell().is_some(),
        "a capability that does not panic offers its shell"
    );
}
