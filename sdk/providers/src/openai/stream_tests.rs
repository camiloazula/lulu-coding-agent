//! #38: a chunk or field the reader does not know is skipped, never silently,
//! and never at the cost of the pieces around it; the stop reason reaches the
//! call span as sent and as mapped.

use futures::StreamExt;
use model::{CompletionRequest, Message, Model, Part, StopReason, StreamEvent};

use super::OpenAIProvider;
use crate::test_log::Captured;

fn request() -> CompletionRequest {
    CompletionRequest {
        messages: vec![Message::user("hi")],
        tools: Vec::new(),
        thinking: None,
        max_tokens: None,
        tool_choice: model::ToolChoice::Auto,
    }
}

#[tokio::test]
async fn unknown_pieces_are_logged_and_the_rest_still_decodes() {
    let (captured, _guard) = Captured::install();
    let body = concat!(
        ": keep-alive\n\n",
        "data: {\"choices\":[{\"index\":0,\"delta\":{\"role\":\"assistant\",\"content\":\"Reading:\",\"refusal\":null}}]}\n\n",
        "data: {oops\n\n",
        "data: {\"choices\":[]}\n\n",
        "data: {\"choices\":[{\"index\":0,\"delta\":{\"reasoning\":\"hidden\"}}]}\n\n",
        "data: {\"choices\":[{\"index\":0,\"delta\":{\"reasoning\":\"more\"}}]}\n\n",
        "data: {\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"c1\",\"type\":\"function\",\"function\":{\"name\":\"read\",\"arguments\":\"{\\\"path\\\":\\\"a\\\"}\"}}]}}]}\n\n",
        "data: {\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"tool_calls\"}]}\n\n",
        "data: {\"choices\":[],\"usage\":{\"prompt_tokens\":5,\"completion_tokens\":7}}\n\n",
        "data: [DONE]\n\n",
    );
    let base_url = crate::http::serve_sse_once(body).await;
    let model = OpenAIProvider::with_base_url(base_url, "k").model("m");
    let response = model.complete(request()).await.expect("the stream decodes");

    assert_eq!(response.message.text_content(), "Reading:");
    assert!(response.message.parts.iter().any(|part| matches!(
        part,
        Part::ToolCall { id, name, args } if id == "c1" && name == "read" && args["path"] == "a"
    )));
    assert_eq!(response.stop_reason, StopReason::ToolUse);
    assert_eq!(response.usage.output_tokens, 7);

    assert_eq!(captured.skip_count("unparseable").as_deref(), Some("1"));
    assert_eq!(
        captured.skip_count("chunk:no_choices").as_deref(),
        Some("1"),
        "the usage-only chunk is not a skip, the empty one is"
    );
    assert_eq!(
        captured.skip_count("delta:reasoning").as_deref(),
        Some("2"),
        "the count is per response and per kind"
    );
    let warnings = captured.warnings();
    assert!(
        warnings
            .iter()
            .all(|fields| fields.get("provider").map(String::as_str) == Some("openai")),
        "{warnings:?}"
    );
    assert_eq!(
        warnings.len(),
        4,
        "comments, [DONE], null fields and used pieces are not skips: {warnings:?}"
    );
}

#[tokio::test]
async fn the_stop_reason_is_recorded_raw_and_mapped_on_the_call_span() {
    let (captured, _guard) = Captured::install();
    let body = concat!(
        "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"hm\"}}]}\n\n",
        "data: {\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"content_filter\"}]}\n\n",
        "data: [DONE]\n\n",
    );
    let base_url = crate::http::serve_sse_once(body).await;
    let model =
        crate::InstrumentedModel::new(OpenAIProvider::with_base_url(base_url, "k").model("m"));
    let events: Vec<StreamEvent> = model
        .stream(request())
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

    let spans = captured.spans("gen_ai.call");
    assert_eq!(spans.len(), 1, "{spans:?}");
    assert_eq!(
        spans[0]
            .get("gen_ai.response.finish_reasons")
            .map(String::as_str),
        Some("content_filter"),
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
            .any(|fields| fields.get("stop_reason.raw").map(String::as_str)
                == Some("content_filter")),
        "an unrecognised stop reason is logged with its raw value: {warnings:?}"
    );
}

#[tokio::test]
async fn a_recognised_stop_reason_raises_no_warning() {
    let (captured, _guard) = Captured::install();
    let body = concat!(
        "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"done\"},\"finish_reason\":null}]}\n\n",
        "data: {\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n",
        "data: [DONE]\n\n",
    );
    let base_url = crate::http::serve_sse_once(body).await;
    let model =
        crate::InstrumentedModel::new(OpenAIProvider::with_base_url(base_url, "k").model("m"));
    let response = model.complete(request()).await.expect("decodes");
    assert_eq!(response.stop_reason, StopReason::EndTurn);
    assert!(captured.warnings().is_empty(), "{:?}", captured.warnings());
    let spans = captured.spans("gen_ai.call");
    assert_eq!(
        spans[0]
            .get("gen_ai.response.finish_reasons")
            .map(String::as_str),
        Some("stop")
    );
    assert_eq!(
        spans[0]
            .get("gen_ai.response.stop_reason")
            .map(String::as_str),
        Some("end_turn")
    );
}

/// oMLX's memory guard aborting a request mid-prefill, recorded as it
/// streams on this path (HTTP 200, then the error inside the stream): the
/// run sees a server out of memory, so it learns a limit
/// (`ROADMAP.md`, PR 3), never a plain stream end.
#[tokio::test]
async fn an_omlx_abort_mid_prefill_is_out_of_memory() {
    let body = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/engines/omlx/error-oom-stream-openai.sse"),
    )
    .expect("the recorded stream");
    let base_url = crate::http::serve_sse_once(body).await;
    let model = OpenAIProvider::with_base_url(base_url, "k").model("m");
    let events: Vec<_> = model.stream(request()).collect().await;
    assert!(
        events
            .iter()
            .any(|event| matches!(event, Err(model::ModelError::ServerOutOfMemory { .. }))),
        "{events:?}"
    );
}
