//! The redacting model: no secret reaches the inner one, and what it forwards unchanged.

use super::*;
use model::{BackendProtocol, Message, Part, StopReason, ToolChoice, Usage};
use std::sync::Mutex;

/// Records the request it is given and answers with an empty turn.
struct Capturing {
    seen: Mutex<Vec<CompletionRequest>>,
    provider: model::ProviderName,
}

#[async_trait]
impl Model for Capturing {
    fn name(&self) -> &'static str {
        "capturing"
    }
    fn protocol(&self) -> Option<BackendProtocol> {
        Some(BackendProtocol::OpenAi)
    }
    fn provider(&self) -> Option<&model::ProviderName> {
        Some(&self.provider)
    }
    fn endpoint(&self) -> &'static str {
        "http://127.0.0.1:9/v1"
    }
    fn engine_profile(&self) -> model::EngineProfile {
        model::EngineProfile {
            enforcement: model::Fact::Documented(model::Enforcement::NoLimit),
            ..model::EngineProfile::UNKNOWN
        }
    }
    fn limits(&self) -> model::ModelLimits {
        model::ModelLimits::with_window(4321, model::LimitSource::Engine)
    }
    fn effort_levels(&self) -> &'static [&'static str] {
        &["none", "xhigh"]
    }
    fn effort_step(&self, level: &str) -> Option<model::EffortStep> {
        (level == "xhigh").then_some(model::EffortStep {
            sent: "xhigh",
            below: Some("high"),
        })
    }
    async fn complete(&self, request: CompletionRequest) -> Result<CompletionResponse, ModelError> {
        self.seen.lock().unwrap().push(request);
        Ok(CompletionResponse {
            message: Message::assistant_text(""),
            usage: Usage::default(),
            stop_reason: StopReason::EndTurn,
        })
    }
    fn stream(&self, request: CompletionRequest) -> BoxStream {
        self.seen.lock().unwrap().push(request);
        Box::pin(futures::stream::empty())
    }
}

fn fake_anthropic_key() -> String {
    [
        "sk-ant-api03-",
        "aB3dEf6GhIjKlM9nOpQrStUvWxYz",
        "12cD3456eF7gH8",
    ]
    .concat()
}

fn request_with(text: String) -> CompletionRequest {
    CompletionRequest {
        messages: vec![Message::user(text)],
        tools: Vec::new(),
        reasoning: None,
        max_tokens: None,
        tool_choice: ToolChoice::Auto,
    }
}

fn wrapped() -> (RedactingModel, Arc<Capturing>) {
    let inner = Arc::new(Capturing {
        seen: Mutex::new(Vec::new()),
        provider: model::ProviderName::new("Work OpenAI").unwrap(),
    });
    (RedactingModel::new(inner.clone()), inner)
}

/// The shape of the auxiliary calls this exists for: a tool's arguments
/// (the `auto` classifier) and a question about an image (`describe_image`),
/// each echoing a secret. The inner model must never see the secret, on
/// either entry point.
#[tokio::test]
async fn the_inner_model_never_sees_the_secret() {
    let key = fake_anthropic_key();
    let (model, inner) = wrapped();

    let classifier_style = format!(r#"Tool: write Arguments: {{"content":"KEY={key}"}}"#);
    model
        .complete(request_with(classifier_style))
        .await
        .unwrap();

    let vision_style = format!("Request: is the key {key} visible in this screenshot?");
    let mut stream = model.stream(request_with(vision_style));
    use futures::StreamExt as _;
    assert!(stream.next().await.is_none());

    let seen = inner.seen.lock().unwrap();
    assert_eq!(seen.len(), 2);
    for request in seen.iter() {
        let text = request.messages[0].text_content();
        assert!(!text.contains(&key), "secret reached the model: {text}");
        assert!(text.contains("[redacted:api_key]"), "{text}");
    }
}

/// A request with nothing to redact goes through byte-identical, image
/// parts included — the pass must not perturb what it has no rule for.
#[tokio::test]
async fn a_clean_request_is_forwarded_unchanged() {
    let (model, inner) = wrapped();
    let request = CompletionRequest {
        messages: vec![Message::user_with_images(
            "describe this",
            vec![Part::Image {
                media_type: "image/png".into(),
                data: "AAAA".into(),
            }],
        )],
        tools: Vec::new(),
        reasoning: None,
        max_tokens: Some(64),
        tool_choice: ToolChoice::Auto,
    };
    let expected = serde_json::to_value(&request.messages).unwrap();
    model.complete(request).await.unwrap();

    let seen = inner.seen.lock().unwrap();
    assert_eq!(serde_json::to_value(&seen[0].messages).unwrap(), expected);
    assert_eq!(seen[0].max_tokens, Some(64));
}

/// Every metadata accessor is the inner model's. A capability keying
/// per-provider behaviour off the handle (the effort setting, the
/// `/thinking` picker) must see exactly what the agent sees.
#[test]
fn metadata_is_forwarded_not_defaulted() {
    let (model, _) = wrapped();
    assert_eq!(model.name(), "capturing");
    assert_eq!(model.protocol(), Some(BackendProtocol::OpenAi));
    assert_eq!(
        model.provider().map(model::ProviderName::as_str),
        Some("Work OpenAI")
    );
    assert_eq!(model.system(), "openai");
    assert_eq!(model.endpoint(), "http://127.0.0.1:9/v1");
    assert_eq!(model.limits().window_tokens(), 4321);
    assert_eq!(
        model.engine_profile().enforcement,
        model::Fact::Documented(model::Enforcement::NoLimit)
    );
    assert_eq!(model.effort_levels(), &["none", "xhigh"]);
    // The step is the model's own, not the default `None`.
    assert_eq!(
        model.effort_step("xhigh"),
        Some(model::EffortStep {
            sent: "xhigh",
            below: Some("high"),
        })
    );
    assert_eq!(model.effort_step("low"), None);
}
