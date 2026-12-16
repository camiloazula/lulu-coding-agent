#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
use super::*;
use futures::StreamExt;
use model::{
    BackendProtocol, BoxStream, CompletionRequest, CompletionResponse, Message, Model, ModelError,
    ModelSettings, StopReason, StreamEvent,
};

#[cfg(test)]
mod settings_tests {
    use super::*;
    use model::Model;

    #[test]
    fn empty_settings_emit_nothing() {
        let mut body = json!({});
        apply_anthropic_settings(&mut body, &ModelSettings::default());
        assert_eq!(body, json!({}));
    }

    #[test]
    fn emits_anthropic_subset_not_openai_only_knobs() {
        let s = ModelSettings {
            temperature: Some(0.2),
            top_p: Some(0.8),
            top_k: Some(40),
            stop_sequences: Some(vec!["STOP".into()]),
            // OpenAI-only — must NOT reach the Anthropic body:
            seed: Some(7),
            presence_penalty: Some(0.5),
            frequency_penalty: Some(0.5),
            max_tokens: Some(123),
            context_window: Some(456),   // config-only, never on the wire
            reasoning_budget: Some(789), // config-only, never on the wire
            stream_watchdog: Some(model::StreamWatchdog {
                silence_secs: Some(1),
                hard_limit_secs: Some(2),
            }), // config-only, never on the wire
        };
        let mut body = json!({});
        apply_anthropic_settings(&mut body, &s);
        assert_eq!(body["temperature"], json!(0.2));
        assert_eq!(body["top_p"], json!(0.8));
        assert_eq!(body["top_k"], json!(40));
        assert_eq!(body["stop_sequences"], json!(["STOP"]));
        assert!(body.get("seed").is_none(), "seed is OpenAI-only");
        assert!(body.get("presence_penalty").is_none());
        assert!(body.get("frequency_penalty").is_none());
        // max_tokens is applied by the caller (wire floor + thinking interplay),
        // not by this helper.
        assert!(body.get("max_tokens").is_none());
        assert!(
            body.get("context_window").is_none(),
            "context_window is config-only — never sent on the wire"
        );
        assert!(
            !body.to_string().contains("watchdog"),
            "stream_watchdog is config-only — never sent on the wire: {body}"
        );
    }

    #[test]
    fn context_window_uses_official_cloud_fact_not_url_substring() {
        let custom_with_old_substring = AnthropicProvider::with_base_url_and_official_cloud(
            "http://api.anthropic.com.local",
            "k",
            false,
        )
        .model("claude-sonnet-4-5");
        assert_eq!(
            custom_with_old_substring.limits().window_tokens(),
            0,
            "an undiscovered custom-endpoint window is unknown, not a cloud heuristic"
        );

        let official_without_old_substring =
            AnthropicProvider::with_base_url_and_official_cloud("http://localhost", "k", true)
                .model("claude-sonnet-4-5");
        assert_eq!(
            official_without_old_substring.limits().window_tokens(),
            200_000
        );

        let official_one_million =
            AnthropicProvider::with_base_url_and_official_cloud("http://localhost", "k", true)
                .model("claude-sonnet-4-5[1m]");
        assert_eq!(official_one_million.limits().window_tokens(), 1_000_000);
    }

    /// The official cloud's output caps, per model family: what a reasoning
    /// request asks for, and the ceiling of the default reply.
    #[test]
    fn official_cloud_output_caps_by_model() {
        let capability = |name: &str| {
            AnthropicProvider::with_base_url_and_official_cloud("http://localhost", "k", true)
                .model(name)
                .limits()
                .output_cap
                .map(|capability| capability.tokens)
        };
        assert_eq!(capability("claude-opus-5-5"), Some(128_000));
        assert_eq!(capability("claude-haiku-4-5"), Some(64_000));
        assert_eq!(capability("claude-sonnet-4-5"), Some(64_000));
        assert_eq!(capability("claude-opus-4-5"), Some(64_000));
        assert_eq!(capability("claude-opus-4-1"), Some(32_000));
        assert_eq!(capability("claude-3-5-sonnet"), Some(8_192));
        let custom =
            AnthropicProvider::with_base_url_and_official_cloud("http://localhost", "k", false)
                .model("claude-opus-5-5");
        assert_eq!(custom.limits().output_cap, None, "only the official cloud");
    }

    #[test]
    fn custom_context_window_prefers_config_and_discovered_metadata() {
        let endpoint = "http://anthropic-context-window-discovery.test";
        let discovered_model = "custom-discovered-model";
        crate::context_window::remember_context_window(
            BackendProtocol::Anthropic,
            endpoint,
            discovered_model,
            32_768,
        );
        let discovered = AnthropicProvider::with_base_url_and_official_cloud(endpoint, "k", false)
            .model(discovered_model);
        assert_eq!(discovered.limits().window_tokens(), 32_768);

        let configured = AnthropicProvider::with_base_url_and_official_cloud(
            "http://anthropic-context-window-config.test",
            "k",
            false,
        )
        .model("custom-configured-model")
        .with_settings(ModelSettings {
            context_window: Some(65_536),
            ..ModelSettings::default()
        });
        assert_eq!(configured.limits().window_tokens(), 65_536);
    }

    #[test]
    fn tool_choice_required_emits_any_only_with_tools() {
        let mut body = json!({});
        apply_tool_choice(&mut body, model::ToolChoice::Required, true);
        assert_eq!(body["tool_choice"], json!({ "type": "any" }));
        // Auto omits it (Anthropic's default)
        let mut auto = json!({});
        apply_tool_choice(&mut auto, model::ToolChoice::Auto, true);
        assert!(auto.get("tool_choice").is_none());
        // Required with no tools omits it
        let mut no_tools = json!({});
        apply_tool_choice(&mut no_tools, model::ToolChoice::Required, false);
        assert!(no_tools.get("tool_choice").is_none());
    }

    #[tokio::test]
    async fn stream_emits_done_after_message_delta_without_usage_counts() {
        let body = concat!(
            "data: {\"type\":\"message_start\",\"message\":{\"usage\":{\"input_tokens\":7}}}\n\n",
            "data: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"text\"}}\n\n",
            "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"hi\"}}\n\n",
            "data: {\"type\":\"content_block_stop\",\"index\":0}\n\n",
            "data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\"},\"usage\":{}}\n\n",
        );
        let base_url = crate::http::serve_sse_once(body).await;
        let model = AnthropicProvider::with_base_url(base_url, "k").model("m");
        let request = CompletionRequest {
            messages: vec![Message::user("hi")],
            tools: Vec::new(),
            reasoning: None,
            max_tokens: None,
            tool_choice: model::ToolChoice::Auto,
        };

        let events: Vec<StreamEvent> = model
            .stream(request)
            .map(|event| event.expect("stream event"))
            .collect()
            .await;
        assert!(events.iter().any(|event| matches!(
            event,
            StreamEvent::UsageUpdate {
                input: 7,
                output: 0
            }
        )));
        assert!(events
            .iter()
            .any(|event| matches!(event, StreamEvent::TextDelta(text) if text == "hi")));
        assert!(matches!(
            events.last(),
            Some(StreamEvent::Done {
                usage,
                stop: Some(StopReason::EndTurn)
            }) if usage.input_tokens == 7 && usage.output_tokens == 0
        ));
    }

    #[tokio::test]
    async fn usage_includes_anthropic_cache_tokens_and_keeps_breakdown() {
        let body = concat!(
            "data: {\"type\":\"message_start\",\"message\":{\"usage\":{\"input_tokens\":7,\"cache_read_input_tokens\":11,\"cache_creation_input_tokens\":13}}}\n\n",
            "data: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"text\"}}\n\n",
            "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"hi\"}}\n\n",
            "data: {\"type\":\"content_block_stop\",\"index\":0}\n\n",
            "data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\"},\"usage\":{\"output_tokens\":2}}\n\n",
        );
        let base_url = crate::http::serve_sse_once(body).await;
        let model = AnthropicProvider::with_base_url(base_url, "k").model("m");
        let request = CompletionRequest {
            messages: vec![Message::user("hi")],
            tools: Vec::new(),
            reasoning: None,
            max_tokens: None,
            tool_choice: model::ToolChoice::Auto,
        };

        let events: Vec<StreamEvent> = model
            .stream(request)
            .map(|event| event.expect("stream event"))
            .collect()
            .await;

        assert!(events.iter().any(|event| matches!(
            event,
            StreamEvent::UsageUpdate {
                input: 31,
                output: 0
            }
        )));
        assert!(matches!(
            events.last(),
            Some(StreamEvent::Done {
                usage,
                stop: Some(StopReason::EndTurn)
            }) if usage.input_tokens == 31
                && usage.output_tokens == 2
                && usage.cache_read_tokens == 11
                && usage.cache_creation_tokens == 13
        ));
    }

    #[tokio::test]
    async fn invalid_thinking_effort_fails_before_http() {
        let model = AnthropicProvider::with_base_url("http://127.0.0.1:9", "k").model("m");
        let request = CompletionRequest {
            messages: vec![Message::user("hi")],
            tools: Vec::new(),
            reasoning: Some(model::Reasoning::Effort("turbo".into())),
            max_tokens: None,
            tool_choice: model::ToolChoice::Auto,
        };

        let mut stream = model.stream(request);
        let err = stream
            .next()
            .await
            .expect("stream should emit preflight error")
            .expect_err("invalid effort should fail");
        assert!(matches!(&err, ModelError::InvalidRequest { status: 0, .. }));
        let message = err.to_string();
        assert!(message.contains("turbo"), "{message}");
        assert!(
            message.contains("low, medium, high, xhigh, max"),
            "{message}"
        );
    }

    async fn captured_system_block(official_cloud: bool, url_suffix: &str) -> Value {
        let body = concat!(
            "data: {\"type\":\"message_start\",\"message\":{\"usage\":{\"input_tokens\":7}}}\n\n",
            "data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\"},\"usage\":{}}\n\n",
        );
        let (base_url, request_body) = crate::http::serve_sse_once_capturing_request(body).await;
        let model = AnthropicProvider::with_base_url_and_official_cloud(
            format!("{base_url}{url_suffix}"),
            "k",
            official_cloud,
        )
        .model("m");
        let request = CompletionRequest {
            messages: vec![Message::system("system prompt"), Message::user("hi")],
            tools: Vec::new(),
            reasoning: None,
            max_tokens: None,
            tool_choice: model::ToolChoice::Auto,
        };

        let events: Vec<StreamEvent> = model
            .stream(request)
            .map(|event| event.expect("stream event"))
            .collect()
            .await;
        assert!(matches!(
            events.last(),
            Some(StreamEvent::Done {
                stop: Some(StopReason::EndTurn),
                ..
            })
        ));
        let body: Value = serde_json::from_str(&request_body.await.expect("captured request body"))
            .expect("json request body");
        body["system"][0].clone()
    }

    #[tokio::test]
    async fn official_cloud_fact_controls_cache_control_not_url_substring() {
        let official = captured_system_block(true, "").await;
        assert_eq!(official["cache_control"], json!({ "type": "ephemeral" }));

        let custom_with_old_substring =
            captured_system_block(false, "/api.anthropic.com-compatible").await;
        assert!(
            custom_with_old_substring.get("cache_control").is_none(),
            "custom/proxy endpoints must not be treated as official cloud just because the URL contains the old substring"
        );
    }
}

/// The Anthropic side of the `Model::provider()` seam. Same invariant as the
/// `OpenAI` test: the provider comes from the client, never from the model id — so
/// an id that happens to start `openai:` must not flip the answer.
#[test]
fn anthropic_model_reports_its_provider_regardless_of_the_model_id() {
    use model::Model as _;
    let provider = AnthropicProvider::with_base_url("http://127.0.0.1:9", "k");
    for id in ["claude-x", "qwen3:latest", "openai:gpt-5"] {
        let model = provider.model(id);
        assert_eq!(model.protocol(), Some(BackendProtocol::Anthropic), "{id}");
        assert_eq!(model.system(), "anthropic", "{id}");
        assert_eq!(model.name(), id, "the bare id is reported verbatim");
    }
}

/// A model that overrides neither accessor is honest about it: no provider, and
/// `system()` renders the `OTel` "unknown" rather than inventing one. This is what
/// keeps a capability from applying some provider's per-provider state to a
/// client that is neither.
#[test]
fn a_model_that_declares_no_provider_reports_none_and_unknown() {
    struct OutOfTree;
    #[async_trait::async_trait]
    impl Model for OutOfTree {
        fn name(&self) -> &'static str {
            "out-of-tree"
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

    assert_eq!(OutOfTree.provider(), None);
    assert_eq!(OutOfTree.system(), "unknown");
}

/// The Anthropic image wire shape, pinned because `describe_image` depends on
/// it and nothing else did: an image reaches the API as a `base64` `source`
/// block carrying the media type and payload verbatim. The `OpenAI` side has
/// had this covered (`image_parts_keep_the_array_form_and_split_surrounding_text`);
/// Anthropic — the provider a local vision server is most often proxied
/// behind — had not.
#[test]
fn image_parts_are_sent_as_base64_source_blocks() {
    let model = AnthropicProvider::with_base_url("http://127.0.0.1:9", "k").model("m");
    let messages = vec![Message::new(
        Role::User,
        vec![
            Part::Text {
                content: "what is this?".into(),
            },
            Part::Image {
                media_type: "image/png".into(),
                data: "AAAA".into(),
            },
        ],
    )];

    let (system, out) = model.build_messages(&messages);
    assert!(system.is_none(), "no system block was supplied");
    let content = out[0]["content"]
        .as_array()
        .expect("a message with an image keeps the array form");
    assert_eq!(content.len(), 2, "{content:?}");
    assert_eq!(content[0]["text"], "what is this?");
    assert_eq!(
        content[1],
        json!({
            "type": "image",
            "source": { "type": "base64", "media_type": "image/png", "data": "AAAA" }
        }),
        "the base64 payload and media type go out untransformed"
    );
}

/// `Message::user_with_images` is the constructor the `describe_image` tool
/// builds its request with, so what it produces must survive the Anthropic
/// encoder intact: the question leads, the image follows, and an absent
/// question does not leave an empty text block behind (some vision endpoints
/// reject one).
#[test]
fn user_with_images_survives_the_anthropic_encoder() {
    let model = AnthropicProvider::with_base_url("http://127.0.0.1:9", "k").model("m");
    let image = || Part::Image {
        media_type: "image/jpeg".into(),
        data: "Zm9v".into(),
    };

    let (_, out) = model.build_messages(&[Message::user_with_images("describe", vec![image()])]);
    let content = out[0]["content"].as_array().expect("array");
    assert_eq!(content[0]["type"], "text");
    assert_eq!(content[1]["type"], "image");

    let (_, out) = model.build_messages(&[Message::user_with_images("", vec![image()])]);
    let content = out[0]["content"].as_array().expect("array");
    assert_eq!(content.len(), 1, "no empty text block precedes the image");
    assert_eq!(content[0]["type"], "image");
}

/// A reply cut off at the length limit while a local engine was still
/// reasoning is a step of unsigned thinking only, and the run loop answers it
/// with a nudge. The thinking is not sent (the API takes only signed blocks
/// back), but the step is, as `(no output)`: dropping it would put two user
/// messages in a row, which templates that demand alternating roles reject.
/// A signed block still goes back as it came.
#[test]
fn a_step_that_was_only_unsigned_thinking_still_takes_its_turn() {
    let model = AnthropicProvider::with_base_url("http://127.0.0.1:9", "k").model("m");
    let thinking = |signature: &str| {
        Message::new(
            Role::Assistant,
            vec![Part::Thinking {
                content: "cut off mid-thought".into(),
                signature: signature.into(),
            }],
        )
    };
    let messages = vec![
        Message::user("fix a.rs"),
        thinking(""),
        Message::user("answer now"),
    ];

    let (_, out) = model.build_messages(&messages);
    let sent = serde_json::to_string(&out).expect("json");
    let roles: Vec<&str> = out.iter().filter_map(|m| m["role"].as_str()).collect();
    assert_eq!(roles, ["user", "assistant", "user"], "{sent}");
    assert_eq!(
        out[1]["content"],
        json!([{ "type": "text", "text": model::NO_OUTPUT }]),
        "{sent}"
    );
    assert!(!sent.contains("cut off mid-thought"), "{sent}");

    let (_, out) = model.build_messages(&[Message::user("fix a.rs"), thinking("sig")]);
    assert_eq!(out[1]["content"][0]["type"], "thinking");
    assert_eq!(out[1]["content"][0]["signature"], "sig");
    assert_eq!(out[1]["content"].as_array().map(Vec::len), Some(1));
}

mod learning_tests {
    use super::*;
    use model::Model;

    /// On the Anthropic path too, an overflow that names the window teaches
    /// it: oMLX answers `/v1/messages` over its window with "max context
    /// window of 262144 tokens".
    #[tokio::test]
    async fn an_overflow_that_names_the_window_teaches_it() {
        let body = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/engines/omlx/error-overflow.json"),
        )
        .expect("read the fixture");
        let (base_url, _) = crate::http::serve_status_counting(400, body).await;
        let model = AnthropicProvider::with_base_url(base_url, "k").model("learns");
        assert_eq!(model.limits().window, None, "nothing advertised");
        let request = CompletionRequest {
            messages: vec![Message::user("hi")],
            tools: Vec::new(),
            reasoning: None,
            max_tokens: None,
            tool_choice: model::ToolChoice::Auto,
        };
        let first = model.stream(request).next().await.expect("one event");
        assert!(
            matches!(
                first,
                Err(ModelError::ContextOverflow {
                    window: Some(262_144)
                })
            ),
            "{first:?}"
        );
        assert_eq!(
            model.limits().window,
            Some(model::Limit::new(262_144, model::LimitSource::Engine))
        );
    }
}
