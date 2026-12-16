//! #38: a piece of the stream the reader does not know is skipped, never
//! silently, and never at the cost of the pieces around it; the stop reason
//! reaches the call span as sent and as mapped.

use futures::StreamExt;
use model::{CompletionRequest, Message, Model, Part, StopReason, StreamEvent};

use super::AnthropicProvider;
use crate::test_log::Captured;

fn request() -> CompletionRequest {
    CompletionRequest {
        messages: vec![Message::user("hi")],
        tools: Vec::new(),
        reasoning: None,
        max_tokens: None,
        tool_choice: model::ToolChoice::Auto,
    }
}

async fn stream_events(model: &dyn Model) -> Vec<StreamEvent> {
    model
        .stream(request())
        .map(|event| event.expect("stream event"))
        .collect()
        .await
}

#[tokio::test]
async fn unknown_pieces_are_logged_and_the_rest_still_decodes() {
    let (captured, _guard) = Captured::install();
    let body = concat!(
        "event: ping\ndata: {\"type\":\"ping\"}\n\n",
        "data: {\"type\":\"message_start\",\"message\":{\"usage\":{\"input_tokens\":3}}}\n\n",
        "data: {\"type\":\"mystery\"}\n\n",
        "data: {not json\n\n",
        "data: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"text\",\"text\":\"\"}}\n\n",
        "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"Reading:\"}}\n\n",
        "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"citations_delta\",\"citation\":{}}}\n\n",
        "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"citations_delta\",\"citation\":{}}}\n\n",
        "data: {\"type\":\"content_block_stop\",\"index\":0}\n\n",
        "data: {\"type\":\"content_block_start\",\"index\":1,\"content_block\":{\"type\":\"tool_use\",\"id\":\"t1\",\"name\":\"read\",\"input\":{}}}\n\n",
        "data: {\"type\":\"content_block_delta\",\"index\":1,\"delta\":{\"type\":\"input_json_delta\",\"partial_json\":\"{\\\"path\\\":\\\"a\\\"}\"}}\n\n",
        "data: {\"type\":\"content_block_stop\",\"index\":1}\n\n",
        "data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"tool_use\"},\"usage\":{\"output_tokens\":9}}\n\n",
        "data: {\"type\":\"message_stop\"}\n\n",
    );
    let base_url = crate::http::serve_sse_once(body).await;
    let model = AnthropicProvider::with_base_url(base_url, "k").model("m");
    let events = stream_events(&model).await;

    let mut accumulator = crate::http::StreamAccumulator::default();
    for event in events {
        accumulator.push(event);
    }
    let response = accumulator.response().expect("the stream decodes");
    assert_eq!(response.message.text_content(), "Reading:");
    assert!(response.message.parts.iter().any(|part| matches!(
        part,
        Part::ToolCall { id, name, args } if id == "t1" && name == "read" && args["path"] == "a"
    )));
    assert_eq!(response.stop_reason, StopReason::ToolUse);

    assert_eq!(captured.skip_count("event:mystery").as_deref(), Some("1"));
    assert_eq!(captured.skip_count("unparseable").as_deref(), Some("1"));
    assert_eq!(
        captured.skip_count("delta:citations_delta").as_deref(),
        Some("2"),
        "the count is per response and per kind"
    );
    let warnings = captured.warnings();
    assert!(
        warnings
            .iter()
            .all(|fields| fields.get("provider").map(String::as_str) == Some("anthropic")),
        "{warnings:?}"
    );
    assert_eq!(
        warnings.len(),
        4,
        "ping, message_stop and the used pieces are not skips: {warnings:?}"
    );
}

#[tokio::test]
async fn the_stop_reason_is_recorded_raw_and_mapped_on_the_call_span() {
    let (captured, _guard) = Captured::install();
    let body = concat!(
        "data: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"text\",\"text\":\"\"}}\n\n",
        "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"hm\"}}\n\n",
        "data: {\"type\":\"content_block_stop\",\"index\":0}\n\n",
        "data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"pause_turn\"},\"usage\":{\"output_tokens\":1}}\n\n",
    );
    let base_url = crate::http::serve_sse_once(body).await;
    let model =
        crate::InstrumentedModel::new(AnthropicProvider::with_base_url(base_url, "k").model("m"));
    let events = stream_events(&model).await;
    assert!(matches!(
        events.last(),
        Some(StreamEvent::Done {
            stop: Some(StopReason::EndTurn),
            ..
        })
    ));

    let spans = captured.spans("gen_ai.call");
    assert_eq!(spans.len(), 1, "{spans:?}");
    assert_eq!(
        spans[0]
            .get("gen_ai.response.finish_reasons")
            .map(String::as_str),
        Some("pause_turn"),
        "the raw value the server sent: {spans:?}"
    );
    assert_eq!(
        spans[0]
            .get("gen_ai.response.stop_reason")
            .map(String::as_str),
        Some("end_turn"),
        "the mapped value next to it: {spans:?}"
    );
    let warnings = captured.warnings();
    assert!(
        warnings
            .iter()
            .any(|fields| fields.get("stop_reason.raw").map(String::as_str) == Some("pause_turn")),
        "an unrecognised stop reason is logged with its raw value: {warnings:?}"
    );
}

#[tokio::test]
async fn content_carried_in_a_block_start_is_kept() {
    let body = concat!(
        "data: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"text\",\"text\":\"Let me read:\"}}\n\n",
        "data: {\"type\":\"content_block_stop\",\"index\":0}\n\n",
        "data: {\"type\":\"content_block_start\",\"index\":1,\"content_block\":{\"type\":\"tool_use\",\"id\":\"t1\",\"name\":\"read\",\"input\":{\"path\":\"a\"}}}\n\n",
        "data: {\"type\":\"content_block_stop\",\"index\":1}\n\n",
        "data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"tool_use\"},\"usage\":{\"output_tokens\":4}}\n\n",
    );
    let base_url = crate::http::serve_sse_once(body).await;
    let model = AnthropicProvider::with_base_url(base_url, "k").model("m");
    let response = model.complete(request()).await.expect("decodes");
    assert_eq!(response.message.text_content(), "Let me read:");
    assert!(response.message.parts.iter().any(|part| matches!(
        part,
        Part::ToolCall { args, .. } if args["path"] == "a"
    )));
}

/// oMLX's answer to a tool call the model wrote and it could not parse,
/// recorded live: the call's text is kept back and only an error with
/// `incomplete_tool_call` arrives. The run reads it as a broken call, never
/// as a turn-ending provider error.
#[tokio::test]
async fn an_omlx_broken_tool_call_is_a_broken_call_stream() {
    let body = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/engines/omlx/error-broken-call-stream-anthropic.sse"),
    )
    .expect("the recorded stream");
    let base_url = crate::http::serve_sse_once(body).await;
    let model = AnthropicProvider::with_base_url(base_url, "k").model("m");
    let events: Vec<_> = model.stream(request()).collect().await;
    assert!(
        events.iter().any(|event| matches!(
            event,
            Err(model::ModelError::Stream {
                kind: model::StreamErrorKind::BrokenCall,
                ..
            })
        )),
        "{events:?}"
    );
}

/// oMLX's memory guard aborting a request mid-prefill, recorded as it
/// streams on this path (HTTP 200, then the error inside the stream): the
/// run sees a server out of memory, so it learns a limit, never a plain stream end.
#[tokio::test]
async fn an_omlx_abort_mid_prefill_is_out_of_memory() {
    let body = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/engines/omlx/error-oom-stream-anthropic.sse"),
    )
    .expect("the recorded stream");
    let base_url = crate::http::serve_sse_once(body).await;
    let model = AnthropicProvider::with_base_url(base_url, "k").model("m");
    let events: Vec<_> = model.stream(request()).collect().await;
    assert!(
        events
            .iter()
            .any(|event| matches!(event, Err(model::ModelError::ServerOutOfMemory { .. }))),
        "{events:?}"
    );
}

fn sse(value: &serde_json::Value) -> String {
    format!("data: {value}\n\n")
}

fn tool_start(index: u32, id: &str, name: &str) -> String {
    sse(
        &serde_json::json!({"type": "content_block_start", "index": index,
        "content_block": {"type": "tool_use", "id": id, "name": name, "input": {}}}),
    )
}

fn tool_args(index: u32, fragment: &str) -> String {
    sse(
        &serde_json::json!({"type": "content_block_delta", "index": index,
        "delta": {"type": "input_json_delta", "partial_json": fragment}}),
    )
}

fn block_stop(index: u32) -> String {
    sse(&serde_json::json!({"type": "content_block_stop", "index": index}))
}

fn stop_with(reason: &str) -> String {
    sse(&serde_json::json!({"type": "message_delta",
        "delta": {"stop_reason": reason}, "usage": {"output_tokens": 9}}))
}

async fn events_of(body: String) -> Vec<Result<StreamEvent, model::ModelError>> {
    let base_url = crate::http::serve_sse_once(body).await;
    let model = AnthropicProvider::with_base_url(base_url, "k").model("m");
    model.stream(request()).collect().await
}

fn args_of(events: &[Result<StreamEvent, model::ModelError>], id: &str) -> String {
    events
        .iter()
        .filter_map(|event| match event {
            Ok(StreamEvent::ToolCallArgsDelta { id: of, fragment }) if of == id => {
                Some(fragment.as_str())
            }
            _ => None,
        })
        .collect()
}

/// #889: a reply cut at `max_tokens` inside a third call keeps the two whole
/// calls and the partial arguments, and ends in `MaxTokens`, not `Truncated`.
#[tokio::test]
async fn a_max_tokens_cut_inside_a_call_keeps_the_whole_calls_and_ends_in_max_tokens() {
    let body = [
        tool_start(0, "t1", "read"),
        tool_args(0, "{\"path\":\"a\"}"),
        block_stop(0),
        tool_start(1, "t2", "bash"),
        tool_args(1, "{\"command\":\"ls\"}"),
        block_stop(1),
        tool_start(2, "t3", "bash"),
        tool_args(2, "{\"command\":\"grep -E \\\"(a|b"),
        stop_with("max_tokens"),
        sse(&serde_json::json!({"type": "message_stop"})),
    ]
    .concat();
    let events = events_of(body).await;
    assert!(events.iter().all(Result::is_ok), "{events:?}");
    assert_eq!(args_of(&events, "t1"), "{\"path\":\"a\"}");
    assert_eq!(args_of(&events, "t2"), "{\"command\":\"ls\"}");
    assert_eq!(args_of(&events, "t3"), "{\"command\":\"grep -E \\\"(a|b");
    assert!(
        !events
            .iter()
            .any(|event| matches!(event, Ok(StreamEvent::ToolCallEnd { id }) if id == "t3")),
        "a cut call is never ended"
    );
    assert!(matches!(
        events.last(),
        Some(Ok(StreamEvent::Done {
            stop: Some(StopReason::MaxTokens),
            ..
        }))
    ));
}

/// #889: an end inside a call with no stop reason is a dropped connection.
#[tokio::test]
async fn an_end_inside_a_call_with_no_stop_reason_is_still_truncated() {
    let body = [
        tool_start(0, "t1", "bash"),
        tool_args(0, "{\"command\":\"l"),
    ]
    .concat();
    let events = events_of(body).await;
    assert!(
        matches!(
            events.last(),
            Some(Err(model::ModelError::Stream {
                kind: model::StreamErrorKind::Truncated,
                ..
            }))
        ),
        "{events:?}"
    );
}

/// #889: pings and empty deltas are not output.
#[tokio::test]
async fn pings_and_empty_deltas_are_not_output() {
    let body = [
        ": keep-alive\n\n".to_string(),
        "event: ping\ndata: {\"type\":\"ping\"}\n\n".to_string(),
        sse(
            &serde_json::json!({"type": "content_block_start", "index": 0,
            "content_block": {"type": "text", "text": ""}}),
        ),
        sse(
            &serde_json::json!({"type": "content_block_delta", "index": 0,
            "delta": {"type": "text_delta", "text": ""}}),
        ),
        sse(
            &serde_json::json!({"type": "content_block_delta", "index": 0,
            "delta": {"type": "thinking_delta", "thinking": ""}}),
        ),
        "event: ping\ndata: {\"type\":\"ping\"}\n\n".to_string(),
        sse(
            &serde_json::json!({"type": "content_block_delta", "index": 0,
            "delta": {"type": "text_delta", "text": "hi"}}),
        ),
        block_stop(0),
        stop_with("end_turn"),
    ]
    .concat();
    let events = events_of(body).await;
    let output: Vec<_> = events
        .iter()
        .filter_map(|event| event.as_ref().ok())
        .filter(|event| event.is_output())
        .collect();
    assert!(
        matches!(output.as_slice(), [StreamEvent::TextDelta(text)] if text == "hi"),
        "only the one real delta counts: {output:?}"
    );
}
