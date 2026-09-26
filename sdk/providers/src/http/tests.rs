use super::{
    classify_http_error, classify_sse_error_event, complete_from_stream, is_context_overflow,
    is_permanent_request_error, is_transient_overload, retry_wait, MAX_RETRY_AFTER_SECS,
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

/// The body a local OpenAI-compatible server returns when its chat-template
/// layer throws an unhandled nlohmann/json error: a permanent request-shape
/// rejection dressed as a 500. Retrying it three times bought nothing but dead
/// air for the user.
const JSON_EXCEPTION_500: &str = r#"{"type":"https://tools.ietf.org/html/rfc9110#section-15.6.1","title":"msg","status":500,"detail":"[json.exception.type_error.302] type must be string, but is array"}"#;

#[test]
fn json_exception_500_is_permanent_not_retried() {
    assert!(is_permanent_request_error(500, JSON_EXCEPTION_500));
    // It must not masquerade as either of the two retry-worthy conditions.
    assert!(!is_transient_overload(JSON_EXCEPTION_500));
    assert!(!is_context_overflow(JSON_EXCEPTION_500));
}

#[test]
fn genuine_server_fault_5xx_stays_retryable() {
    // A 5xx with no request-shape signature is still a candidate for retry —
    // the permanence check must not swallow real transient server faults.
    for body in ["", "internal server error", "<html>502 Bad Gateway</html>"] {
        assert!(!is_permanent_request_error(502, body), "{body:?}");
    }
}

#[test]
fn auth_and_invalid_request_are_permanent_at_any_status() {
    assert!(is_permanent_request_error(401, ""));
    assert!(is_permanent_request_error(400, "bad tools schema"));
    // Anthropic/OpenAI style bodies carrying the kind on a non-4xx status.
    assert!(is_permanent_request_error(
        500,
        r#"{"error":{"type":"invalid_request_error","message":"unsupported field"}}"#
    ));
    assert!(is_permanent_request_error(
        503,
        r#"{"error":{"code":"invalid_api_key","message":"nope"}}"#
    ));
}

#[test]
fn loading_model_outranks_permanence_so_it_still_retries() {
    // Some local servers report "still loading" as a 400 with an
    // invalid_request_error kind. That IS worth retrying, so the transient
    // check must be consulted before the permanence check.
    let body = r#"{"error":{"type":"invalid_request_error","message":"model is loading"}}"#;
    assert!(is_transient_overload(body));
}

/// `Retry-After` is a 429 mechanism. Honoring it on any retryable status meant a
/// 5xx (or a proxy in front of one) advertising `Retry-After: 60` slept the 60s
/// clamp on every attempt — two minutes of dead air where backoff takes 1.5s.
#[test]
fn retry_after_is_honored_for_429_only() {
    let mut with_header = HeaderMap::new();
    with_header.insert(reqwest::header::RETRY_AFTER, "60".parse().unwrap());

    assert_eq!(
        retry_wait(429, &with_header, 1),
        std::time::Duration::from_mins(1),
        "a rate limit's stated window is authoritative"
    );
    for status in [500, 502, 503] {
        assert_eq!(
            retry_wait(status, &with_header, 1),
            std::time::Duration::from_millis(500),
            "status {status} must fall back to backoff, not the header"
        );
    }
}

#[test]
fn retry_wait_backs_off_exponentially_without_a_header() {
    let none = HeaderMap::new();
    assert_eq!(
        retry_wait(429, &none, 1),
        std::time::Duration::from_millis(500)
    );
    assert_eq!(retry_wait(500, &none, 2), std::time::Duration::from_secs(1));
    assert_eq!(retry_wait(500, &none, 3), std::time::Duration::from_secs(2));
}

/// A TIMEOUT must be attempted exactly ONCE. The request reached a server that
/// then went quiet for the whole read timeout; re-sending pays that same wait
/// again. Retrying to `MAX_ATTEMPTS` turned one stalled endpoint into three full
/// timeouts of silence before the user saw anything.
#[tokio::test]
async fn a_read_timeout_is_attempted_once_and_not_retried() {
    let base_url = crate::http::serve_accept_then_stall().await;
    // A short client timeout keeps the test fast; the policy under test is the
    // retry decision, not the production timeout's length.
    let client = reqwest::Client::builder()
        .read_timeout(std::time::Duration::from_millis(150))
        .build()
        .expect("build short-timeout client");

    let attempts = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counter = attempts.clone();
    let result = crate::http::send_with_retry(|| {
        counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        client.get(&base_url).send()
    })
    .await;

    assert!(result.is_err(), "a stalled server must surface an error");
    assert_eq!(
        attempts.load(std::sync::atomic::Ordering::SeqCst),
        1,
        "a timeout must not be retried"
    );
}

/// An SSE line that never ends is cut off at the buffer cap with a
/// non-retryable error, instead of growing the buffer for as long as the
/// server keeps sending. Lines under the cap still decode normally.
#[tokio::test]
async fn an_unterminated_sse_line_over_the_cap_fails_the_stream() {
    use futures::StreamExt as _;
    assert_eq!(crate::http::SSE_MAX_LINE_BYTES, 16 * 1024 * 1024);
    let cap = 64;
    let body = format!("data: ok\n\ndata: {}", "x".repeat(cap * 4));
    let base_url = crate::http::serve_sse_once(body).await;
    let response = reqwest::get(&base_url).await.expect("fixture answers");
    let mut data = std::pin::pin!(crate::http::sse_data_capped(response, cap, "test"));
    assert_eq!(data.next().await.expect("first event").unwrap(), "ok");
    match data.next().await.expect("the runaway line errors") {
        Err(ModelError::Stream {
            kind,
            message,
            retryable,
        }) => {
            assert_eq!(kind, StreamErrorKind::Transport);
            assert!(message.contains("exceeds 64 bytes"), "{message}");
            assert!(!retryable);
        }
        other => panic!("expected a stream error, got {other:?}"),
    }

    // The same body under a generous cap decodes both payloads.
    let body = "data: a\n\ndata: b\n\n";
    let base_url = crate::http::serve_sse_once(body).await;
    let response = reqwest::get(&base_url).await.expect("fixture answers");
    let data = crate::http::sse_data_capped(response, cap, "test");
    let payloads: Vec<String> = data.map(|item| item.unwrap()).collect().await;
    assert_eq!(payloads, ["a", "b"]);
}

/// A CONNECT failure is still retried: nothing was sent, and a local server may
/// simply not be up yet. This is the case the timeout change must not break.
#[tokio::test]
async fn a_connect_failure_is_retried_to_the_attempt_cap() {
    let base_url = crate::http::unbound_addr().await;
    let client = reqwest::Client::new();

    let attempts = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counter = attempts.clone();
    let result = crate::http::send_with_retry(|| {
        counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        client.get(&base_url).send()
    })
    .await;

    assert!(result.is_err(), "nothing is listening, so this must fail");
    assert_eq!(
        attempts.load(std::sync::atomic::Ordering::SeqCst),
        3,
        "connect failures retry to MAX_ATTEMPTS"
    );
}
