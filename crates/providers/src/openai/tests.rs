use super::*;
use futures::StreamExt;
use model::{CompletionRequest, Message, ModelSettings, Part, Role, StopReason, StreamEvent};

#[cfg(test)]
mod terminal_usage_tests {
    use super::*;
    use model::Model;

    #[test]
    fn usage_key_absent_is_not_terminal() {
        // OpenAI's content chunks omit `usage` entirely → keep parsing content.
        let chunk = serde_json::json!({"choices":[{"delta":{"content":"hi"}}]});
        assert!(terminal_usage(&chunk).is_none());
    }

    #[test]
    fn explicit_null_usage_is_not_terminal() {
        // NVIDIA NIM / vLLM send `"usage": null` on EVERY content chunk; this
        // must NOT be mistaken for the end-of-stream usage chunk (H13) — doing
        // so dropped the entire answer.
        let chunk = serde_json::json!({"choices":[{"delta":{"content":"hi"}}],"usage":null});
        assert!(terminal_usage(&chunk).is_none());
    }

    #[test]
    fn real_usage_object_is_terminal() {
        let chunk =
            serde_json::json!({"choices":[],"usage":{"prompt_tokens":5,"completion_tokens":3}});
        let usage = terminal_usage(&chunk).expect("non-null usage is terminal");
        assert_eq!(
            usage.get("completion_tokens").and_then(Value::as_u64),
            Some(3)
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
        let req = CompletionRequest {
            messages: vec![Message::user("hi")],
            tools: Vec::new(),
            thinking: None,
            max_tokens: None,
            tool_choice: model::ToolChoice::Auto,
        };

        let events: Vec<StreamEvent> = model
            .stream(req)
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

    #[tokio::test]
    async fn thinking_tags_are_plain_text_when_thinking_inactive() {
        let body = concat!(
            "data: {\"choices\":[{\"delta\":{\"content\":\"a<thinking>b</thinking>c\"},\"finish_reason\":null}]}\n\n",
            "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n",
            "data: [DONE]\n\n",
        );
        let base_url = crate::http::serve_sse_once(body).await;
        let model = OpenAIProvider::with_base_url(base_url, "k").model("m");
        let req = CompletionRequest {
            messages: vec![Message::user("hi")],
            tools: Vec::new(),
            thinking: None,
            max_tokens: None,
            tool_choice: model::ToolChoice::Auto,
        };

        let events: Vec<StreamEvent> = model
            .stream(req)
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
        let req = CompletionRequest {
            messages: vec![Message::user("hi")],
            tools: Vec::new(),
            thinking: Some("low".into()),
            max_tokens: None,
            tool_choice: model::ToolChoice::Auto,
        };

        let events: Vec<StreamEvent> = model
            .stream(req)
            .map(|event| event.expect("stream event"))
            .collect()
            .await;

        assert!(matches!(&events[0], StreamEvent::TextDelta(text) if text == "ac"));
        assert!(matches!(&events[1], StreamEvent::ThinkingDelta(text) if text == "b"));
    }

    #[test]
    fn thinking_replay_wrapper_is_gated_on_active_thinking() {
        let model = OpenAIProvider::with_base_url("http://127.0.0.1:9/v1", "k").model("m");
        let msgs = vec![Message {
            role: Role::Assistant,
            parts: vec![Part::Thinking {
                content: "reason".into(),
                signature: String::new(),
            }],
        }];

        let inactive = model.build_messages(&msgs, false);
        assert_eq!(inactive[0]["content"], "reason");

        let active = model.build_messages(&msgs, true);
        assert_eq!(active[0]["content"], "<thinking>reason</thinking>");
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
        assert_eq!(custom_with_old_substring.context_window_tokens(), 4096);

        let official_without_old_substring =
            OpenAIProvider::with_base_url_and_official_cloud("http://localhost/v1", "k", true)
                .model("gpt-5-mini");
        assert_eq!(
            official_without_old_substring.context_window_tokens(),
            1_000_000
        );
    }

    #[tokio::test]
    async fn invalid_thinking_effort_fails_before_http() {
        let model = OpenAIProvider::with_base_url("http://127.0.0.1:9/v1", "k").model("m");
        let req = CompletionRequest {
            messages: vec![Message::user("hi")],
            tools: Vec::new(),
            thinking: Some("turbo".into()),
            max_tokens: None,
            tool_choice: model::ToolChoice::Auto,
        };

        let mut stream = model.stream(req);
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
        let m = OpenAIProvider::openai("k").model("m");
        let tools = m.build_tools(&[sample_tool()]);
        assert_eq!(tools[0]["function"]["strict"], serde_json::json!(true));
    }

    #[test]
    fn strict_off_drops_strict_flag() {
        let m = OpenAIProvider::openai("k")
            .model("m")
            .with_strict_tools(false);
        let tools = m.build_tools(&[sample_tool()]);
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
        let m = OpenAIProvider::openai("k").model("m"); // strict on by default
        let tools = m.build_tools(&[tool_with_optional()]);
        let params = &tools[0]["function"]["parameters"];

        assert_eq!(params["additionalProperties"], serde_json::json!(false));
        let required = params["required"].as_array().unwrap();
        assert!(required.iter().any(|v| v == "pattern"));
        assert!(
            required.iter().any(|v| v == "limit"),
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
        let m = OpenAIProvider::openai("k")
            .model("m")
            .with_strict_tools(false);
        let tools = m.build_tools(&[tool_with_optional()]);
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
        let m = OpenAIProvider::openai("k").model("m"); // strict on
        let tools = m.build_tools(&[tool]);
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
        let mut body = serde_json::json!({});
        apply_openai_settings(&mut body, &ModelSettings::default(), None);
        assert_eq!(body, serde_json::json!({}));
    }

    #[test]
    fn emits_openai_subset_not_anthropic_only_top_k() {
        let s = ModelSettings {
            temperature: Some(0.3),
            max_tokens: Some(1000),
            top_p: Some(0.9),
            seed: Some(7),
            presence_penalty: Some(0.1),
            frequency_penalty: Some(0.2),
            stop_sequences: Some(vec!["X".into()]),
            top_k: Some(40),           // Anthropic-only
            context_window: Some(123), // config-only, never on the wire
        };
        let mut body = serde_json::json!({});
        apply_openai_settings(&mut body, &s, None);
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
    }

    #[test]
    fn per_request_max_tokens_overrides_settings() {
        let s = ModelSettings {
            max_tokens: Some(100),
            ..ModelSettings::default()
        };
        let mut body = serde_json::json!({});
        apply_openai_settings(&mut body, &s, Some(500));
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
