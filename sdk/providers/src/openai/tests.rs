use super::*;
use futures::StreamExt;
use model::{CompletionRequest, Message, ModelSettings, Part, Role, StopReason, StreamEvent};

#[cfg(test)]
mod chunk_usage_tests {
    use super::*;
    use model::Model;

    #[test]
    fn usage_key_absent_yields_no_usage() {
        // OpenAI's content chunks omit `usage` entirely → keep parsing content.
        let chunk = serde_json::json!({"choices":[{"delta":{"content":"hi"}}]});
        assert!(chunk_usage(&chunk).is_none());
    }

    #[test]
    fn explicit_null_usage_yields_no_usage() {
        // NVIDIA NIM / vLLM send `"usage": null` on EVERY content chunk; this
        // must NOT be mistaken for the end-of-stream usage chunk — doing
        // so dropped the entire answer.
        let chunk = serde_json::json!({"choices":[{"delta":{"content":"hi"}}],"usage":null});
        assert!(chunk_usage(&chunk).is_none());
    }

    #[test]
    fn real_usage_object_is_read() {
        let chunk =
            serde_json::json!({"choices":[],"usage":{"prompt_tokens":5,"completion_tokens":3}});
        let usage = chunk_usage(&chunk).expect("non-null usage is read");
        assert_eq!(
            usage.get("completion_tokens").and_then(Value::as_u64),
            Some(3)
        );
    }

    /// An overflow that names the window teaches it: after llama.cpp's
    /// `exceed_context_size_error` (`n_ctx: 8192`, recorded from a history over
    /// a `-c 8192` launch) the model's window is 8192, as the engine's own,
    /// though the endpoint advertised none.
    #[tokio::test]
    async fn an_overflow_that_names_the_window_teaches_it() {
        let body = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/engines/llamacpp/error-history-over-window.json"),
        )
        .expect("read the fixture");
        let (base_url, _) = crate::http::serve_status_counting(400, body).await;
        let model = OpenAIProvider::with_base_url(base_url, "k").model("learns");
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
                    window: Some(8_192)
                })
            ),
            "{first:?}"
        );
        assert_eq!(
            model.limits().window,
            Some(model::Limit::new(8_192, model::LimitSource::Engine))
        );
    }

    #[tokio::test]
    async fn stream_emits_done_after_normal_close_without_usage_chunk() {
        let body = concat!(
            "data: {\"choices\":[{\"delta\":{\"content\":\"hi\"},\"finish_reason\":null}]}\n\n",
            "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"length\"}]}\n\n",
            "data: [DONE]\n\n",
        );
        let base_url = crate::http::serve_sse_once(body).await;
        let model = OpenAIProvider::with_base_url(base_url, "k").model("m");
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
        assert!(matches!(&events[0], StreamEvent::TextDelta(text) if text == "hi"));
        assert!(matches!(
            events.last(),
            Some(StreamEvent::Done {
                usage,
                stop: Some(StopReason::MaxTokens)
            }) if usage.input_tokens == 0 && usage.output_tokens == 0
        ));
    }

    /// Regression: some local servers attach a cumulative, NON-NULL `usage`
    /// object to EVERY content chunk (verified against a live one). The decoder used
    /// to `continue` on the first non-null usage, so it consumed the whole
    /// answer as end-of-stream metadata and yielded `Done` with no text — the
    /// server then logged a cancelled decode because lulu hung up mid-generation.
    /// Chunk shape below is copied from a real response, `IsDelta` and all.
    #[tokio::test]
    async fn usage_on_every_chunk_still_yields_the_text() {
        let chunk = |content: &str, completion: u32| {
            format!(
                "data: {{\"model\":\"m\",\"choices\":[{{\"delta\":{{\"role\":\"assistant\",\"content\":\"{content}\",\"tool_calls\":[]}},\"message\":{{\"role\":\"assistant\",\"content\":\"{content}\"}},\"index\":0}}],\"usage\":{{\"prompt_tokens\":37,\"completion_tokens\":{completion},\"total_tokens\":{}}},\"IsDelta\":false,\"Successful\":true,\"object\":\"chat.completion.chunk\"}}\n\n",
                37 + completion
            )
        };
        let body = format!(
            "{}{}data: {{\"choices\":[{{\"delta\":{{}},\"finish_reason\":\"stop\"}}],\"usage\":{{\"prompt_tokens\":37,\"completion_tokens\":2,\"total_tokens\":39}}}}\n\ndata: [DONE]\n\n",
            chunk("It", 1),
            chunk(" works", 2),
        );

        let base_url = crate::http::serve_sse_once(&body).await;
        let model = OpenAIProvider::with_base_url(base_url, "k").model("m");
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

        let text: String = events
            .iter()
            .filter_map(|event| match event {
                StreamEvent::TextDelta(delta) => Some(delta.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(text, "It works", "events: {events:?}");
        assert!(
            matches!(
                events.last(),
                Some(StreamEvent::Done {
                    usage,
                    stop: Some(StopReason::EndTurn)
                }) if usage.input_tokens == 37 && usage.output_tokens == 2
            ),
            "events: {events:?}"
        );
    }

    #[tokio::test]
    async fn thinking_tags_are_plain_text_when_thinking_inactive() {
        let body = concat!(
            "data: {\"choices\":[{\"delta\":{\"content\":\"a<thinking>b</thinking>c\"},\"finish_reason\":null}]}\n\n",
            "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n",
            "data: [DONE]\n\n",
        );
        let base_url = crate::http::serve_sse_once(body).await;
        let model = OpenAIProvider::with_base_url(base_url, "k").model("m");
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

        assert!(matches!(
            &events[0],
            StreamEvent::TextDelta(text) if text == "a<thinking>b</thinking>c"
        ));
        assert!(!events
            .iter()
            .any(|event| matches!(event, StreamEvent::ThinkingDelta(_))));
    }

    #[tokio::test]
    async fn thinking_tags_split_when_thinking_active() {
        let body = concat!(
            "data: {\"choices\":[{\"delta\":{\"content\":\"a<thinking>b</thinking>c\"},\"finish_reason\":null}]}\n\n",
            "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n",
            "data: [DONE]\n\n",
        );
        let base_url = crate::http::serve_sse_once(body).await;
        let model = OpenAIProvider::with_base_url(base_url, "k").model("m");
        let request = CompletionRequest {
            messages: vec![Message::user("hi")],
            tools: Vec::new(),
            reasoning: Some(model::Reasoning::Effort("low".into())),
            max_tokens: None,
            tool_choice: model::ToolChoice::Auto,
        };

        let events: Vec<StreamEvent> = model
            .stream(request)
            .map(|event| event.expect("stream event"))
            .collect()
            .await;

        assert!(matches!(&events[0], StreamEvent::TextDelta(text) if text == "a"));
        assert!(matches!(&events[1], StreamEvent::ThinkingDelta(text) if text == "b"));
        assert!(matches!(&events[2], StreamEvent::TextDelta(text) if text == "c"));
    }

    /// No step's thinking is sent, the newest's included: an earlier chain of
    /// thought is stale once its call has a result, and a long turn of a
    /// reasoning model would otherwise carry every one of them.
    #[test]
    fn no_assistant_message_sends_its_thinking() {
        let model = OpenAIProvider::with_base_url("http://127.0.0.1:9/v1", "k").model("m");
        let call = |id: &str| Part::ToolCall {
            id: id.into(),
            name: "read".into(),
            args: serde_json::json!({ "path": "a.rs" }),
        };
        let result = |id: &str| Part::ToolResult {
            call_id: id.into(),
            content: "ok".into(),
        };
        let messages = vec![
            Message::user("fix a.rs"),
            Message::new(Role::Assistant, vec![thinking("first"), call("1")]),
            Message::new(Role::User, vec![result("1")]),
            Message::new(
                Role::Assistant,
                vec![
                    thinking("newest"),
                    Part::Text {
                        content: "reading it".into(),
                    },
                    call("2"),
                ],
            ),
            Message::new(Role::User, vec![result("2")]),
        ];

        let out = model.build_messages(&messages);
        let sent = serde_json::to_string(&out).expect("json");
        for stale in ["first", "newest", "<thinking>"] {
            assert!(!sent.contains(stale), "{stale}: {sent}");
        }
        let roles: Vec<&str> = out
            .iter()
            .filter_map(|message| message["role"].as_str())
            .collect();
        assert_eq!(
            roles,
            ["user", "assistant", "tool", "assistant", "tool"],
            "{sent}"
        );
        assert!(out[1].get("content").is_none(), "{sent}");
        assert_eq!(out[1]["tool_calls"][0]["id"], "1");
        assert_eq!(out[3]["content"], "reading it");
        assert_eq!(out[3]["tool_calls"][0]["id"], "2");
    }

    /// A reply cut off at the length limit while it was still reasoning is a
    /// step of thinking only, and the run loop answers it with a nudge. Its
    /// thinking is not sent, but the step is, as `(no output)`: dropping it
    /// would put two user messages in a row, which templates that demand
    /// alternating roles reject.
    #[test]
    fn a_step_that_was_only_thinking_still_takes_its_turn() {
        let model = OpenAIProvider::with_base_url("http://127.0.0.1:9/v1", "k").model("m");
        let messages = vec![
            Message::user("fix a.rs"),
            Message::new(Role::Assistant, vec![thinking("cut off mid-thought")]),
            Message::user("answer now"),
        ];

        for out in [
            model.build_messages(&messages),
            request::encode_messages(&messages),
        ] {
            let sent = serde_json::to_string(&out).expect("json");
            let roles: Vec<&str> = out
                .iter()
                .filter_map(|message| message["role"].as_str())
                .collect();
            assert_eq!(roles, ["user", "assistant", "user"], "{sent}");
            assert_eq!(out[1]["content"], model::NO_OUTPUT, "{sent}");
            assert!(!sent.contains("cut off mid-thought"), "{sent}");
        }
    }

    fn thinking(content: &str) -> Part {
        Part::Thinking {
            content: content.into(),
            signature: String::new(),
        }
    }

    /// `Model::provider()` is the seam the reasoning-effort fix hangs on: the
    /// capability reads it off the context instead of parsing a model name. It
    /// must report the provider even for a model id that LOOKS like it carries a
    /// provider prefix of its own, and `system()` must render from it (the `OTel`
    /// `gen_ai.system` attribute) rather than being a second source of truth.
    #[test]
    fn openai_model_reports_its_provider_regardless_of_the_model_id() {
        use model::Model as _;
        let provider = OpenAIProvider::with_base_url("http://127.0.0.1:9/v1", "k");
        for id in [
            "gpt-5",
            // A colon-bearing local id: the shape that used to be misparsed.
            "qwen2.5-14b-instruct-generic-gpu:4",
            // An id whose prefix is a real provider name — must NOT change the answer.
            "anthropic:claude-x",
        ] {
            let model = provider.model(id);
            assert_eq!(model.protocol(), Some(BackendProtocol::OpenAi), "{id}");
            assert_eq!(model.system(), "openai", "{id}");
            assert_eq!(model.name(), id, "the bare id is reported verbatim");
        }
    }

    /// Capabilities append transient per-request context as an EXTRA text part
    /// (workspace-context's tail block, the work ledger), so even a one-word
    /// prompt reaches the encoder as two text parts. Those must leave as ONE
    /// string: strict OpenAI-compatible servers read `content` with a plain
    /// string getter, and one local server was measured folding the parts
    /// array into the prompt as literal JSON (40 prompt tokens for "hi" vs 30).
    #[test]
    fn adjacent_text_parts_collapse_to_a_single_string() {
        let model = OpenAIProvider::with_base_url("http://127.0.0.1:9/v1", "k").model("m");
        let messages = vec![Message::new(
            Role::User,
            vec![
                Part::Text {
                    content: "hello".into(),
                },
                Part::Text {
                    content: "\n\nContext for this request:\n\ncwd=/tmp".into(),
                },
            ],
        )];

        let out = model.build_messages(&messages);
        assert_eq!(out.len(), 1);
        assert_eq!(
            out[0]["content"],
            "hello\n\nContext for this request:\n\ncwd=/tmp"
        );
        assert!(
            out[0]["content"].is_string(),
            "content must be a string, not a parts array: {}",
            out[0]["content"]
        );
    }

    /// The array form is still required when a non-text part is present, and
    /// coalescing must not reorder or swallow it: the text parts on either side
    /// of an image stay separate parts.
    #[test]
    fn image_parts_keep_the_array_form_and_split_surrounding_text() {
        let model = OpenAIProvider::with_base_url("http://127.0.0.1:9/v1", "k").model("m");
        let messages = vec![Message::new(
            Role::User,
            vec![
                Part::Text {
                    content: "before".into(),
                },
                Part::Image {
                    media_type: "image/png".into(),
                    data: "AAAA".into(),
                },
                Part::Text {
                    content: "after-1".into(),
                },
                Part::Text {
                    content: "after-2".into(),
                },
            ],
        )];

        let out = model.build_messages(&messages);
        let content = out[0]["content"].as_array().expect("array with an image");
        assert_eq!(content.len(), 3, "{content:?}");
        assert_eq!(content[0]["text"], "before");
        assert_eq!(content[1]["type"], "image_url");
        // The two trailing text parts merged; the image did not absorb them.
        assert_eq!(content[2]["text"], "after-1after-2");
    }
}

#[cfg(test)]
mod official_cloud_tests {
    use super::*;
    use futures::StreamExt;
    use model::Model;

    #[test]
    fn context_window_uses_official_cloud_fact_not_url_substring() {
        let custom_with_old_substring = OpenAIProvider::with_base_url_and_official_cloud(
            "http://api.openai.com.local/v1",
            "k",
            false,
        )
        .model("gpt-5-mini");
        assert_eq!(
            custom_with_old_substring.limits().window_tokens(),
            0,
            "an undiscovered custom-endpoint window is unknown, not a guessed hard limit"
        );

        let official_without_old_substring =
            OpenAIProvider::with_base_url_and_official_cloud("http://localhost/v1", "k", true)
                .model("gpt-5-mini");
        assert_eq!(
            official_without_old_substring.limits().window_tokens(),
            1_050_000
        );
    }

    #[tokio::test]
    async fn invalid_thinking_effort_fails_before_http() {
        let model = OpenAIProvider::with_base_url("http://127.0.0.1:9/v1", "k").model("m");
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
            message.contains("none, low, medium, high, xhigh"),
            "{message}"
        );
    }
}

#[cfg(test)]
mod strict_tools_tests {
    use super::*;
    use model::ToolDef;

    fn sample_tool() -> ToolDef {
        ToolDef::new(
            "do_it",
            "does it",
            serde_json::json!({"type":"object","properties":{}}),
        )
    }

    #[test]
    fn strict_on_emits_strict_flag() {
        // Default model() has strict_tools on.
        let message = OpenAIProvider::openai("k").model("m");
        let tools = message.build_tools(&[sample_tool()]);
        assert_eq!(tools[0]["function"]["strict"], serde_json::json!(true));
    }

    #[test]
    fn strict_off_drops_strict_flag() {
        let message = OpenAIProvider::openai("k")
            .model("m")
            .with_strict_tools(false);
        let tools = message.build_tools(&[sample_tool()]);
        assert!(
            tools[0]["function"].get("strict").is_none(),
            "strict flag must be absent when strict_tools is off"
        );
    }

    fn tool_with_optional() -> ToolDef {
        // Mirrors schemars output for a struct with one required + one optional
        // field: the optional is simply omitted from `required`.
        ToolDef::new(
            "search",
            "search",
            serde_json::json!({
                "type": "object",
                "properties": {
                    "pattern": { "type": "string" },
                    "limit": { "type": "integer" },
                },
                "required": ["pattern"],
            }),
        )
    }

    #[test]
    fn strict_schema_requires_all_props_and_forbids_extras() {
        // The ship-blocker fix: under strict, OpenAI 400s unless every property
        // is `required` and `additionalProperties:false` is set.
        let message = OpenAIProvider::openai("k").model("m"); // strict on by default
        let tools = message.build_tools(&[tool_with_optional()]);
        let params = &tools[0]["function"]["parameters"];

        assert_eq!(params["additionalProperties"], serde_json::json!(false));
        let required = params["required"].as_array().unwrap();
        assert!(required.iter().any(|value| value == "pattern"));
        assert!(
            required.iter().any(|value| value == "limit"),
            "previously-optional field must be promoted to required"
        );
        // ...and made nullable so "may be omitted" is preserved as "may be null".
        assert_eq!(
            params["properties"]["limit"]["type"],
            serde_json::json!(["integer", "null"])
        );
    }

    #[test]
    fn strict_off_leaves_schema_untouched() {
        let message = OpenAIProvider::openai("k")
            .model("m")
            .with_strict_tools(false);
        let tools = message.build_tools(&[tool_with_optional()]);
        let params = &tools[0]["function"]["parameters"];
        assert!(params.get("additionalProperties").is_none());
        assert_eq!(params["required"], serde_json::json!(["pattern"]));
    }

    #[test]
    fn strict_strips_default_and_int_format_but_keeps_minimum() {
        // schemars emits `default` for #[serde(default)] fields and integer
        // `format`s — both rejected by strict; `minimum` and supported string
        // formats must survive. Regression for the strict-mode 400 the prior
        // (hand-built) tests couldn't catch because they omitted `default`.
        let tool = ToolDef::new(
            "t",
            "t",
            serde_json::json!({
                "type": "object",
                "properties": {
                    "limit": { "type": "integer", "format": "uint32", "minimum": 0, "default": 10 },
                    "id": { "type": "string", "format": "uuid" },
                },
                "required": ["id"],
            }),
        );
        let message = OpenAIProvider::openai("k").model("m"); // strict on
        let tools = message.build_tools(&[tool]);
        let limit = &tools[0]["function"]["parameters"]["properties"]["limit"];
        assert!(limit.get("default").is_none(), "default must be stripped");
        assert!(
            limit.get("format").is_none(),
            "integer format must be stripped"
        );
        assert_eq!(limit["minimum"], serde_json::json!(0), "minimum kept");
        // A supported string format survives.
        assert_eq!(
            tools[0]["function"]["parameters"]["properties"]["id"]["format"],
            serde_json::json!("uuid")
        );
    }

    #[test]
    fn empty_settings_emit_no_sampling_keys() {
        // The official cloud: nothing at all, so the account default applies.
        let mut body = serde_json::json!({});
        apply_openai_settings(&mut body, &ModelSettings::default(), None, true);
        assert_eq!(body, serde_json::json!({}));
        // A local server: only the fallback `max_tokens` (its own default
        // may be tiny or unbounded).
        let mut body = serde_json::json!({});
        apply_openai_settings(&mut body, &ModelSettings::default(), None, false);
        assert_eq!(
            body,
            serde_json::json!({ "max_tokens": crate::UNSET_MAX_TOKENS })
        );
    }

    /// The official cloud takes `max_completion_tokens`: current models
    /// reject or deprecate `max_tokens`.
    #[test]
    fn the_cloud_takes_max_completion_tokens() {
        let mut body = serde_json::json!({});
        apply_openai_settings(&mut body, &ModelSettings::default(), Some(4_096), true);
        assert_eq!(body, serde_json::json!({ "max_completion_tokens": 4096 }));
    }

    #[test]
    fn emits_openai_subset_not_anthropic_only_top_k() {
        let settings = ModelSettings {
            temperature: Some(0.3),
            max_tokens: Some(1000),
            top_p: Some(0.9),
            seed: Some(7),
            presence_penalty: Some(0.1),
            frequency_penalty: Some(0.2),
            stop_sequences: Some(vec!["X".into()]),
            top_k: Some(40),             // Anthropic-only
            context_window: Some(123),   // config-only, never on the wire
            reasoning_budget: Some(456), // config-only, never on the wire
            stream_watchdog: Some(model::StreamWatchdog {
                silence_secs: Some(1),
                hard_limit_secs: Some(2),
            }), // config-only, never on the wire
        };
        let mut body = serde_json::json!({});
        apply_openai_settings(&mut body, &settings, None, false);
        assert_eq!(body["temperature"], serde_json::json!(0.3));
        assert_eq!(body["max_tokens"], serde_json::json!(1000));
        assert_eq!(body["top_p"], serde_json::json!(0.9));
        assert_eq!(body["seed"], serde_json::json!(7));
        assert_eq!(body["presence_penalty"], serde_json::json!(0.1));
        assert_eq!(body["frequency_penalty"], serde_json::json!(0.2));
        assert_eq!(body["stop"], serde_json::json!(["X"]));
        assert!(body.get("top_k").is_none(), "top_k is Anthropic-only");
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
    fn per_request_max_tokens_overrides_settings() {
        let settings = ModelSettings {
            max_tokens: Some(100),
            ..ModelSettings::default()
        };
        let mut body = serde_json::json!({});
        apply_openai_settings(&mut body, &settings, Some(500), false);
        assert_eq!(body["max_tokens"], serde_json::json!(500));
    }

    #[test]
    fn extra_body_merges_and_overrides() {
        let mut body = serde_json::json!({ "model": "m", "temperature": 0.2 });
        let extra = serde_json::json!({
            "guided_decoding_backend": "outlines",
            "temperature": 0.0
        })
        .as_object()
        .unwrap()
        .clone();
        apply_extra_body(&mut body, &extra);
        // new field added
        assert_eq!(
            body["guided_decoding_backend"],
            serde_json::json!("outlines")
        );
        // user key overrides lulu's computed field
        assert_eq!(body["temperature"], serde_json::json!(0.0));
        // empty bag is a no-op
        let mut untouched = serde_json::json!({ "model": "m" });
        apply_extra_body(&mut untouched, &serde_json::Map::new());
        assert_eq!(untouched, serde_json::json!({ "model": "m" }));
    }

    #[test]
    fn tool_choice_required_emits_only_with_tools() {
        let mut body = serde_json::json!({});
        apply_tool_choice(&mut body, model::ToolChoice::Required, true);
        assert_eq!(body["tool_choice"], serde_json::json!("required"));
        // Auto omits it
        let mut auto = serde_json::json!({});
        apply_tool_choice(&mut auto, model::ToolChoice::Auto, true);
        assert!(auto.get("tool_choice").is_none());
        // Required with no tools omits it (a required choice with no tools 400s)
        let mut no_tools = serde_json::json!({});
        apply_tool_choice(&mut no_tools, model::ToolChoice::Required, false);
        assert!(no_tools.get("tool_choice").is_none());
    }
}
