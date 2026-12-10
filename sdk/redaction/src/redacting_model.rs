//! [`RedactingModel`]: the redaction pass as a [`Model`] decorator, for the
//! auxiliary requests capabilities make on their own.
//!
//! The agent's own request is scrubbed at its serialization boundary in the
//! run loop (`agent`'s request cycle). But a capability handed the live client
//! through `CapabilityContext::model` — the permission gate's `auto`
//! classifier, `describe_image`'s vision call — builds and sends a request the
//! run loop never sees. Those requests carry agent-authored text (a tool's
//! serialized arguments, a question about a screenshot) that can echo a secret
//! from context, so they need the same pass. Doing it HERE, on the handle,
//! means every present and future caller of that handle is covered without
//! each having to remember to scrub — the same reason the main pass is a
//! boundary and not a peer hook.
//!
//! The scrub uses a fresh cache per request rather than the session's. That
//! cache is keyed by message position and identity for the agent's growing
//! history; an auxiliary request is a different, tiny message list, and
//! sharing the cache would have it truncate the main request's entries every
//! call. Redaction itself is identical either way — the cache is an
//! optimisation, not part of the policy.

use std::sync::Arc;

use async_trait::async_trait;
use model::{BoxStream, CompletionRequest, CompletionResponse, Model, ModelError};

/// A [`Model`] that scrubs each request's messages before forwarding it.
///
/// Forwards every metadata accessor to the inner model: the decorator must
/// be indistinguishable from what it wraps (provider, endpoint, settings,
/// effort levels), or a capability keying behaviour off those would see a
/// different model than the agent does.
pub struct RedactingModel {
    inner: Arc<dyn Model>,
}

impl RedactingModel {
    #[must_use]
    pub fn new(inner: Arc<dyn Model>) -> Self {
        Self { inner }
    }

    fn scrubbed(mut req: CompletionRequest) -> CompletionRequest {
        let hits = crate::scrub_messages(&mut req.messages);
        if hits > 0 {
            tracing::debug!(
                pattern_kinds = hits,
                "redacted secrets from auxiliary model request"
            );
        }
        req
    }
}

#[async_trait]
impl Model for RedactingModel {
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
        // A count request leaves the machine too.
        self.inner.count_tokens(&Self::scrubbed(req.clone())).await
    }
    async fn complete(&self, req: CompletionRequest) -> Result<CompletionResponse, ModelError> {
        self.inner.complete(Self::scrubbed(req)).await
    }
    fn stream(&self, req: CompletionRequest) -> BoxStream {
        self.inner.stream(Self::scrubbed(req))
    }
}

#[cfg(test)]
mod tests {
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
        async fn complete(&self, req: CompletionRequest) -> Result<CompletionResponse, ModelError> {
            self.seen.lock().unwrap().push(req);
            Ok(CompletionResponse {
                message: Message::assistant_text(""),
                usage: Usage::default(),
                stop_reason: StopReason::EndTurn,
            })
        }
        fn stream(&self, req: CompletionRequest) -> BoxStream {
            self.seen.lock().unwrap().push(req);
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
        for req in seen.iter() {
            let text = req.messages[0].text_content();
            assert!(!text.contains(&key), "secret reached the model: {text}");
            assert!(text.contains("[redacted:api_key]"), "{text}");
        }
    }

    /// A request with nothing to redact goes through byte-identical, image
    /// parts included — the pass must not perturb what it has no rule for.
    #[tokio::test]
    async fn a_clean_request_is_forwarded_unchanged() {
        let (model, inner) = wrapped();
        let req = CompletionRequest {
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
        let expected = serde_json::to_value(&req.messages).unwrap();
        model.complete(req).await.unwrap();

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
}
