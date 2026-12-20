//! Unit tests for the agent run-loop ([`super`]). Topic modules live in
//! `run/tests/` so each behavioral area stays readable without changing
//! the production module's visibility.
use super::*;
use capabilities_core::{
    FinishHooks, Hooks, RequestHooks, ToolGates, ToolResultHooks, TurnAbort, TurnHooks,
};
use model::StopReason;
use scripted_model::{off_switch_profile, scripted_profile, ScriptedModel};
use std::sync::atomic::AtomicU32 as HookU32;
use std::sync::atomic::Ordering as HookOrdering;
use std::sync::Mutex;

/// What a guard's words look like in a request: lulu's own note, under its
/// label, of the guard's kind.
fn notice(kind: crate::NudgeKind, words: &str) -> String {
    capabilities_core::lulu_notice(kind.id(), words)
}

/// A sent-back answer's note ([`reply::bounce::note`]) as the model reads it.
fn sent_back_note(words: &str) -> String {
    capabilities_core::lulu_notice(reply::bounce::SENT_BACK_KIND, words)
}

fn fake_anthropic_key() -> String {
    [
        "sk-ant-api03-",
        "aB3dEf6GhIjKlM9nOpQrStUvWxYz",
        "12cD3456eF7gH8",
    ]
    .concat()
}

fn fake_password_assignment() -> String {
    "password=fixture-secret-value".to_string()
}

fn assert_messages_byte_identical(actual: &[Message], expected: &[Message]) {
    let actual = serde_json::to_value(actual).expect("messages serialize");
    let expected = serde_json::to_value(expected).expect("messages serialize");
    assert_eq!(actual, expected);
}

/// Every tool result of a run, in order, as the model was first sent it: the
/// body in the first request that carries it. The turn's saved messages hold
/// the model's later view of them (a read superseded by an edit, a failure
/// cut once answered), so a test of what a tool returned reads this.
fn results_as_sent(requests: &[CompletionRequest]) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    let mut results = Vec::new();
    for part in requests
        .iter()
        .flat_map(|request| &request.messages)
        .flat_map(|message| &message.parts)
    {
        if let Part::ToolResult { call_id, content } = part {
            if seen.insert(call_id.clone()) {
                results.push(content.to_string());
            }
        }
    }
    results
}

/// Each request's number and how it ended (`RunEvent::RequestEnd`), in the
/// order they ended.
fn endings(events: &[RunEvent<String>]) -> Vec<(u32, RequestEnding)> {
    events
        .iter()
        .filter_map(|event| match event {
            RunEvent::RequestEnd { n, ending, .. } => Some((*n, *ending)),
            _ => None,
        })
        .collect()
}

/// `run`, with the events it sends to `rx` read while it goes, as a caller
/// must (the loop waits for room in the caller's channel, so a test that read
/// only after the run returned would hold a run that sends more than the
/// channel holds): what the run gave, and every event it sent, in order.
async fn reading_events<T, E>(
    run: impl std::future::Future<Output = T>,
    rx: &mut mpsc::Receiver<E>,
) -> (T, Vec<E>) {
    tokio::pin!(run);
    let mut events = Vec::new();
    let result = loop {
        tokio::select! {
            result = &mut run => break result,
            Some(event) = rx.recv() => events.push(event),
        }
    };
    while let Ok(event) = rx.try_recv() {
        events.push(event);
    }
    (result, events)
}

fn call_turn(id: &str, name: &str, args: &str) -> Vec<StreamEvent> {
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

fn text_turn(text: &str) -> Vec<StreamEvent> {
    vec![
        StreamEvent::TextDelta(text.into()),
        StreamEvent::Done {
            usage: Usage::default(),
            stop: Some(StopReason::EndTurn),
        },
    ]
}

type HookMutex<T> = Mutex<T>;

/// Put `ctx`'s session in the permission `mode`, as `SetSessionSetting`
/// does. The mode lives in the session's own state, so tests that switch it
/// run in parallel without a lock.
fn set_session_mode(ctx: &CapabilityContext, mode: capability_permission::Mode) {
    ctx.session
        .state
        .set_live_setting(capability_permission::MODE_SETTING, mode.as_str());
}

fn recording_tool(seen: Arc<HookMutex<Option<serde_json::Value>>>) -> Tool<CapabilityContext> {
    Tool::from_def(
        ToolDef::new(
            "do_it",
            "does it",
            serde_json::json!({"type":"object","properties":{}}),
        ),
        move |_ctx: CapabilityContext, args: serde_json::Value| {
            let seen = seen.clone();
            async move {
                *seen.lock().expect("seen lock") = Some(args);
                Ok::<String, String>(r#"{"code":"ok"}"#.to_string())
            }
        },
    )
    .read_only()
}

struct AgentWorkspaceGuard {
    _lock: tokio::sync::OwnedMutexGuard<()>,
    root: std::path::PathBuf,
}

impl AgentWorkspaceGuard {
    async fn new(label: &str) -> Self {
        static WORKSPACE_LOCK: std::sync::OnceLock<Arc<tokio::sync::Mutex<()>>> =
            std::sync::OnceLock::new();
        let lock = WORKSPACE_LOCK
            .get_or_init(|| Arc::new(tokio::sync::Mutex::new(())))
            .clone()
            .lock_owned()
            .await;
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::SystemTime::UNIX_EPOCH)
            .map_or(0, |since_epoch| since_epoch.as_nanos());
        let root =
            std::env::temp_dir().join(format!("lulu-agent-{label}-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&root).expect("create temp workspace");
        Self { _lock: lock, root }
    }

    fn path(&self) -> &std::path::Path {
        &self.root
    }
}

impl Drop for AgentWorkspaceGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// A capability that records every lifecycle hook it receives (in order)
/// and can be configured to deny/rewrite a tool call or retry the final
/// output a fixed number of times. Used to assert the run loop fires the
/// hooks at the right points.
struct RecordingCap {
    log: Arc<HookMutex<Vec<String>>>,
    deny_tool: Option<&'static str>,
    inject_arg: bool,
    retries: Arc<HookU32>,
}

impl RecordingCap {
    fn new(log: Arc<HookMutex<Vec<String>>>) -> Self {
        Self {
            log,
            deny_tool: None,
            inject_arg: false,
            retries: Arc::new(HookU32::new(0)),
        }
    }
    fn push(&self, line: impl Into<String>) {
        self.log.lock().expect("log lock").push(line.into());
    }
}

impl Capability for RecordingCap {
    #[expect(
        clippy::unnecessary_literal_bound,
        reason = "the trait method returns &str, and this type's name is a fixed literal"
    )]
    fn name(&self) -> &str {
        "recording"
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
impl FinishHooks for RecordingCap {
    async fn before_finish(&self, _ctx: &CapabilityContext, _output: &str) -> OutputVerdict {
        self.push("before_finish");
        let left = self.retries.load(HookOrdering::SeqCst);
        if left > 0 {
            self.retries.store(left - 1, HookOrdering::SeqCst);
            OutputVerdict::Retry("try again".into())
        } else {
            OutputVerdict::Accept
        }
    }
    async fn after_finish(&self, _ctx: &CapabilityContext, _answer: &mut String) {
        self.push("after_finish");
    }
}

#[async_trait::async_trait]
impl ToolResultHooks for RecordingCap {
    async fn after_tool(
        &self,
        _ctx: &CapabilityContext,
        name: &str,
        _args: &serde_json::Value,
        _result: &mut String,
    ) {
        self.push(format!("after_tool:{name}"));
    }
}

#[async_trait::async_trait]
impl ToolGates for RecordingCap {
    async fn before_tool(
        &self,
        _ctx: &CapabilityContext,
        name: &str,
        _read_only: bool,
        args: &mut serde_json::Value,
    ) -> ToolGate {
        self.push(format!("before_tool:{name}"));
        if self.inject_arg {
            if let Some(obj) = args.as_object_mut() {
                obj.insert("injected".to_string(), serde_json::json!(true));
            }
        }
        if self.deny_tool == Some(name) {
            return ToolGate::deny("blocked by test");
        }
        ToolGate::Proceed
    }
}

#[async_trait::async_trait]
impl RequestHooks for RecordingCap {
    async fn before_request(&self, _ctx: &CapabilityContext, _edit: &mut RequestEdit<'_>) {
        self.push("before_request");
    }
}

#[async_trait::async_trait]
impl TurnHooks for RecordingCap {
    async fn before_turn(&self, _ctx: &CapabilityContext) -> Result<(), TurnAbort> {
        self.push("before_turn");
        Ok(())
    }
    async fn after_turn(&self, _ctx: &CapabilityContext) {
        self.push("after_turn");
    }
}

mod args_repeat;
mod auxiliary_model;
mod bad_model;
mod builder;
mod caller_sink;
mod deferred_approvals;
mod deprecated_entry_points;
mod dispatch_order;
mod engine_controls_thinking;
mod engine_off_switch;
mod error_words;
mod exits;
mod external_content;
mod finish_and_abort;
mod gate_phases;
mod hook_panics;
mod in_turn_compaction;
mod jittery_thought;
mod lifecycle_order;
mod memory_limit;
mod new_messages;
mod project_prompt;
mod recorded_loop;
mod recover;
mod redaction_order;
mod repeat_cutoff;
mod request_boundary;
mod request_events;
mod request_history;
mod request_sent;
mod run_limits;
mod sanitizer;
mod scripted_model;
mod sent_back;
mod settled_calls;
mod silent_stream;
mod streamed_tool_output;
mod strict_server;
mod structured_output;
mod thinking_cutoff;
mod thinking_repeat;
mod tool_failures;
mod tool_progress;
mod tool_search_note;
mod tool_spans;
