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
        reasoning: None,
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
        "data: {\"choices\":[{\"index\":0,\"delta\":{\"thoughts\":\"hidden\"}}]}\n\n",
        "data: {\"choices\":[{\"index\":0,\"delta\":{\"thoughts\":\"more\"}}]}\n\n",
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
        captured.skip_count("delta:thoughts").as_deref(),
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

/// oMLX's answer to a tool call the model wrote and it could not parse,
/// recorded live: the call's text is kept back and only an error with
/// `incomplete_tool_call` arrives. The run reads it as a broken call, never
/// as a turn-ending provider error.
#[tokio::test]
async fn an_omlx_broken_tool_call_is_a_broken_call_stream() {
    let body = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/engines/omlx/error-broken-call-stream-openai.sse"),
    )
    .expect("the recorded stream");
    let base_url = crate::http::serve_sse_once(body).await;
    let model = OpenAIProvider::with_base_url(base_url, "k").model("m");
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

/// What oMLX does with a tool-call tag the model only quotes in its answer,
/// recorded live (2026-12-05): the tags leave the text, a whole call to the
/// quoted name arrives between two pieces of the answer, the answer runs to
/// its end, and then the error comes, with no finish reason and no usage.
/// The decoder keeps the order: the text, the call, more text, and the
/// broken-call error with the server's own code last.
#[tokio::test]
async fn an_omlx_quoted_call_arrives_between_the_text_and_ends_in_a_broken_call() {
    let body = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/engines/omlx/error-quoted-call-stream-openai.sse"),
    )
    .expect("the recorded stream");
    let base_url = crate::http::serve_sse_once(body).await;
    let model = OpenAIProvider::with_base_url(base_url, "k").model("m");
    let events: Vec<_> = model.stream(request()).collect().await;

    let at = |wanted: &dyn Fn(&Result<StreamEvent, model::ModelError>) -> bool| {
        events.iter().position(wanted)
    };
    let call =
        at(&|event| matches!(event, Ok(StreamEvent::ToolCallStart { name, .. }) if name == "NAME"))
            .expect("the call to NAME");
    let is_text = |event: &Result<StreamEvent, model::ModelError>| {
        matches!(event, Ok(StreamEvent::TextDelta(_)))
    };
    assert!(
        events[..call].iter().any(is_text),
        "the answer began before the call"
    );
    assert!(
        events[call..].iter().any(is_text),
        "and went on after it: the call came in the middle of the text"
    );
    let arguments: String = events
        .iter()
        .filter_map(|event| match event {
            Ok(StreamEvent::ToolCallArgsDelta { fragment, .. }) => Some(fragment.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&arguments).expect("whole arguments"),
        serde_json::json!({"KEY": "VALUE"})
    );
    assert!(
        !events
            .iter()
            .any(|event| matches!(event, Ok(StreamEvent::Done { .. }))),
        "no closing frame"
    );
    match events.last() {
        Some(Err(model::ModelError::Stream {
            kind: model::StreamErrorKind::BrokenCall,
            code,
            ..
        })) => assert_eq!(code.as_deref(), Some("invalid_tool_call")),
        other => panic!("the stream ends in the broken-call error, not {other:?}"),
    }
    let text: String = events
        .iter()
        .filter_map(|event| match event {
            Ok(StreamEvent::TextDelta(text)) => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert!(
        !text.contains("<function"),
        "the server took the quoted tags out of the text: {text}"
    );
}

/// A server's error that ends a stream does not take with it the end of the
/// text the inline-thinking splitter was holding (the start of a tag): the run
/// may keep the reply as its answer, and its last characters are part of it.
#[tokio::test]
async fn an_error_in_the_stream_lets_go_of_the_text_the_thinking_splitter_held() {
    let body = concat!(
        "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"Write a <\"}}]}\n\n",
        "data: {\"error\": {\"message\": \"Model output contains an unrecoverable tool call.\", \"code\": \"invalid_tool_call\"}}\n\n",
        "data: [DONE]\n\n",
    );
    let base_url = crate::http::serve_sse_once(body).await;
    let model = OpenAIProvider::with_base_url(base_url, "k").model("m");
    let mut request = request();
    request.reasoning = Some(model::Reasoning::Effort("low".into()));
    let events: Vec<_> = model.stream(request).collect().await;

    let text: String = events
        .iter()
        .filter_map(|event| match event {
            Ok(StreamEvent::TextDelta(text)) => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(text, "Write a <", "the held `<` is text");
    assert!(
        matches!(
            events.last(),
            Some(Err(model::ModelError::Stream {
                kind: model::StreamErrorKind::BrokenCall,
                ..
            }))
        ),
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

/// A one-token reply followed by `usage_chunk`, decoded to its response.
async fn complete_with_usage(usage_chunk: &str) -> model::CompletionResponse {
    let body = format!(
        "data: {{\"choices\":[{{\"index\":0,\"delta\":{{\"content\":\"hi\"}}}}]}}\n\n\
         data: {{\"choices\":[{{\"index\":0,\"delta\":{{}},\"finish_reason\":\"stop\"}}]}}\n\n\
         data: {usage_chunk}\n\n\
         data: [DONE]\n\n"
    );
    let base_url = crate::http::serve_sse_once(body).await;
    let model = OpenAIProvider::with_base_url(base_url, "k").model("m");
    model.complete(request()).await.expect("the stream decodes")
}

/// oMLX's end-of-stream usage chunk (recorded 2026-10-03 on a repeated
/// 3,024-token request): `prompt_tokens` counts the whole prompt and
/// `prompt_tokens_details.cached_tokens` is the part it did not evaluate again.
#[tokio::test]
async fn the_servers_cached_prompt_count_is_read_from_the_usage_chunk() {
    let response = complete_with_usage(
        "{\"choices\":[],\"usage\":{\"prompt_tokens\":3024,\"completion_tokens\":8,\"total_tokens\":3032,\"prompt_tokens_details\":{\"cached_tokens\":3018},\"time_to_first_token\":0.11}}",
    )
    .await;
    assert_eq!(response.usage.input_tokens, 3024, "the total is unchanged");
    assert_eq!(response.usage.cache_read_tokens, 3018);
    assert_eq!(response.usage.output_tokens, 8);
}

#[tokio::test]
async fn a_server_that_reports_no_cached_count_reads_as_none_cached() {
    let response = complete_with_usage(
        "{\"choices\":[],\"usage\":{\"prompt_tokens\":40,\"completion_tokens\":3}}",
    )
    .await;
    assert_eq!(response.usage.cache_read_tokens, 0);
    let response = complete_with_usage(
        "{\"choices\":[],\"usage\":{\"prompt_tokens\":40,\"completion_tokens\":3,\"prompt_tokens_details\":null}}",
    )
    .await;
    assert_eq!(response.usage.cache_read_tokens, 0);
}

/// The cached part is part of the prompt: a count above it is a server's
/// mistake and never makes the cache larger than the request.
#[tokio::test]
async fn a_cached_count_above_the_prompt_is_clamped_to_it() {
    let response = complete_with_usage(
        "{\"choices\":[],\"usage\":{\"prompt_tokens\":40,\"completion_tokens\":3,\"prompt_tokens_details\":{\"cached_tokens\":99}}}",
    )
    .await;
    assert_eq!(response.usage.cache_read_tokens, 40);
}

/// Some local servers attach a cumulative usage object to every content chunk
/// (see the decoder); the last one is the request's, cached count included.
#[tokio::test]
async fn the_last_of_several_cumulative_usage_objects_is_the_requests() {
    let body = concat!(
        "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"a\"}}],\"usage\":{\"prompt_tokens\":50,\"completion_tokens\":1,\"prompt_tokens_details\":{\"cached_tokens\":10}}}\n\n",
        "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"b\"},\"finish_reason\":\"stop\"}],\"usage\":{\"prompt_tokens\":50,\"completion_tokens\":2,\"prompt_tokens_details\":{\"cached_tokens\":48}}}\n\n",
        "data: [DONE]\n\n",
    );
    let base_url = crate::http::serve_sse_once(body).await;
    let model = OpenAIProvider::with_base_url(base_url, "k").model("m");
    let response = model.complete(request()).await.expect("the stream decodes");
    assert_eq!(response.message.text_content(), "ab");
    assert_eq!(response.usage.cache_read_tokens, 48);
    assert_eq!(response.usage.output_tokens, 2);
}

/// llama.cpp reports the reused part of the prompt in the last chunk, beside
/// `usage`: b11960 sends both `prompt_tokens_details.cached_tokens` and
/// `timings.cache_n` (the live recording, 2,480 of 2,481 cached), and
/// `prompt_tokens` counts the whole prompt.
#[tokio::test]
async fn llama_cpps_cache_count_is_read_from_its_last_chunk() {
    let response = llama_cpp_stream("chat-stream-cached.sse").await;
    assert_eq!(response.message.text_content(), "84");
    assert_eq!(response.usage.input_tokens, 2481, "the whole prompt");
    assert_eq!(response.usage.cache_read_tokens, 2480);
    assert_eq!(response.usage.output_tokens, 11);
}

/// A build that sends no `prompt_tokens_details` is read from `timings.cache_n`
/// alone (a stream built from the server docs, not recorded).
#[tokio::test]
async fn llama_cpps_cache_count_is_read_from_its_timings() {
    let response = llama_cpp_stream("chat-stream-timings-only.sse").await;
    assert_eq!(response.message.text_content(), "Hello");
    assert_eq!(response.usage.input_tokens, 3024, "the whole prompt");
    assert_eq!(response.usage.cache_read_tokens, 3018);
    assert_eq!(response.usage.output_tokens, 2);
}

async fn llama_cpp_stream(fixture: &str) -> model::CompletionResponse {
    let body = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/engines/llamacpp")
            .join(fixture),
    )
    .expect("the fixture stream");
    let base_url = crate::http::serve_sse_once(body).await;
    let model = OpenAIProvider::with_base_url(base_url, "k").model("m");
    model.complete(request()).await.expect("the stream decodes")
}

/// A build that sends both counts is read for the larger, and neither can make
/// the cache larger than the prompt.
#[tokio::test]
async fn the_standard_and_llama_cpps_cache_counts_are_combined_and_clamped() {
    let response = complete_with_usage(
        "{\"choices\":[],\"usage\":{\"prompt_tokens\":50,\"completion_tokens\":1,\"prompt_tokens_details\":{\"cached_tokens\":10}},\"timings\":{\"cache_n\":40}}",
    )
    .await;
    assert_eq!(response.usage.cache_read_tokens, 40);
    let response = complete_with_usage(
        "{\"choices\":[],\"usage\":{\"prompt_tokens\":50,\"completion_tokens\":1},\"timings\":{\"cache_n\":99}}",
    )
    .await;
    assert_eq!(response.usage.cache_read_tokens, 50);
    let response = complete_with_usage(
        "{\"choices\":[],\"usage\":{\"prompt_tokens\":50,\"completion_tokens\":1},\"timings\":{\"prompt_n\":50}}",
    )
    .await;
    assert_eq!(
        response.usage.cache_read_tokens, 0,
        "no cache_n, none cached"
    );
}

/// The stream of a reply whose deltas are `deltas` (each the inside of a
/// `delta` object), collected, with the warnings the decoder logged.
async fn stream_of(deltas: &[&str]) -> (Vec<StreamEvent>, Captured, impl Drop) {
    let (captured, guard) = Captured::install();
    let chunks = deltas
        .iter()
        .map(|delta| format!("data: {{\"choices\":[{{\"index\":0,\"delta\":{{{delta}}}}}]}}\n\n"))
        .collect::<Vec<_>>()
        .concat();
    let body = format!(
        "{chunks}data: {{\"choices\":[{{\"index\":0,\"delta\":{{}},\"finish_reason\":\"stop\"}}]}}\n\n\
         data: [DONE]\n\n"
    );
    let base_url = crate::http::serve_sse_once(body).await;
    let model = OpenAIProvider::with_base_url(base_url, "k").model("m");
    let events = model
        .stream(request())
        .map(|event| event.expect("stream event"))
        .collect()
        .await;
    (events, captured, guard)
}

fn thinking_of(events: &[StreamEvent]) -> String {
    events
        .iter()
        .filter_map(|event| match event {
            StreamEvent::ThinkingDelta(text) => Some(text.as_str()),
            _ => None,
        })
        .collect()
}

/// #358: vLLM (0.31.0 observed), Ollama and LM Studio stream their thinking in
/// `delta.reasoning`, not `delta.reasoning_content`.
#[tokio::test]
async fn thinking_in_delta_reasoning_is_read_not_skipped() {
    let (events, captured, _guard) = stream_of(&[
        r#""role":"assistant","content":"""#,
        r#""reasoning":"Let me ""#,
        r#""reasoning":"think.""#,
        r#""content":"391""#,
    ])
    .await;

    assert_eq!(thinking_of(&events), "Let me think.");
    assert!(events
        .iter()
        .any(|event| matches!(event, StreamEvent::TextDelta(text) if text == "391")));
    assert!(
        captured.warnings().is_empty(),
        "no skip warning: {:?}",
        captured.warnings()
    );
}

#[tokio::test]
async fn thinking_in_delta_reasoning_content_is_still_read() {
    let (events, captured, _guard) = stream_of(&[
        r#""reasoning_content":"Let me ""#,
        r#""reasoning_content":"think.""#,
        r#""content":"391""#,
    ])
    .await;

    assert_eq!(thinking_of(&events), "Let me think.");
    assert!(captured.warnings().is_empty(), "{:?}", captured.warnings());
}

/// A server that sends the old and the new name with the same text (a
/// deprecated alias) must not show its thinking twice.
#[tokio::test]
async fn a_delta_carrying_both_reasoning_names_is_read_once() {
    let (events, captured, _guard) = stream_of(&[
        r#""reasoning":"Let me think.","reasoning_content":"Let me think.""#,
        r#""content":"391""#,
    ])
    .await;

    assert_eq!(thinking_of(&events), "Let me think.");
    assert!(captured.warnings().is_empty(), "{:?}", captured.warnings());
}

/// When one delta carries both names the first of `REASONING_FIELDS`
/// (`reasoning_content`) is the one read, whatever order the server wrote them.
#[tokio::test]
async fn a_delta_carrying_both_names_reads_reasoning_content() {
    let (events, _captured, _guard) = stream_of(&[
        r#""reasoning":"new","reasoning_content":"old""#,
        r#""reasoning_content":"old","reasoning":"new""#,
    ])
    .await;

    assert_eq!(thinking_of(&events), "oldold");
}

/// Each chunk is judged on its own, so a server may use one name in one chunk
/// and the other in the next.
#[tokio::test]
async fn the_two_reasoning_names_may_alternate_between_chunks() {
    let (events, captured, _guard) = stream_of(&[
        r#""reasoning_content":"a""#,
        r#""reasoning":"b""#,
        r#""reasoning_content":"c""#,
    ])
    .await;

    assert_eq!(thinking_of(&events), "abc");
    assert!(captured.warnings().is_empty(), "{:?}", captured.warnings());
}

/// An empty reasoning field (a server opening its stream with one) is not
/// thinking and not a skip, and does not hide the other name's text.
#[tokio::test]
async fn an_empty_reasoning_field_yields_nothing_and_does_not_mask_the_other() {
    let (events, captured, _guard) = stream_of(&[
        r#""reasoning_content":"","reasoning":"idea""#,
        r#""reasoning":"""#,
    ])
    .await;

    assert_eq!(thinking_of(&events), "idea");
    assert!(captured.warnings().is_empty(), "{:?}", captured.warnings());
}

/// `mlx_lm.server`'s stream, recorded live (#226): a cold prompt makes it send a
/// `: keepalive done/total` comment line for each prefill step, and the usage
/// arrives last as a `chat.completion` object with no choices, a whole-prompt
/// count and its `cached_tokens`.
#[tokio::test]
async fn mlx_lms_prefill_keepalives_are_skipped_and_its_usage_is_read() {
    let (captured, _guard) = Captured::install();
    let body = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/engines/mlx-lm/chat-stream-cold.sse"),
    )
    .expect("the fixture stream");
    assert!(body.contains(": keepalive 23415/23415"), "a live stream");
    let base_url = crate::http::serve_sse_once(body).await;
    let model = OpenAIProvider::with_base_url(base_url, "k").model("m");
    let response = model.complete(request()).await.expect("the stream decodes");
    assert_eq!(response.usage.input_tokens, 23_415, "the whole prompt");
    assert_eq!(response.usage.cache_read_tokens, 0, "a cold prompt");
    assert_eq!(response.usage.output_tokens, 2);
    assert!(
        captured.warnings().is_empty(),
        "a comment line is not an unknown piece: {:?}",
        captured.warnings()
    );
}

/// `mlx_lm.server` given `stream_options: {}` (recorded live, #226) ends the
/// stream after its last chunk, with no usage chunk and no `[DONE]`. lulu always
/// sends `include_usage: true`, so it does not ask for this, but a stream that
/// ends that way still decodes to its text, and the missing usage is no count.
#[tokio::test]
async fn a_stream_that_ends_with_no_usage_and_no_done_still_decodes() {
    let body = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/engines/mlx-lm/chat-stream-options-empty.sse"),
    )
    .expect("the fixture stream");
    assert!(!body.contains("[DONE]") && !body.contains("\"usage\""));
    let base_url = crate::http::serve_sse_once(body).await;
    let model = OpenAIProvider::with_base_url(base_url, "k").model("m");
    let response = model.complete(request()).await.expect("the stream decodes");
    assert_eq!(
        response.message.text_content(),
        "Hi! How can I help you today"
    );
    assert_eq!(response.usage.input_tokens, 0, "no usage was sent");
}

/// One `tool_calls` chunk of a chat-completions stream.
fn call_chunk(index: u32, id: &str, name: &str, arguments: &str) -> String {
    let delta = serde_json::json!({"choices": [{"index": 0, "delta": {"tool_calls": [{
        "index": index,
        "id": id,
        "type": "function",
        "function": {"name": name, "arguments": arguments},
    }]}}]});
    format!("data: {delta}\n\n")
}

/// A chunk that only continues the arguments of call `index`.
fn args_chunk(index: u32, arguments: &str) -> String {
    let delta = serde_json::json!({"choices": [{"index": 0, "delta": {"tool_calls": [{
        "index": index,
        "function": {"arguments": arguments},
    }]}}]});
    format!("data: {delta}\n\n")
}

fn finish_chunk(reason: &str) -> String {
    format!(
        "data: {{\"choices\":[{{\"index\":0,\"delta\":{{}},\"finish_reason\":\"{reason}\"}}]}}\n\n"
    )
}

async fn events_of(body: String) -> Vec<Result<StreamEvent, model::ModelError>> {
    let base_url = crate::http::serve_sse_once(body).await;
    let model = OpenAIProvider::with_base_url(base_url, "k").model("m");
    model.stream(request()).collect().await
}

fn arguments_of(events: &[Result<StreamEvent, model::ModelError>], id: &str) -> String {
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

/// #889: a reply the server cut at its length limit after two whole calls
/// keeps both, and `Done` says `MaxTokens`. It is not a dropped connection.
#[tokio::test]
async fn a_length_cut_after_whole_calls_keeps_them_and_ends_in_max_tokens() {
    let body = [
        call_chunk(0, "c1", "read", "{\"path\":\"a\"}"),
        call_chunk(1, "c2", "bash", "{\"command\":\"ls\"}"),
        finish_chunk("length"),
        "data: [DONE]\n\n".to_string(),
    ]
    .concat();
    let events = events_of(body).await;
    assert!(events.iter().all(Result::is_ok), "{events:?}");
    assert_eq!(arguments_of(&events, "c1"), "{\"path\":\"a\"}");
    assert_eq!(arguments_of(&events, "c2"), "{\"command\":\"ls\"}");
    assert!(
        matches!(
            events.last(),
            Some(Ok(StreamEvent::Done {
                stop: Some(StopReason::MaxTokens),
                ..
            }))
        ),
        "{events:?}"
    );
}

/// #889: a third call the server was still writing when it cut the reply
/// arrives as far as it got, and the stream still ends in `MaxTokens`.
#[tokio::test]
async fn a_length_cut_inside_a_call_delivers_the_partial_arguments() {
    let body = [
        call_chunk(0, "c1", "read", "{\"path\":\"a\"}"),
        call_chunk(1, "c2", "bash", "{\"command\":\"ls\"}"),
        call_chunk(2, "c3", "bash", "{\"command\":\"grep -E \\\""),
        args_chunk(2, "(a|b"),
        finish_chunk("length"),
    ]
    .concat();
    let events = events_of(body).await;
    assert!(events.iter().all(Result::is_ok), "{events:?}");
    assert_eq!(
        arguments_of(&events, "c3"),
        "{\"command\":\"grep -E \\\"(a|b"
    );
    assert!(
        !events
            .iter()
            .any(|event| matches!(event, Ok(StreamEvent::ToolCallEnd { id }) if id == "c3")),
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

/// #889: an end of stream that gave no reason, in the middle of a call, is a
/// dropped connection and stays `Truncated`.
#[tokio::test]
async fn an_end_inside_a_call_with_no_finish_reason_is_still_truncated() {
    let body = [call_chunk(0, "c1", "bash", "{\"command\":\"ls")].concat();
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

/// #889: what a server sends while it works and has nothing to show (comment
/// lines, empty deltas) is not output, so the watchdog's clock is not reset
/// by it. Judged by what the events say, never by who sent them.
#[tokio::test]
async fn keepalives_and_empty_deltas_are_not_output() {
    let body = concat!(
        ": keep-alive\n\n",
        "data: {\"choices\":[{\"index\":0,\"delta\":{}}]}\n\n",
        ": keep-alive\n\n",
        "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"\"}}]}\n\n",
        "data: {\"choices\":[{\"index\":0,\"delta\":{\"reasoning_content\":\"\"}}]}\n\n",
        "data: {\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[]}}]}\n\n",
        "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"hi\"}}]}\n\n",
        "data: {\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n",
    )
    .to_string();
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
