use super::*;
use futures::StreamExt;
use model::{CompletionRequest, Message, ModelSettings, StopReason, StreamEvent};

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
            context_window: Some(456), // config-only, never on the wire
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
        let req = CompletionRequest {
            messages: vec![Message::system("system prompt"), Message::user("hi")],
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
