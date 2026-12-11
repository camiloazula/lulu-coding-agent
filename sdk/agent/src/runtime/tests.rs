//! Unit tests for the agent run-loop ([`super`]). Topic modules live in
//! `runtime/tests/` so each behavioral area stays readable without changing
//! the production module's visibility.

use super::*;
use model::StopReason;
use std::sync::atomic::AtomicU32 as HookU32;
use std::sync::atomic::Ordering as HookOrdering;
use std::sync::Mutex;

/// What a guard's words look like in a request: lulu's own note, under its
/// label, of the guard's kind.
fn notice(kind: crate::NudgeKind, words: &str) -> String {
    capabilities_core::lulu_notice(kind.id(), words)
}

/// A sent-back answer's note ([`bounce::note`]) as the model reads it.
fn sent_back_note(words: &str) -> String {
    capabilities_core::lulu_notice(bounce::SENT_BACK_KIND, words)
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

/// Tool spans close into the JSON log at `info` and into any OTLP sink, so
/// their payload fields must stay empty unless `capture_payloads` is on, and
/// even then carry only redacted text.
#[test]
fn tool_span_payload_is_gated_and_redacted() {
    let before = providers::trace_payloads_enabled();
    let args = format!(
        r#"{{"command":"export ANTHROPIC_API_KEY={}"}}"#,
        fake_anthropic_key()
    );

    providers::set_trace_payloads(false);
    assert_eq!(
        tool_calls::span_payload(&args),
        None,
        "payloads off: nothing but sizes may reach the span"
    );

    providers::set_trace_payloads(true);
    let recorded = tool_calls::span_payload(&args).expect("payloads on: value recorded");
    assert!(
        recorded.contains("[redacted:api_key]"),
        "recorded payload must be scrubbed: {recorded}"
    );
    assert!(!recorded.contains("sk-ant-"), "raw key leaked: {recorded}");
    assert!(
        recorded.starts_with(r#"{"command":"export ANTHROPIC_API_KEY="#),
        "non-secret text is kept verbatim: {recorded}"
    );

    providers::set_trace_payloads(before);
}

/// The findings of a refused call follow the payload rule (#758): the rule
/// names are always recorded, the findings whole only with payload capture
/// on, and then scrubbed. The switch is an argument here, so this test reads
/// no process-wide flag.
#[test]
fn a_refusals_findings_on_the_span_are_gated_and_redacted() {
    let risks = [
        model::RiskFinding {
            rule: "delete".to_string(),
            reason: "deletes your home directory".to_string(),
            target: Some("~".to_string()),
            instead: None,
        },
        model::RiskFinding {
            rule: "pipe_to_shell".to_string(),
            reason: "runs a download as a script".to_string(),
            target: Some(format!(
                "curl https://x.test/ -H 'x-api-key: {}'",
                fake_anthropic_key()
            )),
            instead: Some("download it and read it first".to_string()),
        },
    ];
    assert_eq!(
        tool_gate::span_findings(&[], true),
        None,
        "no finding, no field"
    );
    assert_eq!(
        tool_gate::span_findings(&risks, false),
        Some(("delete,pipe_to_shell".to_string(), None)),
        "payloads off: the rule names alone"
    );
    let (rules, findings) = tool_gate::span_findings(&risks, true).expect("two findings");
    assert_eq!(rules, "delete,pipe_to_shell");
    let findings = findings.expect("payloads on: the findings whole");
    assert!(
        findings.contains(r#""rule":"delete""#)
            && findings.contains(r#""reason":"deletes your home directory""#)
            && findings.contains(r#""target":"~""#)
            && findings.contains(r#""instead":"download it and read it first""#),
        "{findings}"
    );
    assert!(
        findings.contains("[redacted:api_key]") && !findings.contains("sk-ant-"),
        "the findings must be scrubbed: {findings}"
    );
}

#[test]
fn builder_reports_a_missing_model() {
    let error = Runner::<(), String>::builder()
        .build()
        .err()
        .expect("a model-less agent must not be constructed");

    assert_eq!(error, RunnerBuildError::MissingModel);
}

/// One assistant turn's worth of frames, replayed in order across model
/// calls. The model also records every `CompletionRequest` it receives so
/// a test can assert that a repair user-message was injected before the
/// next call (the retry the model "saw").
struct ScriptedModel {
    turns: Mutex<std::collections::VecDeque<Vec<StreamEvent>>>,
    calls: Arc<std::sync::atomic::AtomicU32>,
    requests: Arc<Mutex<Vec<CompletionRequest>>>,
    context_window: usize,
    /// The most one reply may generate, as an engine reports it.
    output_cap: Option<usize>,
    /// The calls (0-based) whose stream breaks in the middle of a tool call:
    /// their scripted frames arrive without the closing `Done`, then a
    /// `Truncated` stream error (a `BrokenCall` one when `truncation` names
    /// the server's own code).
    truncated_calls: Vec<u32>,
    /// The server's own code and message for the error a broken stream ends
    /// in, when a test gives them (oMLX's `invalid_tool_call`).
    truncation: Option<(&'static str, &'static str)>,
    /// The calls (0-based) that fail at once with a provider error the run
    /// does not retry.
    failing_calls: Vec<u32>,
    /// The calls (0-based) that fail at once with the error the paired
    /// function builds (`ModelError` is not `Clone`).
    erroring_calls: Vec<(u32, fn() -> model::ModelError)>,
    /// The calls (0-based) whose `Done` reports a prompt size: the paired
    /// factor times lulu's own estimate of the request, as a server whose
    /// tokens run larger (or smaller) than the estimate would.
    reporting_calls: Vec<(u32, f64)>,
    /// The reported sizes count only what an `OpenAI` server receives: every
    /// thinking part is left out, as its encoder leaves it out (#762).
    reports_the_wire: bool,
    /// The calls (0-based) whose stream never yields: the run waits until
    /// it is cancelled.
    hanging_calls: Vec<u32>,
    /// With a factor, the model counts a request as an engine would: that
    /// factor times lulu's estimate, each count noted in `counts`.
    count_factor: Option<f64>,
    counts: Arc<std::sync::atomic::AtomicU32>,
    /// A request estimated above this many tokens fails as a server out of
    /// memory does.
    out_of_memory_above: Option<usize>,
    /// The input limit the run taught the model ([`Model::memory_limit`]).
    memory_limit: Arc<Mutex<Option<usize>>>,
    /// The profile it reports; `scripted_profile` unless a test gives one.
    profile: Option<model::EngineProfile>,
    /// What a capability's own `complete` call is answered (a vision
    /// call, the classifier's), and each such request; with none, `complete`
    /// fails as before.
    completion: Option<String>,
    completions: Arc<Mutex<Vec<CompletionRequest>>>,
    /// The pause before each frame of a call (0-based), in order; a frame past
    /// the list arrives at once. Needs the test's clock paused, or real time.
    frame_delays: Vec<(u32, Vec<std::time::Duration>)>,
    /// The calls (0-based) whose stream says nothing more after its frames
    /// (and never ends): a server that withholds what it is writing.
    silent_after: Vec<u32>,
    /// The settings it reports ([`Model::settings`]).
    settings: model::ModelSettings,
    /// The calls (0-based) whose stream ends, after its frames, in the
    /// transport's own idle timeout.
    timing_out_calls: Vec<u32>,
    /// How many frames the run has pulled from any stream of this model.
    pulled: Arc<std::sync::atomic::AtomicUsize>,
    /// The effort levels the engine takes (weakest first), as the model's own
    /// fact ([`Model::effort_step`]); none for a model no level reaches.
    effort_levels: Vec<&'static str>,
    /// The `reasoning_budget` the person configured, in tokens.
    reasoning_budget: Option<usize>,
}

impl ScriptedModel {
    fn new(turns: Vec<Vec<StreamEvent>>) -> Self {
        Self {
            turns: Mutex::new(turns.into_iter().collect()),
            calls: Arc::new(std::sync::atomic::AtomicU32::new(0)),
            requests: Arc::new(Mutex::new(Vec::new())),
            context_window: 128_000,
            output_cap: None,
            truncated_calls: Vec::new(),
            truncation: None,
            failing_calls: Vec::new(),
            erroring_calls: Vec::new(),
            reporting_calls: Vec::new(),
            reports_the_wire: false,
            hanging_calls: Vec::new(),
            count_factor: None,
            counts: Arc::new(std::sync::atomic::AtomicU32::new(0)),
            out_of_memory_above: None,
            memory_limit: Arc::new(Mutex::new(None)),
            profile: None,
            completion: None,
            completions: Arc::new(Mutex::new(Vec::new())),
            frame_delays: Vec::new(),
            silent_after: Vec::new(),
            settings: model::ModelSettings::default(),
            timing_out_calls: Vec::new(),
            pulled: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
            effort_levels: Vec::new(),
            reasoning_budget: None,
        }
    }

    /// The engine takes these effort levels (weakest first): a request for
    /// one is sent as it is, and the step below it is the level before it.
    fn with_effort_levels(mut self, levels: Vec<&'static str>) -> Self {
        self.effort_levels = levels;
        self
    }

    /// The person configured a `reasoning_budget` of `tokens`.
    fn with_reasoning_budget(mut self, tokens: usize) -> Self {
        self.reasoning_budget = Some(tokens);
        self
    }

    /// Call `call` (0-based) ends, after its frames, in the transport's idle
    /// timeout (the stream gave no bytes for too long).
    fn timing_out(mut self, call: u32) -> Self {
        self.timing_out_calls.push(call);
        self
    }

    /// Pause `delays` before the frames of call `call` (0-based), one each.
    fn with_frame_delays(mut self, call: u32, delays: Vec<std::time::Duration>) -> Self {
        self.frame_delays.push((call, delays));
        self
    }

    /// After the frames of call `call` (0-based) the stream says nothing and
    /// never ends.
    fn silent_after(mut self, call: u32) -> Self {
        self.silent_after.push(call);
        self
    }

    /// Report the stream watchdog `watchdog` among its settings.
    fn with_stream_watchdog(mut self, watchdog: model::StreamWatchdog) -> Self {
        self.settings.stream_watchdog = Some(watchdog);
        self
    }

    /// Answer every `complete` call with `text`, recording each request.
    fn with_completion(mut self, text: &str) -> Self {
        self.completion = Some(text.to_string());
        self
    }

    /// Report `profile` as the engine's.
    fn with_engine_profile(mut self, profile: model::EngineProfile) -> Self {
        self.profile = Some(profile);
        self
    }

    /// Fail each request estimated above `tokens` as a server out of memory.
    fn out_of_memory_above(mut self, tokens: usize) -> Self {
        self.out_of_memory_above = Some(tokens);
        self
    }

    /// Count each request as `factor` times lulu's estimate of it.
    fn counting(mut self, factor: f64) -> Self {
        self.count_factor = Some(factor);
        self
    }

    fn with_context_window(mut self, context_window: usize) -> Self {
        self.context_window = context_window;
        self
    }

    /// Report an output cap of `tokens`, which sets the reasoning reply apart
    /// from the plain one.
    fn with_output_cap(mut self, tokens: usize) -> Self {
        self.output_cap = Some(tokens);
        self
    }

    /// Break the stream of each call in `calls` (0-based) as a provider does
    /// when it ends before a tool call's arguments are whole.
    fn truncating(mut self, calls: &[u32]) -> Self {
        self.truncated_calls = calls.to_vec();
        self
    }

    /// The error a broken stream ends in is the server's own: this `code` and
    /// `message`, as oMLX sends them in its error event.
    fn truncating_with(mut self, code: &'static str, message: &'static str) -> Self {
        self.truncation = Some((code, message));
        self
    }

    /// Fail each call in `calls` (0-based) with a provider error.
    fn failing(mut self, calls: &[u32]) -> Self {
        self.failing_calls = calls.to_vec();
        self
    }

    /// Fail call `call` (0-based) with the error `error` builds.
    fn erroring(mut self, call: u32, error: fn() -> model::ModelError) -> Self {
        self.erroring_calls.push((call, error));
        self
    }

    /// Report a prompt size on each `(call, factor)`: `factor` times the
    /// estimate of the request that call received.
    fn reporting(mut self, calls: &[(u32, f64)]) -> Self {
        self.reporting_calls = calls.to_vec();
        self
    }

    /// Report sizes, on the calls [`Self::reporting`] names, of what an
    /// `OpenAI` server receives: the request without its thinking.
    fn reporting_the_wire(mut self) -> Self {
        self.reports_the_wire = true;
        self
    }

    /// Hang each call in `calls` (0-based) until the run is dropped.
    fn hanging(mut self, calls: &[u32]) -> Self {
        self.hanging_calls = calls.to_vec();
        self
    }
}

/// The profile `ScriptedModel` reports, one no engine has, so a test can tell
/// it was carried to a capability.
fn scripted_profile() -> model::EngineProfile {
    model::EngineProfile {
        enforcement: model::Fact::Documented(model::Enforcement::NoLimit),
        ..model::EngineProfile::UNKNOWN
    }
}

/// An engine whose thinking has an off switch of its own (oMLX, measured).
fn off_switch_profile() -> model::EngineProfile {
    model::EngineProfile {
        thinking: model::ThinkingControl {
            toggle: model::Fact::Measured(true),
            off: model::Fact::Measured(true),
            ..model::ThinkingControl::UNKNOWN
        },
        ..model::EngineProfile::UNKNOWN
    }
}

#[async_trait::async_trait]
impl Model for ScriptedModel {
    #[allow(clippy::unnecessary_literal_bound)]
    fn name(&self) -> &str {
        "scripted-mock"
    }
    fn engine_profile(&self) -> model::EngineProfile {
        self.profile.unwrap_or_else(scripted_profile)
    }
    fn limits(&self) -> model::ModelLimits {
        let mut limits =
            model::ModelLimits::with_window(self.context_window, model::LimitSource::Engine);
        limits.output_cap = self
            .output_cap
            .map(|tokens| model::Limit::new(tokens, model::LimitSource::Engine));
        limits.reasoning_budget = self
            .reasoning_budget
            .map(|tokens| model::Limit::new(tokens, model::LimitSource::Configured));
        #[allow(
            clippy::expect_used,
            reason = "test-only mock; lock can't be poisoned here"
        )]
        if let Some(tokens) = *self.memory_limit.lock().expect("memory lock") {
            limits.input = Some(model::Limit::new(tokens, model::LimitSource::Memory));
        }
        limits
    }
    fn settings(&self) -> model::ModelSettings {
        self.settings.clone()
    }
    fn effort_step(&self, level: &str) -> Option<model::EffortStep> {
        let at = self
            .effort_levels
            .iter()
            .position(|known| *known == level)?;
        Some(model::EffortStep {
            sent: self.effort_levels[at],
            below: at.checked_sub(1).map(|below| self.effort_levels[below]),
        })
    }
    fn memory_limit(&self, tokens: Option<usize>) {
        #[allow(
            clippy::expect_used,
            reason = "test-only mock; lock can't be poisoned here"
        )]
        let mut limit = self.memory_limit.lock().expect("memory lock");
        *limit = tokens;
    }
    async fn count_tokens(&self, req: &CompletionRequest) -> Option<usize> {
        let factor = self.count_factor?;
        self.counts
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let estimate = request::post_hook_request_tokens(&req.messages, &req.tools);
        Some((estimate as f64 * factor).ceil() as usize)
    }
    async fn complete(
        &self,
        req: CompletionRequest,
    ) -> Result<model::CompletionResponse, model::ModelError> {
        if let Some(text) = &self.completion {
            #[allow(
                clippy::expect_used,
                reason = "test-only mock; lock can't be poisoned here"
            )]
            self.completions.lock().expect("completions lock").push(req);
            return Ok(model::CompletionResponse {
                message: Message::assistant_text(text),
                usage: Usage::default(),
                stop_reason: StopReason::EndTurn,
            });
        }
        Err(model::ModelError::stream(
            model::StreamErrorKind::Provider,
            "unused in this test",
            false,
        ))
    }
    #[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
    fn stream(&self, req: CompletionRequest) -> model::BoxStream {
        let call = self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let reported =
            self.reporting_calls
                .iter()
                .find(|(at, _)| *at == call)
                .map(|(_, factor)| {
                    let estimate = if self.reports_the_wire {
                        let wire: Vec<Message> = req
                            .messages
                            .iter()
                            .map(|message| {
                                let parts = message
                                    .parts
                                    .iter()
                                    .filter(|part| !matches!(part, Part::Thinking { .. }))
                                    .cloned()
                                    .collect();
                                Message::new(message.role.clone(), parts)
                            })
                            .collect();
                        request::post_hook_request_tokens(&wire, &req.tools)
                    } else {
                        request::post_hook_request_tokens(&req.messages, &req.tools)
                    };
                    (estimate as f64 * factor).ceil() as u32
                });
        let out_of_memory = self.out_of_memory_above.is_some_and(|limit| {
            request::post_hook_request_tokens(&req.messages, &req.tools) > limit
        });
        #[allow(
            clippy::expect_used,
            reason = "test-only mock; lock can't be poisoned here"
        )]
        self.requests.lock().expect("requests lock").push(req);
        if out_of_memory {
            return Box::pin(futures::stream::iter(vec![Err(
                model::ModelError::ServerOutOfMemory {
                    status: 500,
                    message: "failed to allocate memory for the KV cache".to_string(),
                },
            )]));
        }
        #[allow(
            clippy::expect_used,
            reason = "test-only mock; lock can't be poisoned here"
        )]
        let frames = self
            .turns
            .lock()
            .expect("turns lock")
            .pop_front()
            // A model that's asked for more turns than scripted ends the
            // turn cleanly with no output — the test asserts on what it
            // expected to happen before exhaustion.
            .unwrap_or_else(|| {
                vec![StreamEvent::Done {
                    usage: Usage::default(),
                    stop: Some(StopReason::EndTurn),
                }]
            });
        if self.hanging_calls.contains(&call) {
            return Box::pin(futures::stream::pending());
        }
        if let Some((_, error)) = self.erroring_calls.iter().find(|(at, _)| *at == call) {
            return Box::pin(futures::stream::iter(vec![Err(error())]));
        }
        if self.failing_calls.contains(&call) {
            return Box::pin(futures::stream::iter(vec![Err(model::ModelError::stream(
                model::StreamErrorKind::Provider,
                "the model server went away",
                false,
            ))]));
        }
        let truncated = self.truncated_calls.contains(&call);
        let mut events: Vec<Result<StreamEvent, model::ModelError>> = frames
            .into_iter()
            .filter(|frame| !(truncated && matches!(frame, StreamEvent::Done { .. })))
            .map(|frame| match (frame, reported) {
                (StreamEvent::Done { mut usage, stop }, Some(input)) => {
                    usage.input_tokens = input;
                    StreamEvent::Done { usage, stop }
                }
                (frame, _) => frame,
            })
            .map(Ok)
            .collect();
        if self.timing_out_calls.contains(&call) {
            events.push(Err(model::ModelError::stream(
                model::StreamErrorKind::Timeout,
                "stream idle timeout",
                true,
            )));
        }
        if truncated {
            events.push(Err(match self.truncation {
                Some((code, message)) => {
                    model::ModelError::stream(model::StreamErrorKind::BrokenCall, message, true)
                        .with_code(Some(code))
                }
                None => model::ModelError::stream(
                    model::StreamErrorKind::Truncated,
                    "model stream ended before finishing its tool call(s); arguments truncated",
                    false,
                ),
            }));
        }
        let delays = self
            .frame_delays
            .iter()
            .find(|(at, _)| *at == call)
            .map(|(_, delays)| delays.clone())
            .unwrap_or_default();
        let silent = self.silent_after.contains(&call);
        let pulled = self.pulled.clone();
        let paced = futures::StreamExt::then(
            futures::stream::iter(events.into_iter().enumerate()),
            move |(n, event)| {
                let delay = delays.get(n).copied().unwrap_or_default();
                let pulled = pulled.clone();
                async move {
                    if !delay.is_zero() {
                        tokio::time::sleep(delay).await;
                    }
                    pulled.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    event
                }
            },
        );
        if silent {
            Box::pin(futures::StreamExt::chain(paced, futures::stream::pending()))
        } else {
            Box::pin(paced)
        }
    }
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
        .flat_map(|r| &r.messages)
        .flat_map(|m| &m.parts)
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
    ctx.session_state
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
            .map_or(0, |d| d.as_nanos());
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
    fn push(&self, s: impl Into<String>) {
        self.log.lock().expect("log lock").push(s.into());
    }
}

#[async_trait::async_trait]
impl Capability for RecordingCap {
    #[allow(clippy::unnecessary_literal_bound)]
    fn name(&self) -> &str {
        "recording"
    }
    async fn before_turn(&self, _ctx: &CapabilityContext) -> Result<(), String> {
        self.push("before_turn");
        Ok(())
    }
    async fn after_turn(&self, _ctx: &CapabilityContext) {
        self.push("after_turn");
    }
    async fn before_request(&self, _ctx: &CapabilityContext, _edit: &mut RequestEdit<'_>) {
        self.push("before_request");
    }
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
    async fn after_tool(
        &self,
        _ctx: &CapabilityContext,
        name: &str,
        _args: &serde_json::Value,
        _result: &mut String,
    ) {
        self.push(format!("after_tool:{name}"));
    }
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

mod args_repeat;
mod auxiliary_model;
mod bad_model;
mod deferred_approvals;
mod dispatch_order;
mod engine_controls_thinking;
mod engine_off_switch;
mod external_content;
mod finish_and_abort;
mod gate_phases;
mod hook_panics;
mod in_turn_compaction;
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
mod sent_back;
mod silent_stream;
mod streamed_tool_output;
mod strict_server;
mod structured_output;
mod thinking_cutoff;
mod thinking_repeat;
mod tool_progress;
mod tool_search_note;
