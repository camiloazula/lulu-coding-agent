use super::{
    classify_http_error, classify_sse_error_event, complete_from_stream, is_context_overflow,
    is_transient_overload, MAX_RETRY_AFTER_SECS,
};
use model::{ModelError, Part, StopReason, StreamErrorKind, StreamEvent, Usage};
use reqwest::header::HeaderMap;

#[test]
fn overflow_via_openai_code() {
    let body = r#"{"error":{"code":"context_length_exceeded","message":"too long"}}"#;
    assert!(is_context_overflow(body));
}

#[test]
fn overflow_via_anthropic_message() {
    let body = r#"{"error":{"type":"invalid_request_error","message":"prompt is too long: 250000 tokens > 200000"}}"#;
    assert!(is_context_overflow(body));
}

#[test]
fn auth_error_mentioning_token_is_not_overflow() {
    let body =
        r#"{"error":{"code":"invalid_api_key","message":"Incorrect API key / token provided"}}"#;
    assert!(!is_context_overflow(body));
}

#[test]
fn rate_limit_classified_with_retry_after() {
    let mut h = HeaderMap::new();
    h.insert(reqwest::header::RETRY_AFTER, "30".parse().unwrap());
    match classify_http_error(429, &h, "slow down") {
        ModelError::RateLimited { retry_after_secs } => assert_eq!(retry_after_secs, Some(30)),
        other => panic!("expected RateLimited, got {other:?}"),
    }
}

#[test]
fn retry_after_is_capped() {
    let mut h = HeaderMap::new();
    h.insert(reqwest::header::RETRY_AFTER, "86400".parse().unwrap());
    match classify_http_error(429, &h, "slow down") {
        ModelError::RateLimited { retry_after_secs } => {
            assert_eq!(retry_after_secs, Some(MAX_RETRY_AFTER_SECS));
        }
        other => panic!("expected RateLimited, got {other:?}"),
    }
}

#[test]
fn auth_and_invalid_request_are_typed() {
    let h = HeaderMap::new();
    match classify_http_error(
        401,
        &h,
        r#"{"error":{"code":"invalid_api_key","message":"bad key"}}"#,
    ) {
        ModelError::Auth { status, .. } => assert_eq!(status, 401),
        other => panic!("expected Auth, got {other:?}"),
    }
    match classify_http_error(
        400,
        &h,
        r#"{"error":{"type":"invalid_request_error","message":"bad request"}}"#,
    ) {
        ModelError::InvalidRequest { status, .. } => assert_eq!(status, 400),
        other => panic!("expected InvalidRequest, got {other:?}"),
    }
}

#[test]
fn sse_error_event_classifies_provider_errors() {
    let event = serde_json::json!({
        "error": {
            "message": "stream exploded"
        }
    });
    match classify_sse_error_event(&event) {
        ModelError::Stream {
            kind,
            message,
            retryable,
        } => {
            assert_eq!(kind, StreamErrorKind::Provider);
            assert_eq!(message, "stream exploded");
            assert!(!retryable);
        }
        other => panic!("expected Stream error, got {other:?}"),
    }

    let overflow = serde_json::json!({
        "error": {
            "code": "context_length_exceeded",
            "message": "too long"
        }
    });
    assert!(matches!(
        classify_sse_error_event(&overflow),
        ModelError::ContextOverflow
    ));

    let malformed = serde_json::json!({ "error": { "message": 42 } });
    match classify_sse_error_event(&malformed) {
        ModelError::Stream { message, .. } => {
            assert!(message.contains("unknown error (raw event:"));
            assert!(message.contains("\"message\":42"));
        }
        other => panic!("expected raw Stream error, got {other:?}"),
    }

    let overloaded = serde_json::json!({
        "error": {
            "type": "overloaded_error",
            "message": "server is busy, try again later"
        }
    });
    match classify_sse_error_event(&overloaded) {
        ModelError::Stream {
            kind, retryable, ..
        } => {
            assert_eq!(kind, StreamErrorKind::Provider);
            assert!(retryable);
        }
        other => panic!("expected retryable Stream error, got {other:?}"),
    }
}

#[test]
fn plain_http_error_passthrough() {
    let h = HeaderMap::new();
    match classify_http_error(503, &h, "upstream down") {
        ModelError::Http { status, .. } => assert_eq!(status, 503),
        other => panic!("expected Http, got {other:?}"),
    }
}

#[test]
fn transient_overload_detected_for_busy_local_server() {
    assert!(is_transient_overload(
        r#"{"error":{"message":"no slot available"}}"#
    ));
    assert!(is_transient_overload("Server is busy, try again later"));
    assert!(is_transient_overload("the model is loading, please wait"));
}

#[test]
fn transient_overload_not_matched_for_plain_client_error() {
    // A genuine malformed-request 400 must NOT be retried.
    assert!(!is_transient_overload(
        r#"{"error":{"message":"invalid 'tools[0].function.parameters'"}}"#
    ));
    // Context overflow is handled separately (reactive shed), not retried.
    assert!(!is_transient_overload("context length exceeded"));
}

#[tokio::test]
async fn complete_fold_preserves_multiple_signed_thinking_blocks() {
    let stream = futures::stream::iter(vec![
        Ok(StreamEvent::ThinkingDelta("first ".into())),
        Ok(StreamEvent::ThinkingDelta("block".into())),
        Ok(StreamEvent::SignatureDelta("sig-1".into())),
        Ok(StreamEvent::ThinkingDelta("second block".into())),
        Ok(StreamEvent::SignatureDelta("sig-2".into())),
        Ok(StreamEvent::TextDelta("answer".into())),
        Ok(StreamEvent::Done {
            usage: Usage {
                input_tokens: 3,
                output_tokens: 4,
                ..Usage::default()
            },
            stop: Some(StopReason::EndTurn),
        }),
    ]);

    let response = complete_from_stream(Box::pin(stream)).await.unwrap();
    assert_eq!(response.usage.input_tokens, 3);
    assert_eq!(response.usage.output_tokens, 4);
    assert_eq!(response.message.parts.len(), 3);
    assert!(matches!(
        &response.message.parts[0],
        Part::Thinking { content, signature }
            if content.as_ref() == "first block" && signature == "sig-1"
    ));
    assert!(matches!(
        &response.message.parts[1],
        Part::Thinking { content, signature }
            if content.as_ref() == "second block" && signature == "sig-2"
    ));
    assert!(matches!(
        &response.message.parts[2],
        Part::Text { content } if content.as_ref() == "answer"
    ));
}

#[tokio::test]
async fn complete_fold_keeps_unsigned_thinking_delta() {
    let stream = futures::stream::iter(vec![
        Ok(StreamEvent::ThinkingDelta("reasoning".into())),
        Ok(StreamEvent::Done {
            usage: Usage::default(),
            stop: Some(StopReason::EndTurn),
        }),
    ]);

    let response = complete_from_stream(Box::pin(stream)).await.unwrap();
    assert!(matches!(
        &response.message.parts[..],
        [Part::Thinking { content, signature }]
            if content.as_ref() == "reasoning" && signature.is_empty()
    ));
}

#[tokio::test]
async fn complete_fold_preserves_tool_order_and_rejects_malformed_args() {
    let ordered = futures::stream::iter(vec![
        Ok(StreamEvent::ToolCallStart {
            id: "b".into(),
            name: "second".into(),
        }),
        Ok(StreamEvent::ToolCallArgsDelta {
            id: "b".into(),
            fragment: r#"{"n":2}"#.into(),
        }),
        Ok(StreamEvent::ToolCallStart {
            id: "a".into(),
            name: "first".into(),
        }),
        Ok(StreamEvent::ToolCallArgsDelta {
            id: "a".into(),
            fragment: r#"{"n":1}"#.into(),
        }),
        Ok(StreamEvent::Done {
            usage: Usage::default(),
            stop: Some(StopReason::ToolUse),
        }),
    ]);
    let response = complete_from_stream(Box::pin(ordered)).await.unwrap();
    assert!(matches!(
        &response.message.parts[..],
        [
            Part::ToolCall { id: id_b, name: name_b, .. },
            Part::ToolCall { id: id_a, name: name_a, .. },
        ] if id_b == "b" && name_b == "second" && id_a == "a" && name_a == "first"
    ));

    let malformed = futures::stream::iter(vec![
        Ok(StreamEvent::ToolCallStart {
            id: "bad".into(),
            name: "broken".into(),
        }),
        Ok(StreamEvent::ToolCallArgsDelta {
            id: "bad".into(),
            fragment: "{".into(),
        }),
        Ok(StreamEvent::Done {
            usage: Usage::default(),
            stop: Some(StopReason::ToolUse),
        }),
    ]);
    match complete_from_stream(Box::pin(malformed)).await {
        Err(ModelError::Stream { kind, message, .. }) => {
            assert_eq!(kind, StreamErrorKind::Malformed);
            assert!(message.contains("truncated/malformed arguments"));
        }
        other => panic!("expected malformed-args stream error, got {other:?}"),
    }
}
