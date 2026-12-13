//! Dispatch tests of a retired set's shutdown, and of what the context and the gate are told.

use super::*;
use capabilities_core::{Hooks, Lifecycle, RequestHooks, ToolGates, ToolResultHooks};

struct CountingShutdownCap(Arc<AtomicUsize>);

#[async_trait::async_trait]
impl Capability for CountingShutdownCap {
    fn name(&self) -> &'static str {
        "counting-shutdown"
    }
    fn hooks(&self) -> Hooks<'_> {
        Hooks {
            lifecycle: Some(self),
            ..Hooks::none()
        }
    }
}

#[async_trait::async_trait]
impl Lifecycle for CountingShutdownCap {
    async fn shutdown(&self, _reason: capabilities_core::SessionEndReason) {
        self.0.fetch_add(1, HookOrdering::SeqCst);
    }
}

#[tokio::test]
async fn shutdown_retired_skips_capabilities_shared_with_the_successor() {
    let kept_count = Arc::new(AtomicUsize::new(0));
    let retired_count = Arc::new(AtomicUsize::new(0));
    let kept: Arc<dyn Capability> = Arc::new(CountingShutdownCap(kept_count.clone()));
    let retired: Arc<dyn Capability> = Arc::new(CountingShutdownCap(retired_count.clone()));
    let added: Arc<dyn Capability> = Arc::new(CountingShutdownCap(Arc::new(AtomicUsize::new(0))));

    let previous = CapabilitySet::from(vec![kept.clone(), retired]);
    let successor = CapabilitySet::from(vec![kept, added]);
    previous
        .shutdown_retired(&successor, ShutdownBoundary::AgentShutdown)
        .await;

    assert_eq!(kept_count.load(HookOrdering::SeqCst), 0);
    assert_eq!(retired_count.load(HookOrdering::SeqCst), 1);
}

/// Records the limits and engine profile a request hook is handed.
struct ModelFactsCap(Arc<HookMutex<Vec<(model::ModelLimits, model::EngineProfile)>>>);

#[async_trait::async_trait]
impl Capability for ModelFactsCap {
    fn name(&self) -> &'static str {
        "model-facts"
    }
    fn hooks(&self) -> Hooks<'_> {
        Hooks {
            request: Some(self),
            ..Hooks::none()
        }
    }
}

#[async_trait::async_trait]
impl RequestHooks for ModelFactsCap {
    async fn before_request(&self, ctx: &CapabilityContext, _edit: &mut RequestEdit<'_>) {
        self.0
            .lock()
            .expect("log lock")
            .push((ctx.model.limits, ctx.model.engine_profile));
    }
}

/// A capability reads the model's engine profile beside its limits from the
/// context of every request the run sends.
#[tokio::test]
async fn the_context_carries_the_models_limits_and_engine_profile() {
    let seen = Arc::default();
    let model = ScriptedModel::new(vec![text_turn("done")]);
    let limits = model.limits();
    let agent = Arc::new(
        Runner::<CapabilityContext, String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .capabilities(vec![Arc::new(ModelFactsCap(Arc::clone(&seen)))])
            .build()
            .expect("test agent has a model"),
    );
    agent
        .run_request(CapabilityContext::detached(), RunRequest::prompt("go"))
        .await
        .expect("run succeeds");
    let seen = seen.lock().expect("log lock");
    assert_eq!(*seen, [(limits, scripted_profile())]);
}

type OwnerSeen = Arc<HookMutex<Vec<(&'static str, Option<String>, Option<String>)>>>;

/// A gate and an after hook that record what the tool of each call belongs to
/// and the name it has at home.
struct OwnerSeenGate(OwnerSeen);

#[async_trait::async_trait]
impl Capability for OwnerSeenGate {
    fn name(&self) -> &'static str {
        "owner-seen"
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
impl ToolResultHooks for OwnerSeenGate {
    async fn after_tool(
        &self,
        ctx: &CapabilityContext,
        _name: &str,
        _args: &serde_json::Value,
        _result: &mut String,
    ) {
        self.0.lock().expect("seen lock").push((
            "after",
            ctx.call.owner.clone(),
            ctx.call.home.clone(),
        ));
    }
}

#[async_trait::async_trait]
impl ToolGates for OwnerSeenGate {
    async fn before_tool(
        &self,
        ctx: &CapabilityContext,
        _name: &str,
        _read_only: bool,
        _args: &mut serde_json::Value,
    ) -> ToolGate {
        self.0.lock().expect("seen lock").push((
            "before",
            ctx.call.owner.clone(),
            ctx.call.home.clone(),
        ));
        ToolGate::Proceed
    }
}

/// The run loop hands the gate and the after hooks what the tool of the call
/// belongs to (`ToolDef::owner`), so a session rule can be bound to it, and the
/// name it has at home (`ToolDef::home_name`), which a plugin's hook is asked
/// about too; a tool that declared none has none.
#[tokio::test]
async fn the_gate_is_told_what_the_tool_of_the_call_belongs_to() {
    let seen: OwnerSeen = Arc::new(HookMutex::new(Vec::new()));
    let owned = Tool::from_def(
        ToolDef::new(
            "owned",
            "belongs to a server",
            serde_json::json!({"type":"object","properties":{}}),
        )
        .owned_by("acme/acme\nowned")
        .at_home("mcp__acme__owned"),
        |_ctx: CapabilityContext, _args: serde_json::Value| async {
            Ok::<String, String>(r#"{"code":"ok"}"#.to_string())
        },
    )
    .read_only();
    let model = ScriptedModel::new(vec![
        call_turn("c1", "owned", "{}"),
        call_turn("c2", "do_it", "{}"),
        text_turn("done"),
    ]);
    let agent = Arc::new(
        Runner::<CapabilityContext, String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .tool(owned)
            .tool(recording_tool(Arc::new(HookMutex::new(None))))
            .capabilities(vec![Arc::new(OwnerSeenGate(seen.clone()))])
            .build()
            .expect("test agent has a model"),
    );
    agent
        .run_request(CapabilityContext::detached(), RunRequest::prompt("go"))
        .await
        .expect("run succeeds");
    let owned = |phase| {
        (
            phase,
            Some("acme/acme\nowned".to_owned()),
            Some("mcp__acme__owned".to_owned()),
        )
    };
    assert_eq!(
        *seen.lock().unwrap(),
        [
            owned("before"),
            owned("after"),
            ("before", None, None),
            ("after", None, None)
        ]
    );
}
