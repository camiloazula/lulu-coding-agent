//! The instrumented model: what it forwards and the request lines it writes.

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

    async fn complete(&self, _req: CompletionRequest) -> Result<CompletionResponse, ModelError> {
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

fn request() -> CompletionRequest {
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
    let response = im.complete(request()).await.unwrap();
    assert_eq!(response.message.text_content(), "ok");
    assert_eq!(response.usage.input_tokens, 3);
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
    let collected: Vec<_> = im.stream(request()).collect().await;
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
    let _: Vec<_> = im.stream(request()).collect().await;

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
    im.complete(request()).await.unwrap();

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
/// object, so `ModelScope::provider` would be `None` for every real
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
