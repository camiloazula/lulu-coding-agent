use super::{
    classify_http_error, classify_sse_error_event, complete_from_stream, is_context_overflow,
    is_out_of_memory, is_permanent_request_error, is_transient_overload, retry_wait,
    MAX_RETRY_AFTER_SECS,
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
    let mut headers = HeaderMap::new();
    headers.insert(reqwest::header::RETRY_AFTER, "30".parse().unwrap());
    match classify_http_error(429, &headers, "slow down") {
        ModelError::RateLimited { retry_after_secs } => assert_eq!(retry_after_secs, Some(30)),
        other => panic!("expected RateLimited, got {other:?}"),
    }
}

#[test]
fn retry_after_is_capped() {
    let mut headers = HeaderMap::new();
    headers.insert(reqwest::header::RETRY_AFTER, "86400".parse().unwrap());
    match classify_http_error(429, &headers, "slow down") {
        ModelError::RateLimited { retry_after_secs } => {
            assert_eq!(retry_after_secs, Some(MAX_RETRY_AFTER_SECS));
        }
        other => panic!("expected RateLimited, got {other:?}"),
    }
}

#[test]
fn auth_and_invalid_request_are_typed() {
    let headers = HeaderMap::new();
    match classify_http_error(
        401,
        &headers,
        r#"{"error":{"code":"invalid_api_key","message":"bad key"}}"#,
    ) {
        ModelError::Auth { status, .. } => assert_eq!(status, 401),
        other => panic!("expected Auth, got {other:?}"),
    }
    match classify_http_error(
        400,
        &headers,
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
            code,
        } => {
            assert_eq!(kind, StreamErrorKind::Provider);
            assert_eq!(message, "stream exploded");
            assert!(!retryable);
            assert_eq!(code, None);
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
        ModelError::ContextOverflow { .. }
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

    for code in ["incomplete_tool_call", "invalid_tool_call"] {
        let broken = serde_json::json!({
            "error": { "message": "Model output contains an unrecoverable tool call.", "code": code }
        });
        match classify_sse_error_event(&broken) {
            ModelError::Stream {
                kind,
                retryable,
                code: named,
                ..
            } => {
                assert_eq!(kind, StreamErrorKind::BrokenCall, "{code}");
                assert!(retryable, "{code}");
                assert_eq!(named.as_deref(), Some(code), "the server's own code");
            }
            other => panic!("{code}: expected a broken-call Stream error, got {other:?}"),
        }
    }
}

#[test]
fn plain_http_error_passthrough() {
    let headers = HeaderMap::new();
    match classify_http_error(503, &headers, "upstream down") {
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
    let capability = 64;
    let body = format!("data: ok\n\ndata: {}", "x".repeat(capability * 4));
    let base_url = crate::http::serve_sse_once(body).await;
    let response = reqwest::get(&base_url).await.expect("fixture answers");
    let mut data = std::pin::pin!(crate::http::sse_data_capped(response, capability, "test"));
    assert_eq!(data.next().await.expect("first event").unwrap(), "ok");
    match data.next().await.expect("the runaway line errors") {
        Err(ModelError::Stream {
            kind,
            message,
            retryable,
            ..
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
    let data = crate::http::sse_data_capped(response, capability, "test");
    let payloads: Vec<String> = data.map(|item| item.unwrap()).collect().await;
    assert_eq!(payloads, ["a", "b"]);
}

/// The transport's idle timeout is a safety net above the longest budget the
/// stream watchdog can allow by default, so a server that sends no bytes while
/// it reads a large prompt is cut by the watchdog (which says why) and not by
/// the transport after two minutes. #889.
#[test]
fn the_transport_idle_timeout_outlasts_every_default_watchdog_budget() {
    use std::time::Duration;
    let longest_budget = Duration::from_secs(model::DEFAULT_HARD_LIMIT_SECS);
    assert!(
        crate::http::STREAM_IDLE_TIMEOUT > Duration::from_mins(2),
        "the old two-minute cut pre-empted a first-output allowance"
    );
    assert!(
        crate::http::STREAM_IDLE_TIMEOUT > longest_budget,
        "{:?} must exceed the longest default silent wait {:?}",
        crate::http::STREAM_IDLE_TIMEOUT,
        longest_budget
    );
}

/// What the idle timeout governs, on both layers (the client's read timeout
/// and the SSE reader's): a byte-silent gap shorter than it is not a cut, a
/// longer one is a `Timeout` (a silence cut to the agent). The timeout is
/// injected so the test need not wait the production minutes.
#[tokio::test]
async fn a_byte_silent_gap_is_cut_only_past_the_idle_timeout() {
    use futures::StreamExt as _;
    use std::time::Duration;
    let body = "data: late\n\n";

    let idle = Duration::from_millis(600);
    let url = crate::http::serve_sse_after_silence(Duration::from_millis(250), body).await;
    let response = crate::http::build_client_with_idle(idle)
        .get(&url)
        .send()
        .await
        .expect("headers arrive");
    let data = crate::http::sse_data_with_idle(response, 1024, idle, "test");
    let payloads: Vec<String> = data.map(|item| item.expect("not cut")).collect().await;
    assert_eq!(payloads, ["late"], "a gap under the idle timeout is no cut");

    // Either layer's timeout is a `Timeout`: the SSE reader's (the client's is
    // longer), and the client's (the SSE reader's is longer, so the body read
    // fails first with reqwest's own timeout error).
    for (client_idle, sse_idle) in [
        (Duration::from_secs(10), Duration::from_millis(150)),
        (Duration::from_millis(150), Duration::from_secs(10)),
    ] {
        let url = crate::http::serve_sse_after_silence(Duration::from_secs(5), body).await;
        let response = crate::http::build_client_with_idle(client_idle)
            .get(&url)
            .send()
            .await
            .expect("headers arrive");
        let mut data = std::pin::pin!(crate::http::sse_data_with_idle(
            response, 1024, sse_idle, "test"
        ));
        match data.next().await.expect("the silence ends the stream") {
            Err(ModelError::Stream {
                kind, retryable, ..
            }) => {
                assert_eq!(
                    kind,
                    StreamErrorKind::Timeout,
                    "{client_idle:?}/{sse_idle:?}"
                );
                assert!(retryable);
            }
            other => panic!("expected a stream error, got {other:?}"),
        }
    }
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

/// oMLX's prefill memory guard (400), verbatim from oMLX 0.7.0's
/// `_prefill_memory_openai_error_body`. Its advice ends "…or reduce context
/// length", which the old bare-phrase rule read as an overflow.
const OMLX_PREFILL_GUARD_400: &str = r#"{"type":"error","error":{"message":"oMLX prefill memory guard rejected this prompt: Prefill would require ~19.47 GB peak (current 19.08 GB + KV+SDPA 402.89 MB) but dynamic ceiling is 19.24 GB. Close other apps to free RAM (static cap is 38.40 GB but only 2.30 GB is reclaimable right now), raise memory_guard_tier (safe → balanced → aggressive), or reduce context length. To continue, set Memory Guard to aggressive, raise the custom memory guard ceiling, free system memory, or compact/reduce context.","type":"invalid_request_error","param":null,"code":"prefill_memory_exceeded","omlx_code":"prefill_memory_exceeded"}}"#;

/// oMLX's "model does not fit" (507), as its `HTTPException` handler builds it.
const OMLX_MODEL_DOES_NOT_FIT_507: &str = r#"{"error":{"message":"Model 'Ornith-1.5-35B-A3B-MLX-4bit' (19.08GB) does not fit under the dynamic memory ceiling (17.29GB). Close other apps to free RAM (static cap is 38.40GB but only 16.58GB is reclaimable right now), raise memory_guard_tier (safe → balanced → aggressive), or use a smaller model.","type":"server_error","param":null,"code":null}}"#;

#[test]
fn a_memory_guard_rejection_is_out_of_memory_with_the_servers_words() {
    let headers = HeaderMap::new();
    match classify_http_error(400, &headers, OMLX_PREFILL_GUARD_400) {
        ModelError::ServerOutOfMemory { status, message } => {
            assert_eq!(status, 400);
            assert!(
                message.starts_with("oMLX prefill memory guard rejected this prompt"),
                "the cause is the server's message, not the JSON: {message}"
            );
        }
        other => panic!("expected ServerOutOfMemory, got {other:?}"),
    }
    match classify_http_error(507, &headers, OMLX_MODEL_DOES_NOT_FIT_507) {
        ModelError::ServerOutOfMemory { status, message } => {
            assert_eq!(status, 507);
            assert!(message.contains("does not fit under the dynamic memory ceiling"));
        }
        other => panic!("expected ServerOutOfMemory, got {other:?}"),
    }
    // Any 507 is out of memory, whatever its body says.
    assert!(is_out_of_memory(507, "Insufficient Storage"));
}

#[test]
fn a_memory_guard_rejection_inside_a_stream_is_out_of_memory() {
    let event: serde_json::Value =
        serde_json::from_str(OMLX_PREFILL_GUARD_400).expect("fixture is JSON");
    assert!(matches!(
        classify_sse_error_event(&event),
        ModelError::ServerOutOfMemory { status: 0, .. }
    ));
}

/// Each engine's real overflow wording still reads as an overflow.
#[test]
fn engine_overflow_bodies_stay_overflows() {
    let bodies = [
        // OpenAI.
        r#"{"error":{"message":"This model's maximum context length is 128000 tokens. However, your messages resulted in 130000 tokens. Please reduce the length of the messages.","type":"invalid_request_error","param":"messages","code":"context_length_exceeded"}}"#,
        // vLLM.
        r#"{"object":"error","message":"This model's maximum context length is 32768 tokens. However, you requested 33000 tokens (32000 in the messages, 1000 in the completion). Please reduce the length of the messages or completion.","type":"BadRequestError","param":null,"code":400}"#,
        // llama.cpp server.
        r#"{"error":{"code":400,"message":"the request exceeds the available context size, try increasing it","type":"exceed_context_size_error","n_prompt_tokens":5000,"n_ctx":4096}}"#,
        // LM Studio.
        r#"{"error":"Trying to keep the first 5000 tokens when context the overflows. However, the model is loaded with context length of only 4096 tokens, which is not enough. Try to load the model with a larger context length, or provide a shorter input"}"#,
        // vLLM's prompt-only check.
        r#"{"object":"error","message":"The prompt (total length 40000) is longer than the maximum model length of 32768.","type":"BadRequestError","param":null,"code":400}"#,
        // TGI.
        r#"{"error":"Input validation error: `inputs` tokens + `max_new_tokens` must be <= 4096. Given: 4000 `inputs` tokens and 200 `max_new_tokens`","error_type":"validation"}"#,
        // oMLX's own window check.
        r#"{"error":{"message":"Prompt too long: 40000 tokens exceeds max context window of 32768 tokens","type":"invalid_request_error","param":null,"code":null}}"#,
    ];
    let headers = HeaderMap::new();
    for body in bodies {
        assert!(
            matches!(
                classify_http_error(400, &headers, body),
                ModelError::ContextOverflow { .. }
            ),
            "not classified as an overflow: {body}"
        );
    }
}

/// Advice to reduce the context is not a statement that it overflowed.
#[test]
fn advice_about_the_context_is_not_an_overflow() {
    assert!(!is_context_overflow(
        r#"{"error":{"message":"Server busy. Try a smaller model or reduce context length."}}"#
    ));
    assert!(!is_context_overflow("consider lowering the context window"));
    // oMLX's guard has `exceed` in its code and `context length` in its
    // advice: judged field by field, it is no overflow even on its own.
    assert!(!is_context_overflow(OMLX_PREFILL_GUARD_400));
}

#[test]
fn a_long_server_message_is_cut_short() {
    let long = format!(
        r#"{{"error":{{"message":"out of memory: {}"}}}}"#,
        "x".repeat(5000)
    );
    match classify_http_error(500, &HeaderMap::new(), &long) {
        ModelError::ServerOutOfMemory { message, .. } => {
            assert!(
                message.chars().count() <= 601,
                "{} chars",
                message.chars().count()
            );
            assert!(message.ends_with('…'));
        }
        other => panic!("expected ServerOutOfMemory, got {other:?}"),
    }
}

/// A server out of memory is sent once: resending the same prompt moments
/// later meets the same memory. oMLX's log showed each 507 three times.
#[tokio::test]
async fn out_of_memory_is_not_retried() {
    for (status, body) in [
        (507, OMLX_MODEL_DOES_NOT_FIT_507),
        (400, OMLX_PREFILL_GUARD_400),
    ] {
        let (base_url, hits) = crate::http::serve_status_counting(status, body).await;
        let client = reqwest::Client::new();
        let result = crate::http::send_with_retry(|| client.get(&base_url).send()).await;
        assert!(
            matches!(result, Err(ModelError::ServerOutOfMemory { .. })),
            "{status}: {result:?}"
        );
        assert_eq!(
            hits.load(std::sync::atomic::Ordering::SeqCst),
            1,
            "{status} must be sent once"
        );
    }
}

/// An error's cause is the server's words, not its JSON envelope.
#[test]
fn an_errors_cause_is_the_servers_message() {
    let headers = HeaderMap::new();
    match classify_http_error(
        400,
        &headers,
        r#"{"error":{"type":"invalid_request_error","message":"tools[0] is not valid"}}"#,
    ) {
        ModelError::InvalidRequest { body, .. } => assert_eq!(body, "tools[0] is not valid"),
        other => panic!("expected InvalidRequest, got {other:?}"),
    }
    match classify_http_error(502, &headers, r#"{"detail":"upstream unavailable"}"#) {
        ModelError::Http { body, .. } => assert_eq!(body, "upstream unavailable"),
        other => panic!("expected Http, got {other:?}"),
    }
    match classify_http_error(503, &headers, "  plain text down  ") {
        ModelError::Http { body, .. } => assert_eq!(body, "plain text down"),
        other => panic!("expected Http, got {other:?}"),
    }
}

/// A prompt-only input check (TGI's wording) reads as an overflow, and an
/// overflow carries the window its wording names.
#[test]
fn an_input_check_is_an_overflow_and_an_overflow_names_its_window() {
    let fixture = |path: &str| {
        std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/engines")
                .join(path),
        )
        .expect("read a fixture")
    };
    let headers = HeaderMap::new();
    assert!(matches!(
        classify_http_error(
            422,
            &headers,
            &fixture("generic/tgi-error-overflow-input.json")
        ),
        ModelError::ContextOverflow { .. }
    ));
    assert!(matches!(
        classify_http_error(400, &headers, &fixture("vllm/error-overflow.json")),
        ModelError::ContextOverflow {
            window: Some(32_768)
        }
    ));
}
