//! The model the run's tests script: the frames each call replays, what
//! goes wrong at a call, and what the model reports of itself.
use super::*;

/// One assistant turn's worth of frames, replayed in order across model
/// calls. The model also records every `CompletionRequest` it receives so
/// a test can assert that a repair user-message was injected before the
/// next call (the retry the model "saw").
pub(super) struct ScriptedModel {
    turns: Mutex<std::collections::VecDeque<Vec<StreamEvent>>>,
    pub(super) calls: Arc<std::sync::atomic::AtomicU32>,
    pub(super) requests: Arc<Mutex<Vec<CompletionRequest>>>,
    /// The calls (0-based) whose `Done` reports a prompt size: the paired
    /// factor times lulu's own estimate of the request, as a server whose
    /// tokens run larger (or smaller) than the estimate would.
    reporting_calls: Vec<(u32, f64)>,
    /// The reported sizes count only what an `OpenAI` server receives: every
    /// thinking part is left out, as its encoder leaves it out.
    reports_the_wire: bool,
    /// With a factor, the model counts a request as an engine would: that
    /// factor times lulu's estimate, each count noted in `counts`.
    count_factor: Option<f64>,
    pub(super) counts: Arc<std::sync::atomic::AtomicU32>,
    /// The input limit the run taught the model ([`Model::memory_limit`]).
    pub(super) memory_limit: Arc<Mutex<Option<usize>>>,
    /// What a capability's own `complete` call is answered (a vision
    /// call, the classifier's), and each such request; with none, `complete`
    /// fails as before.
    completion: Option<String>,
    pub(super) completions: Arc<Mutex<Vec<CompletionRequest>>>,
    /// How many frames the run has pulled from any stream of this model.
    pub(super) pulled: Arc<std::sync::atomic::AtomicUsize>,
    /// What goes wrong at a call.
    faults: Faults,
    /// The facts the model reports of itself.
    reported: Reported,
}

/// What goes wrong at the calls of a [`ScriptedModel`], as a test scripts it.
struct Faults {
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
    /// function builds.
    erroring_calls: Vec<(u32, fn() -> model::ModelError)>,
    /// The calls (0-based) whose stream never yields: the run waits until
    /// it is cancelled.
    hanging_calls: Vec<u32>,
    /// The calls (0-based) whose stream says nothing more after its frames
    /// (and never ends): a server that withholds what it is writing.
    silent_after: Vec<u32>,
    /// The calls (0-based) whose stream ends, after its frames, in the
    /// transport's own idle timeout.
    timing_out_calls: Vec<u32>,
    /// The pause before each frame of a call (0-based), in order; a frame past
    /// the list arrives at once. Needs the test's clock paused, or real time.
    frame_delays: Vec<(u32, Vec<std::time::Duration>)>,
    /// A request estimated above this many tokens fails as a server out of
    /// memory does.
    out_of_memory_above: Option<usize>,
}

/// What a [`ScriptedModel`] reports of itself: its limits, its profile, its
/// settings and the effort levels it takes.
struct Reported {
    context_window: usize,
    /// The most one reply may generate, as an engine reports it.
    output_cap: Option<usize>,
    /// The profile it reports; `scripted_profile` unless a test gives one.
    profile: Option<model::EngineProfile>,
    /// The settings it reports ([`Model::settings`]).
    settings: model::ModelSettings,
    /// The effort levels the engine takes (weakest first), as the model's own
    /// fact ([`Model::effort_step`]); none for a model no level reaches.
    effort_levels: Vec<&'static str>,
    /// The `reasoning_budget` the person configured, in tokens.
    reasoning_budget: Option<usize>,
}

impl ScriptedModel {
    pub(super) fn new(turns: Vec<Vec<StreamEvent>>) -> Self {
        Self {
            turns: Mutex::new(turns.into_iter().collect()),
            calls: Arc::new(std::sync::atomic::AtomicU32::new(0)),
            requests: Arc::new(Mutex::new(Vec::new())),
            reporting_calls: Vec::new(),
            reports_the_wire: false,
            count_factor: None,
            counts: Arc::new(std::sync::atomic::AtomicU32::new(0)),
            memory_limit: Arc::new(Mutex::new(None)),
            completion: None,
            completions: Arc::new(Mutex::new(Vec::new())),
            pulled: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
            faults: Faults {
                truncated_calls: Vec::new(),
                truncation: None,
                failing_calls: Vec::new(),
                erroring_calls: Vec::new(),
                hanging_calls: Vec::new(),
                silent_after: Vec::new(),
                timing_out_calls: Vec::new(),
                frame_delays: Vec::new(),
                out_of_memory_above: None,
            },
            reported: Reported {
                context_window: 128_000,
                output_cap: None,
                profile: None,
                settings: model::ModelSettings::default(),
                effort_levels: Vec::new(),
                reasoning_budget: None,
            },
        }
    }

    /// The engine takes these effort levels (weakest first): a request for
    /// one is sent as it is, and the step below it is the level before it.
    pub(super) fn with_effort_levels(mut self, levels: Vec<&'static str>) -> Self {
        self.reported.effort_levels = levels;
        self
    }

    /// The person configured a `reasoning_budget` of `tokens`.
    pub(super) fn with_reasoning_budget(mut self, tokens: usize) -> Self {
        self.reported.reasoning_budget = Some(tokens);
        self
    }

    /// Call `call` (0-based) ends, after its frames, in the transport's idle
    /// timeout (the stream gave no bytes for too long).
    pub(super) fn timing_out(mut self, call: u32) -> Self {
        self.faults.timing_out_calls.push(call);
        self
    }

    /// Pause `delays` before the frames of call `call` (0-based), one each.
    pub(super) fn with_frame_delays(mut self, call: u32, delays: Vec<std::time::Duration>) -> Self {
        self.faults.frame_delays.push((call, delays));
        self
    }

    /// After the frames of call `call` (0-based) the stream says nothing and
    /// never ends.
    pub(super) fn silent_after(mut self, call: u32) -> Self {
        self.faults.silent_after.push(call);
        self
    }

    /// Report the stream watchdog `watchdog` among its settings.
    pub(super) fn with_stream_watchdog(mut self, watchdog: model::StreamWatchdog) -> Self {
        self.reported.settings.stream_watchdog = Some(watchdog);
        self
    }

    /// Answer every `complete` call with `text`, recording each request.
    pub(super) fn with_completion(mut self, text: &str) -> Self {
        self.completion = Some(text.to_string());
        self
    }

    /// Report `profile` as the engine's.
    pub(super) fn with_engine_profile(mut self, profile: model::EngineProfile) -> Self {
        self.reported.profile = Some(profile);
        self
    }

    /// Fail each request estimated above `tokens` as a server out of memory.
    pub(super) fn out_of_memory_above(mut self, tokens: usize) -> Self {
        self.faults.out_of_memory_above = Some(tokens);
        self
    }

    /// Count each request as `factor` times lulu's estimate of it.
    pub(super) fn counting(mut self, factor: f64) -> Self {
        self.count_factor = Some(factor);
        self
    }

    pub(super) fn with_context_window(mut self, context_window: usize) -> Self {
        self.reported.context_window = context_window;
        self
    }

    /// Report an output cap of `tokens`, which sets the reasoning reply apart
    /// from the plain one.
    pub(super) fn with_output_cap(mut self, tokens: usize) -> Self {
        self.reported.output_cap = Some(tokens);
        self
    }

    /// Break the stream of each call in `calls` (0-based) as a provider does
    /// when it ends before a tool call's arguments are whole.
    pub(super) fn truncating(mut self, calls: &[u32]) -> Self {
        self.faults.truncated_calls = calls.to_vec();
        self
    }

    /// The error a broken stream ends in is the server's own: this `code` and
    /// `message`, as oMLX sends them in its error event.
    pub(super) fn truncating_with(mut self, code: &'static str, message: &'static str) -> Self {
        self.faults.truncation = Some((code, message));
        self
    }

    /// Fail each call in `calls` (0-based) with a provider error.
    pub(super) fn failing(mut self, calls: &[u32]) -> Self {
        self.faults.failing_calls = calls.to_vec();
        self
    }

    /// Fail call `call` (0-based) with the error `error` builds.
    pub(super) fn erroring(mut self, call: u32, error: fn() -> model::ModelError) -> Self {
        self.faults.erroring_calls.push((call, error));
        self
    }

    /// Report a prompt size on each `(call, factor)`: `factor` times the
    /// estimate of the request that call received.
    pub(super) fn reporting(mut self, calls: &[(u32, f64)]) -> Self {
        self.reporting_calls = calls.to_vec();
        self
    }

    /// Report sizes, on the calls [`Self::reporting`] names, of what an
    /// `OpenAI` server receives: the request without its thinking.
    pub(super) fn reporting_the_wire(mut self) -> Self {
        self.reports_the_wire = true;
        self
    }

    /// Hang each call in `calls` (0-based) until the run is dropped.
    pub(super) fn hanging(mut self, calls: &[u32]) -> Self {
        self.faults.hanging_calls = calls.to_vec();
        self
    }
}

/// The profile `ScriptedModel` reports, one no engine has, so a test can tell
/// it was carried to a capability.
pub(super) fn scripted_profile() -> model::EngineProfile {
    model::EngineProfile {
        enforcement: model::Fact::Documented(model::Enforcement::NoLimit),
        ..model::EngineProfile::UNKNOWN
    }
}

/// An engine whose thinking has an off switch of its own (oMLX, measured).
pub(super) fn off_switch_profile() -> model::EngineProfile {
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
    #[expect(
        clippy::unnecessary_literal_bound,
        reason = "the trait method returns &str, and this type's name is a fixed literal"
    )]
    fn name(&self) -> &str {
        "scripted-mock"
    }
    fn engine_profile(&self) -> model::EngineProfile {
        self.reported.profile.unwrap_or_else(scripted_profile)
    }
    fn limits(&self) -> model::ModelLimits {
        let mut limits = model::ModelLimits::with_window(
            self.reported.context_window,
            model::LimitSource::Engine,
        );
        limits.output_cap = self
            .reported
            .output_cap
            .map(|tokens| model::Limit::new(tokens, model::LimitSource::Engine));
        limits.reasoning_budget = self
            .reported
            .reasoning_budget
            .map(|tokens| model::Limit::new(tokens, model::LimitSource::Configured));
        if let Some(tokens) = *self.memory_limit.lock().expect("memory lock") {
            limits.input = Some(model::Limit::new(tokens, model::LimitSource::Memory));
        }
        limits
    }
    fn settings(&self) -> model::ModelSettings {
        self.reported.settings.clone()
    }
    fn effort_step(&self, level: &str) -> Option<model::EffortStep> {
        let at = self
            .reported
            .effort_levels
            .iter()
            .position(|known| *known == level)?;
        Some(model::EffortStep {
            sent: self.reported.effort_levels[at],
            below: at
                .checked_sub(1)
                .map(|below| self.reported.effort_levels[below]),
        })
    }
    fn memory_limit(&self, tokens: Option<usize>) {
        let mut limit = self.memory_limit.lock().expect("memory lock");
        *limit = tokens;
    }
    async fn count_tokens(&self, request: &CompletionRequest) -> Option<usize> {
        let factor = self.count_factor?;
        self.counts
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let estimate = request::post_hook_request_tokens(&request.messages, &request.tools);
        Some((estimate as f64 * factor).ceil() as usize)
    }
    async fn complete(
        &self,
        request: CompletionRequest,
    ) -> Result<model::CompletionResponse, model::ModelError> {
        if let Some(text) = &self.completion {
            self.completions
                .lock()
                .expect("completions lock")
                .push(request);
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
    fn stream(&self, request: CompletionRequest) -> model::BoxStream {
        let call = self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let reported = self.reported_input(call, &request);
        let out_of_memory = self.faults.out_of_memory_above.is_some_and(|limit| {
            request::post_hook_request_tokens(&request.messages, &request.tools) > limit
        });
        self.requests.lock().expect("requests lock").push(request);
        if out_of_memory {
            return Box::pin(futures::stream::iter(vec![Err(
                model::ModelError::ServerOutOfMemory {
                    status: 500,
                    message: "failed to allocate memory for the KV cache".to_string(),
                },
            )]));
        }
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
        if let Some(refusal) = self.refused(call) {
            return refusal;
        }
        let events = self.events(call, frames, reported);
        self.paced(call, events)
    }
}

/// What [`Model::stream`] does with a call, a step at a time.
impl ScriptedModel {
    /// The prompt size call `call` reports in its `Done`, when a test has it
    /// report one.
    fn reported_input(&self, call: u32, request: &CompletionRequest) -> Option<u32> {
        self.reporting_calls
            .iter()
            .find(|(at, _)| *at == call)
            .map(|(_, factor)| {
                let estimate = if self.reports_the_wire {
                    let wire: Vec<Message> = request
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
                    request::post_hook_request_tokens(&wire, &request.tools)
                } else {
                    request::post_hook_request_tokens(&request.messages, &request.tools)
                };
                (estimate as f64 * factor).ceil() as u32
            })
    }

    /// The stream of a call that hangs, or fails at once, in place of its frames.
    fn refused(&self, call: u32) -> Option<model::BoxStream> {
        if self.faults.hanging_calls.contains(&call) {
            return Some(Box::pin(futures::stream::pending()));
        }
        if let Some((_, error)) = self
            .faults
            .erroring_calls
            .iter()
            .find(|(at, _)| *at == call)
        {
            return Some(Box::pin(futures::stream::iter(vec![Err(error())])));
        }
        if self.faults.failing_calls.contains(&call) {
            return Some(Box::pin(futures::stream::iter(vec![Err(
                model::ModelError::stream(
                    model::StreamErrorKind::Provider,
                    "the model server went away",
                    false,
                ),
            )])));
        }
        None
    }

    /// The call's frames as it sends them: its reported size in its `Done`,
    /// and the error it ends in.
    fn events(
        &self,
        call: u32,
        frames: Vec<StreamEvent>,
        reported: Option<u32>,
    ) -> Vec<Result<StreamEvent, model::ModelError>> {
        let truncated = self.faults.truncated_calls.contains(&call);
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
        if self.faults.timing_out_calls.contains(&call) {
            events.push(Err(model::ModelError::stream(
                model::StreamErrorKind::Timeout,
                "stream idle timeout",
                true,
            )));
        }
        if truncated {
            events.push(Err(match self.faults.truncation {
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
        events
    }

    /// The call's events at the pace the test set, each counted as pulled,
    /// and then silence if the call goes silent.
    fn paced(
        &self,
        call: u32,
        events: Vec<Result<StreamEvent, model::ModelError>>,
    ) -> model::BoxStream {
        let delays = self
            .faults
            .frame_delays
            .iter()
            .find(|(at, _)| *at == call)
            .map(|(_, delays)| delays.clone())
            .unwrap_or_default();
        let silent = self.faults.silent_after.contains(&call);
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
