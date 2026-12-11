//! `InstrumentedModel<M>` — a decorator that wraps any [`Model`]
//! implementation with `gen_ai.call` telemetry spans.
//!
//! Why this exists
//! ----------------
//! Every model call needs to be traced. Doing the instrumentation at
//! the call site (the agent runtime and any future caller) means every
//! new caller has to remember to wrap its call — and any caller that
//! forgets becomes invisible in the trace (a silent `model.complete()`
//! that never produces a span).
//!
//! Doing it inside each provider impl means N copies of the same span
//! construction, drifting over time, and a new provider tomorrow has
//! to know about telemetry to add.
//!
//! The decorator pattern fixes both: telemetry lives in *one place*,
//! every provider gets wrapped at construction time
//! ([`model::Model`] → [`InstrumentedModel`]), and adding a new
//! provider tomorrow needs zero telemetry code.
//!
//! Span shape
//! ----------
//! Emits one `gen_ai.call` span per `complete()` or `stream()`
//! invocation, matching the `OTel` `GenAI` semantic conventions:
//!
//! - `gen_ai.system`            — provider system identifier
//! - `gen_ai.request.model`     — model name
//! - `gen_ai.request.endpoint`  — base URL
//! - `gen_ai.request.thinking`  — `"off"`, the effort level verbatim, or `"capped"`
//! - `gen_ai.request.message_count`
//! - `gen_ai.usage.input_tokens` / `gen_ai.usage.output_tokens`
//! - `gen_ai.usage.cache_read_tokens` / `gen_ai.usage.cache_creation_tokens`
//! - `gen_ai.response.finish_reasons` — the stop reason exactly as the server sent it
//! - `gen_ai.response.stop_reason` — the mapped `StopReason` (`end_turn` | `tool_use` | `max_tokens`, or `unreported`)
//! - `mlflow.spanInputs`  — full messages + tools JSON (gated by [`trace_payloads_enabled`])
//! - `mlflow.spanOutputs` — assistant `role/content/thinking/tool_calls` JSON
//! - `mlflow.spanType = "LLM"`
//!
//! Each finished request also writes one `info` line to the daily log
//! (target `model::request`): the model, the prompt tokens, how many of them
//! the server answered from its cache, the output tokens, and the time to the
//! first token and in total. It holds no prompt text. It is how a person, or the
//! prompt bench, sees whether a change kept the request's prefix. A request
//! that errors or is cancelled before it completes writes none.
//!
//! The MLflow-prefixed attributes are how `MLflow`'s renderer surfaces
//! the prompt and response in its UI; they're harmless to anything
//! else that consumes `OTel` spans (Logfire renders OTel-GenAI natively
//! and ignores the `mlflow.*` attributes).

use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use futures::Stream;
use tracing::{Instrument, Span};

use model::{
    BoxStream, CompletionRequest, CompletionResponse, Message, Model, ModelError, Part, Role,
    StreamEvent, ToolDef, Usage,
};

/// Runtime toggle for attaching raw prompt/completion text to
/// `gen_ai.call` spans. Defaults to `false`, matching
/// `TelemetrySettings::capture_payloads` (opt-in); `main` seeds it from the
/// config at boot and the `/telemetry` panel flips it live. Keep it off when
/// sharing the trace sink with anyone who shouldn't see user prompts.
static PAYLOADS_ENABLED: AtomicBool = AtomicBool::new(false);

/// Enable or disable raw prompt/completion capture on telemetry spans.
pub fn set_trace_payloads(enabled: bool) {
    PAYLOADS_ENABLED.store(enabled, Ordering::Relaxed);
}

/// Whether spans may carry raw payloads (prompts, tool arguments and
/// results). One process-wide flag, read by every span site — the model
/// decorator here, the runner's tool spans and the session layer's turn span — so
/// `capture_payloads` gates all of them together.
#[must_use]
pub fn trace_payloads_enabled() -> bool {
    PAYLOADS_ENABLED.load(Ordering::Relaxed)
}

/// The span field holding the stop reason exactly as the server sent it. The
/// stream decoders record it (they run inside the span); the mapped value
/// goes next to it in [`MAPPED_STOP_FIELD`].
pub(crate) const RAW_STOP_FIELD: &str = "gen_ai.response.finish_reasons";
/// The span field holding the mapped [`model::StopReason`].
const MAPPED_STOP_FIELD: &str = "gen_ai.response.stop_reason";

fn stop_label(stop: Option<&model::StopReason>) -> &'static str {
    stop.map_or("unreported", model::StopReason::as_str)
}

fn thinking_label(reasoning: Option<&model::Reasoning>) -> &str {
    reasoning.map_or("off", model::Reasoning::label)
}

fn role_str(role: &Role) -> &'static str {
    match role {
        Role::System => "system",
        Role::User => "user",
        Role::Assistant => "assistant",
    }
}

/// Serialize one message — text, thinking, tool calls, tool results —
/// to a chat-shaped JSON object. Every `Part` is represented so a
/// tool-call or tool-result message stays legible instead of
/// collapsing to empty `content`.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn message_to_json(m: &Message) -> serde_json::Value {
    let mut text = String::new();
    let mut thinking = String::new();
    let mut tool_calls: Vec<serde_json::Value> = Vec::new();
    let mut tool_results: Vec<serde_json::Value> = Vec::new();
    for part in &m.parts {
        match part {
            Part::Text { content } => text.push_str(content),
            Part::Thinking { content, .. } => thinking.push_str(content),
            Part::ToolCall { id, name, args } => tool_calls.push(serde_json::json!({
                "id": id,
                "name": name,
                "arguments": args,
            })),
            Part::ToolResult { call_id, content } => tool_results.push(serde_json::json!({
                "call_id": call_id,
                "content": content,
            })),
            Part::Image { media_type, .. } => {
                text.push_str("[image: ");
                text.push_str(media_type);
                text.push(']');
            }
        }
    }
    let mut obj = serde_json::Map::new();
    obj.insert(
        "role".into(),
        serde_json::Value::String(role_str(&m.role).to_string()),
    );
    if !text.trim().is_empty() {
        obj.insert("content".into(), serde_json::Value::String(text));
    }
    if !thinking.trim().is_empty() {
        obj.insert("thinking".into(), serde_json::Value::String(thinking));
    }
    if !tool_calls.is_empty() {
        obj.insert("tool_calls".into(), serde_json::Value::Array(tool_calls));
    }
    if !tool_results.is_empty() {
        obj.insert(
            "tool_results".into(),
            serde_json::Value::Array(tool_results),
        );
    }
    serde_json::Value::Object(obj)
}

/// Full request payload (messages + tool definitions) as a JSON
/// string. Used as `mlflow.spanInputs` so `MLflow`'s UI shows exactly
/// what the model received.
fn request_to_json(messages: &[Message], tools: &[ToolDef]) -> String {
    let msgs: Vec<serde_json::Value> = messages.iter().map(message_to_json).collect();
    let value = serde_json::json!({ "messages": msgs, "tools": tools });
    serde_json::to_string(&value).unwrap_or_else(|_| "{}".to_string())
}

/// Write the finished request's one log line (see the module docs). The first
/// token is unknown for a response that was not streamed, and then left out.
/// It is written as a root event, outside the request's span, so the span's
/// recorded prompt (opt-in payload tracing) never rides along with it.
fn log_request(model: &str, usage: &Usage, first_token: Option<Duration>, total: Duration) {
    let millis = |elapsed: Duration| u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX);
    tracing::info!(
        target: "model::request",
        parent: None,
        model,
        input_tokens = usage.input_tokens,
        cached_tokens = usage.cache_read_tokens,
        output_tokens = usage.output_tokens,
        first_token_ms = first_token.map(millis),
        total_ms = millis(total),
        "model request finished"
    );
}

impl<M: Model> InstrumentedModel<M> {
    /// Construct the `gen_ai.call` span with all OTel-GenAI semantic
    /// fields populated and (when payloads are enabled) the full request
    /// recorded as `mlflow.spanInputs`. Caller is responsible for
    /// instrumenting the actual model invocation with the returned span.
    /// `system`/`endpoint` come from `self.inner`, so they can't disagree
    /// with the wrapped model.
    fn make_span(&self, req: &CompletionRequest) -> Span {
        let span = tracing::info_span!(
            "gen_ai.call",
            gen_ai.system = self.inner.system(),
            gen_ai.request.model = %self.inner.name(),
            gen_ai.request.endpoint = %self.inner.endpoint(),
            gen_ai.request.thinking = thinking_label(req.reasoning.as_ref()),
            gen_ai.request.message_count = req.messages.len(),
            gen_ai.usage.input_tokens = tracing::field::Empty,
            gen_ai.usage.output_tokens = tracing::field::Empty,
            gen_ai.usage.cache_read_tokens = tracing::field::Empty,
            gen_ai.usage.cache_creation_tokens = tracing::field::Empty,
            gen_ai.response.finish_reasons = tracing::field::Empty,
            gen_ai.response.stop_reason = tracing::field::Empty,
            mlflow.spanInputs = tracing::field::Empty,
            mlflow.spanOutputs = tracing::field::Empty,
            mlflow.spanType = "LLM",
        );
        if trace_payloads_enabled() {
            span.record(
                "mlflow.spanInputs",
                request_to_json(&req.messages, &req.tools).as_str(),
            );
        }
        span
    }
}

/// Decorator that wraps any [`Model`] with telemetry spans.
///
/// Construct at model-resolution time and store as an `Arc<dyn Model>`
/// just like a bare provider:
///
/// ```ignore
/// let raw = OpenAIProvider::with_base_url(url, key).model(name);
/// let model: Arc<dyn Model> = Arc::new(InstrumentedModel::new(raw));
/// ```
pub struct InstrumentedModel<M> {
    inner: M,
}

impl<M> InstrumentedModel<M> {
    pub fn new(inner: M) -> Self {
        Self { inner }
    }
}

#[async_trait]
impl<M: Model> Model for InstrumentedModel<M> {
    fn name(&self) -> &str {
        self.inner.name()
    }

    fn protocol(&self) -> Option<model::BackendProtocol> {
        self.inner.protocol()
    }

    fn provider(&self) -> Option<&model::ProviderName> {
        self.inner.provider()
    }

    fn system(&self) -> &'static str {
        self.inner.system()
    }

    fn endpoint(&self) -> &str {
        self.inner.endpoint()
    }

    fn engine_profile(&self) -> model::EngineProfile {
        self.inner.engine_profile()
    }

    fn limits(&self) -> model::ModelLimits {
        self.inner.limits()
    }

    fn memory_limit(&self, tokens: Option<usize>) {
        self.inner.memory_limit(tokens);
    }

    fn settings(&self) -> model::ModelSettings {
        self.inner.settings()
    }

    fn effort_levels(&self) -> &'static [&'static str] {
        self.inner.effort_levels()
    }

    fn effort_step(&self, level: &str) -> Option<model::EffortStep> {
        self.inner.effort_step(level)
    }

    async fn count_tokens(&self, req: &CompletionRequest) -> Option<usize> {
        self.inner.count_tokens(req).await
    }

    async fn complete(&self, req: CompletionRequest) -> Result<CompletionResponse, ModelError> {
        let span = self.make_span(&req);
        let started = Instant::now();
        let result = self.inner.complete(req).instrument(span.clone()).await;
        if let Ok(ref resp) = result {
            log_request(self.inner.name(), &resp.usage, None, started.elapsed());
            span.record(
                "gen_ai.usage.input_tokens",
                i64::from(resp.usage.input_tokens),
            );
            span.record(
                "gen_ai.usage.output_tokens",
                i64::from(resp.usage.output_tokens),
            );
            span.record(
                "gen_ai.usage.cache_read_tokens",
                i64::from(resp.usage.cache_read_tokens),
            );
            span.record(
                "gen_ai.usage.cache_creation_tokens",
                i64::from(resp.usage.cache_creation_tokens),
            );
            span.record(MAPPED_STOP_FIELD, stop_label(Some(&resp.stop_reason)));
            if trace_payloads_enabled() {
                span.record(
                    "mlflow.spanOutputs",
                    message_to_json(&resp.message).to_string().as_str(),
                );
            }
        }
        result
    }

    fn stream(&self, req: CompletionRequest) -> BoxStream {
        let span = self.make_span(&req);
        let inner = self.inner.stream(req);
        Box::pin(InstrumentedStream {
            inner,
            span,
            recorded: false,
            acc: crate::http::StreamAccumulator::default(),
            model: self.inner.name().to_string(),
            started: Instant::now(),
            first_token: None,
        })
    }
}

/// Wraps a `BoxStream` so each `poll_next` runs inside the
/// `gen_ai.call` span context, and the span's `gen_ai.usage.*` /
/// `mlflow.spanOutputs` fields are recorded when the stream emits
/// [`StreamEvent::Done`]. Uses the same stream fold as provider
/// `complete()` so telemetry cannot drift from non-streaming responses.
struct InstrumentedStream {
    inner: BoxStream,
    span: Span,
    /// True once `Done` has been seen and the output payload + usage
    /// were recorded. Guards against duplicate recording if a provider
    /// emits multiple `Done` events for some reason.
    recorded: bool,
    acc: crate::http::StreamAccumulator,
    model: String,
    started: Instant,
    /// How long after `started` the first output arrived.
    first_token: Option<Duration>,
}

impl Stream for InstrumentedStream {
    type Item = Result<StreamEvent, ModelError>;

    fn poll_next(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let this = self.get_mut();
        // Enter the span for the duration of this poll — keeps nested
        // tracing events / child spans parented under gen_ai.call.
        let _enter = this.span.enter();
        let polled = this.inner.as_mut().poll_next(cx);

        if let Poll::Ready(Some(Ok(ref event))) = polled {
            this.acc.push(event.clone());
            if this.first_token.is_none() && event.is_output() {
                this.first_token = Some(this.started.elapsed());
            }
            match event {
                StreamEvent::Done { usage, stop } if !this.recorded => {
                    this.recorded = true;
                    log_request(&this.model, usage, this.first_token, this.started.elapsed());
                    this.span
                        .record(MAPPED_STOP_FIELD, stop_label(stop.as_ref()));
                    this.span
                        .record("gen_ai.usage.input_tokens", i64::from(usage.input_tokens));
                    this.span
                        .record("gen_ai.usage.output_tokens", i64::from(usage.output_tokens));
                    this.span.record(
                        "gen_ai.usage.cache_read_tokens",
                        i64::from(usage.cache_read_tokens),
                    );
                    this.span.record(
                        "gen_ai.usage.cache_creation_tokens",
                        i64::from(usage.cache_creation_tokens),
                    );
                    if trace_payloads_enabled() {
                        if let Ok(message) = this.acc.assistant_message() {
                            this.span.record(
                                "mlflow.spanOutputs",
                                message_to_json(&message).to_string().as_str(),
                            );
                        }
                    }
                }
                _ => {}
            }
        }

        polled
    }
}

#[cfg(test)]
mod tests {
    #![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    use super::*;
    use futures::StreamExt;
    use model::{BackendProtocol, Usage};

    struct Echo {
        events: Vec<Result<StreamEvent, ModelError>>,
    }

    #[async_trait]
    impl Model for Echo {
        fn name(&self) -> &'static str {
            "echo"
        }
        fn system(&self) -> &'static str {
            "echo"
        }
        fn endpoint(&self) -> &'static str {
            "memory://echo"
        }

        async fn complete(
            &self,
            _req: CompletionRequest,
        ) -> Result<CompletionResponse, ModelError> {
            Ok(CompletionResponse {
                message: Message::assistant_text("ok"),
                usage: Usage {
                    input_tokens: 3,
                    output_tokens: 1,
                    ..Usage::default()
                },
                stop_reason: model::StopReason::EndTurn,
            })
        }

        #[expect(
            clippy::match_wild_err_arm,
            reason = "test mock: the error variants are deliberately unsupported"
        )]
        fn stream(&self, _req: CompletionRequest) -> BoxStream {
            let events = self
                .events
                .iter()
                .map(|r| match r {
                    Ok(e) => Ok(e.clone()),
                    Err(_) => panic!("test fixture errors not cloneable; use Ok variants only"),
                })
                .collect::<Vec<_>>();
            Box::pin(futures::stream::iter(events))
        }
    }

    fn req() -> CompletionRequest {
        CompletionRequest {
            messages: vec![Message::user("hi")],
            tools: vec![],
            reasoning: None,
            max_tokens: None,
            tool_choice: model::ToolChoice::Auto,
        }
    }

    #[tokio::test]
    async fn complete_returns_inner_response() {
        let im = InstrumentedModel::new(Echo { events: vec![] });
        let resp = im.complete(req()).await.unwrap();
        assert_eq!(resp.message.text_content(), "ok");
        assert_eq!(resp.usage.input_tokens, 3);
    }

    #[tokio::test]
    async fn stream_forwards_events_unchanged() {
        let events: Vec<Result<StreamEvent, ModelError>> = vec![
            Ok(StreamEvent::TextDelta("hello".into())),
            Ok(StreamEvent::Done {
                usage: Usage {
                    input_tokens: 5,
                    output_tokens: 2,
                    ..Usage::default()
                },
                stop: None,
            }),
        ];
        let im = InstrumentedModel::new(Echo { events });
        let collected: Vec<_> = im.stream(req()).collect().await;
        assert_eq!(collected.len(), 2);
        assert!(matches!(collected[0], Ok(StreamEvent::TextDelta(_))));
        assert!(matches!(collected[1], Ok(StreamEvent::Done { .. })));
    }

    /// One `info` line per finished request, with what the server reused and
    /// the time to the first output, and no prompt text.
    #[tokio::test]
    async fn a_finished_stream_writes_one_request_line() {
        let (captured, _guard) = crate::test_log::Captured::install();
        let events: Vec<Result<StreamEvent, ModelError>> = vec![
            Ok(StreamEvent::UsageUpdate {
                input: 40,
                output: 0,
            }),
            Ok(StreamEvent::TextDelta("hello".into())),
            Ok(StreamEvent::Done {
                usage: Usage {
                    input_tokens: 40,
                    output_tokens: 2,
                    cache_read_tokens: 32,
                    ..Usage::default()
                },
                stop: None,
            }),
        ];
        let im = InstrumentedModel::new(Echo { events });
        let _: Vec<_> = im.stream(req()).collect().await;

        let lines = captured.infos();
        assert_eq!(lines.len(), 1, "{lines:?}");
        let line = &lines[0];
        assert_eq!(line.get("model").map(String::as_str), Some("echo"));
        assert_eq!(line.get("input_tokens").map(String::as_str), Some("40"));
        assert_eq!(line.get("cached_tokens").map(String::as_str), Some("32"));
        assert_eq!(line.get("output_tokens").map(String::as_str), Some("2"));
        assert!(line.contains_key("first_token_ms"), "{line:?}");
        assert!(line.contains_key("total_ms"), "{line:?}");
        assert!(
            !line.values().any(|value| value.contains("hello")),
            "no reply text in the line: {line:?}"
        );
    }

    /// A response that was not streamed has no first token to time.
    #[tokio::test]
    async fn a_whole_response_writes_a_line_without_a_first_token() {
        let (captured, _guard) = crate::test_log::Captured::install();
        let im = InstrumentedModel::new(Echo { events: vec![] });
        im.complete(req()).await.unwrap();

        let lines = captured.infos();
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert_eq!(lines[0].get("input_tokens").map(String::as_str), Some("3"));
        assert!(!lines[0].contains_key("first_token_ms"), "{:?}", lines[0]);
    }

    #[test]
    fn payload_toggle_round_trips() {
        let before = trace_payloads_enabled();
        set_trace_payloads(false);
        assert!(!trace_payloads_enabled());
        set_trace_payloads(true);
        assert!(trace_payloads_enabled());
        set_trace_payloads(before);
    }

    /// A profile no engine has, so a forward that drops it is seen.
    fn test_profile() -> model::EngineProfile {
        model::EngineProfile {
            enforcement: model::Fact::Documented(model::Enforcement::NoLimit),
            ..model::EngineProfile::UNKNOWN
        }
    }

    /// `InstrumentedModel` wraps EVERY production model (`resolve_model` is the
    /// only place a model becomes `Arc<dyn Model>`), and the `Model` trait
    /// requires decorators to forward each default-bodied method by hand. A
    /// missed `protocol()`/`provider()` forward would silently return `None` through the trait
    /// object, so `CapabilityContext::provider` would be `None` for every real
    /// run and reasoning effort would never ship — the exact failure this
    /// accessor replaced, reintroduced one layer up.
    #[test]
    fn instrumentation_forwards_the_provider_and_its_rendering() {
        struct Inner(model::ProviderName);
        #[async_trait]
        impl Model for Inner {
            fn name(&self) -> &'static str {
                "inner"
            }
            fn protocol(&self) -> Option<BackendProtocol> {
                Some(BackendProtocol::OpenAi)
            }
            fn provider(&self) -> Option<&model::ProviderName> {
                Some(&self.0)
            }
            fn engine_profile(&self) -> model::EngineProfile {
                test_profile()
            }
            async fn complete(
                &self,
                _req: CompletionRequest,
            ) -> Result<CompletionResponse, ModelError> {
                unreachable!("metadata-only test")
            }
            fn stream(&self, _req: CompletionRequest) -> BoxStream {
                unreachable!("metadata-only test")
            }
        }

        let name = model::ProviderName::new("Work OpenAI").unwrap();
        let wrapped = InstrumentedModel::new(Inner(name.clone()));
        assert_eq!(wrapped.protocol(), Some(BackendProtocol::OpenAi));
        assert_eq!(wrapped.provider(), Some(&name));
        assert_eq!(wrapped.engine_profile(), test_profile());
        // `system()` is a rendering of `provider()`, so it must survive the
        // decorator too (it is the OTel `gen_ai.system` attribute).
        assert_eq!(wrapped.system(), "openai");

        // And through the trait object, which is how the agent actually holds it.
        let erased: std::sync::Arc<dyn Model> = std::sync::Arc::new(wrapped);
        assert_eq!(erased.protocol(), Some(BackendProtocol::OpenAi));
        assert_eq!(erased.provider(), Some(&name));
        assert_eq!(erased.engine_profile(), test_profile());
    }

    /// `effort_step` has a `None` default, so a decorator that forgot to forward
    /// it would tell the agent that no level reaches the wire, and the agent
    /// would cut thinking at its own allowance on an engine that takes the level.
    #[test]
    fn instrumentation_forwards_the_effort_step() {
        struct Inner;
        #[async_trait]
        impl Model for Inner {
            fn name(&self) -> &'static str {
                "inner"
            }
            fn effort_step(&self, level: &str) -> Option<model::EffortStep> {
                (level == "xhigh").then_some(model::EffortStep {
                    sent: "xhigh",
                    below: Some("high"),
                })
            }
            async fn complete(
                &self,
                _req: CompletionRequest,
            ) -> Result<CompletionResponse, ModelError> {
                unreachable!("metadata-only test")
            }
            fn stream(&self, _req: CompletionRequest) -> BoxStream {
                unreachable!("metadata-only test")
            }
        }

        let step = Some(model::EffortStep {
            sent: "xhigh",
            below: Some("high"),
        });
        let wrapped = InstrumentedModel::new(Inner);
        assert_eq!(wrapped.effort_step("xhigh"), step);
        assert_eq!(wrapped.effort_step("low"), None);
        let erased: std::sync::Arc<dyn Model> = std::sync::Arc::new(wrapped);
        assert_eq!(erased.effort_step("xhigh"), step);
    }
}
