//! `run_request` hands each event to its caller's sink before the loop goes
//! on: no queue of the run's own stands between them, so what the loop does
//! next (a gate that asks a person about the call) comes after it.

use super::*;
use tokio::sync::mpsc;

/// The kinds of the events waiting in the caller's channel, each time a gate
/// ran.
type Found = Arc<HookMutex<Vec<Vec<String>>>>;

/// Looks at the caller's channel when it gates a call, as a question asked
/// there would be sent beside it.
struct LooksAtTheSink {
    caller: Arc<HookMutex<mpsc::Receiver<RunEvent<String>>>>,
    found: Found,
}

impl Capability for LooksAtTheSink {
    fn name(&self) -> &'static str {
        "looks-at-the-sink"
    }

    fn hooks(&self) -> Hooks<'_> {
        Hooks {
            gates: Some(self),
            ..Hooks::none()
        }
    }
}

#[async_trait::async_trait]
impl ToolGates for LooksAtTheSink {
    async fn before_tool_interactive(
        &self,
        _ctx: &CapabilityContext,
        _name: &str,
        _read_only: bool,
        _args: &mut serde_json::Value,
    ) -> ToolGate {
        let mut caller = self.caller.lock().expect("the caller's channel");
        let mut kinds = Vec::new();
        while let Ok(event) = caller.try_recv() {
            kinds.push(
                format!("{event:?}")
                    .chars()
                    .take_while(char::is_ascii_alphanumeric)
                    .collect(),
            );
        }
        self.found.lock().expect("found").push(kinds);
        ToolGate::Allow
    }
}

/// The gate runs once the call's start, and all the run sent before it, is
/// in the caller's channel.
#[tokio::test]
async fn a_gate_runs_after_the_caller_has_the_calls_start() {
    let (tx, rx) = mpsc::channel(256);
    let found = Found::default();
    let seen = Arc::new(HookMutex::new(None));
    let model = ScriptedModel::new(vec![call_turn("c1", "do_it", "{}"), text_turn("done")]);
    let agent = Arc::new(
        Runner::<CapabilityContext, String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .tool(recording_tool(seen.clone()))
            .capabilities(vec![Arc::new(LooksAtTheSink {
                caller: Arc::new(HookMutex::new(rx)),
                found: found.clone(),
            })])
            .build()
            .expect("test agent has a model"),
    );

    agent
        .run_request(
            CapabilityContext::detached(),
            RunRequest::prompt("go").events(tx),
        )
        .await
        .expect("the run ends");

    assert!(seen.lock().expect("seen").is_some(), "the call ran");
    let found = found.lock().expect("found").clone();
    assert_eq!(found.len(), 1, "one call gated: {found:?}");
    assert_eq!(
        found[0].first().map(String::as_str),
        Some("RequestStart"),
        "{found:?}"
    );
    assert_eq!(
        found[0].last().map(String::as_str),
        Some("ToolStart"),
        "{found:?}"
    );
}
