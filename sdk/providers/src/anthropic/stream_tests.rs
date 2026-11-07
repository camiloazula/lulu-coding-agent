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

    let mut acc = crate::http::StreamAccumulator::default();
    for event in events {
        acc.push(event);
    }
    let response = acc.response().expect("the stream decodes");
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
/// `incomplete_tool_call` arrives. The run reads it as a stream that broke
/// during a tool call, which it sends again once, never as a turn-ending
/// provider error.
#[tokio::test]
async fn an_omlx_broken_tool_call_is_a_truncated_stream() {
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
                kind: model::StreamErrorKind::Truncated,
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
