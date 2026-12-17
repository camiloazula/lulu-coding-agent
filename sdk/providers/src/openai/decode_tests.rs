//! What `decode` makes of a recorded OpenAI-compatible stream: every event,
//! in order, and where an error falls among them.

use futures::StreamExt;
use model::{CompletionRequest, Message, Model};
use serde_json::json;

use super::OpenAIProvider;

fn sse(value: &serde_json::Value) -> String {
    format!("data: {value}\n\n")
}

/// Each event the stream of `body` decodes to, one a line (`Ok(..)` or
/// `Err(..)`, as `Debug` shows them); `thinking` asks for reasoning, which
/// turns on the split of thinking tags in the text.
async fn decoded(body: String, thinking: bool) -> String {
    let base_url = crate::http::serve_sse_once(body).await;
    let model = OpenAIProvider::with_base_url(base_url, "k").model("m");
    let request = CompletionRequest {
        messages: vec![Message::user("hi")],
        tools: Vec::new(),
        reasoning: thinking.then(|| model::Reasoning::Effort("low".into())),
        max_tokens: None,
        tool_choice: model::ToolChoice::Auto,
    };
    let events: Vec<_> = model.stream(request).collect().await;
    events
        .iter()
        .map(|event| format!("{event:?}"))
        .collect::<Vec<_>>()
        .join("\n")
}

fn delta(delta: &serde_json::Value) -> String {
    sse(&json!({"choices": [{"index": 0, "delta": delta}]}))
}

fn call(index: u32, id: &str, arguments: &str) -> String {
    delta(
        &json!({"tool_calls": [{"index": index, "id": id, "type": "function",
        "function": {"name": "read", "arguments": arguments}}]}),
    )
}

fn arguments(index: u32, arguments: &str) -> String {
    delta(&json!({"tool_calls": [{"index": index, "function": {"arguments": arguments}}]}))
}

fn finish(reason: &str) -> String {
    sse(&json!({"choices": [{"index": 0, "delta": {}, "finish_reason": reason}]}))
}

fn usage() -> String {
    sse(
        &json!({"choices": [], "usage": {"prompt_tokens": 10, "completion_tokens": 20,
        "prompt_tokens_details": {"cached_tokens": 4}}}),
    )
}

/// Thinking, text, a line that is not JSON, two tool calls whose arguments
/// interleave, the finish reason and the usage.
#[tokio::test]
async fn a_whole_reply_decodes_to_its_events_in_order() {
    let body = [
        delta(&json!({"role": "assistant", "reasoning_content": "plan"})),
        delta(&json!({"content": "Hello"})),
        "data: {not json\n\n".to_string(),
        delta(&json!({"content": " world"})),
        call(0, "c1", "{\"path\":"),
        call(1, "c2", "{\"path\":"),
        arguments(0, "\"a\"}"),
        arguments(1, "\"b\"}"),
        finish("tool_calls"),
        usage(),
        "data: [DONE]\n\n".to_string(),
    ]
    .concat();
    assert_eq!(
        decoded(body, false).await,
        "Ok(ThinkingDelta(\"plan\"))\n\
        Ok(TextDelta(\"Hello\"))\n\
        Ok(TextDelta(\" world\"))\n\
        Ok(ToolCallStart { id: \"c1\", name: \"read\" })\n\
        Ok(ToolCallArgsDelta { id: \"c1\", fragment: \"{\\\"path\\\":\" })\n\
        Ok(ToolCallStart { id: \"c2\", name: \"read\" })\n\
        Ok(ToolCallArgsDelta { id: \"c2\", fragment: \"{\\\"path\\\":\" })\n\
        Ok(ToolCallArgsDelta { id: \"c1\", fragment: \"\\\"a\\\"}\" })\n\
        Ok(ToolCallArgsDelta { id: \"c2\", fragment: \"\\\"b\\\"}\" })\n\
        Ok(ToolCallEnd { id: \"c1\" })\n\
        Ok(ToolCallEnd { id: \"c2\" })\n\
        Ok(UsageUpdate { input: 10, output: 20 })\n\
        Ok(Done { usage: Usage { input_tokens: 10, output_tokens: 20, cache_read_tokens: 4, \
        cache_creation_tokens: 0 }, stop: Some(ToolUse) })"
    );
}

/// With reasoning asked for, thinking written in the text's tags is split
/// from the text.
#[tokio::test]
async fn thinking_in_the_text_is_split_from_it() {
    let body = [
        delta(&json!({"content": "<think>pl"})),
        delta(&json!({"content": "an</think>Hel"})),
        delta(&json!({"content": "lo"})),
        finish("stop"),
        usage(),
    ]
    .concat();
    assert_eq!(
        decoded(body, true).await,
        "Ok(ThinkingDelta(\"pl\"))\n\
        Ok(ThinkingDelta(\"an\"))\n\
        Ok(TextDelta(\"Hel\"))\n\
        Ok(TextDelta(\"lo\"))\n\
        Ok(UsageUpdate { input: 10, output: 20 })\n\
        Ok(Done { usage: Usage { input_tokens: 10, output_tokens: 20, cache_read_tokens: 4, \
        cache_creation_tokens: 0 }, stop: Some(EndTurn) })"
    );
}

/// One chunk that ends a thought, says a word and begins another thought
/// decodes in that order.
#[tokio::test]
async fn one_chunk_of_thinking_text_and_thinking_decodes_in_that_order() {
    let body = [
        delta(&json!({"content": "<think>"})),
        delta(&json!({"content": "a</think>b<think>c"})),
        delta(&json!({"content": "</think>d"})),
        finish("stop"),
    ]
    .concat();
    assert_eq!(
        decoded(body, true).await,
        "Ok(ThinkingDelta(\"a\"))\n\
        Ok(TextDelta(\"b\"))\n\
        Ok(ThinkingDelta(\"c\"))\n\
        Ok(TextDelta(\"d\"))\n\
        Ok(Done { usage: Usage { input_tokens: 0, output_tokens: 0, cache_read_tokens: 0, \
        cache_creation_tokens: 0 }, stop: Some(EndTurn) })"
    );
}

/// Each finish reason the stream can end with, as `Done` carries it.
#[tokio::test]
async fn each_finish_reason_ends_the_stream_with_its_mapping() {
    let mut ends = Vec::new();
    for reason in ["stop", "length", "tool_calls", "content_filter"] {
        let body = [delta(&json!({"content": "a"})), finish(reason)].concat();
        ends.push(format!("{reason}: {}", decoded(body, false).await));
    }
    assert_eq!(
        ends.join("\n"),
        "stop: Ok(TextDelta(\"a\"))\n\
        Ok(Done { usage: Usage { input_tokens: 0, output_tokens: 0, cache_read_tokens: 0, \
        cache_creation_tokens: 0 }, stop: Some(EndTurn) })\n\
        length: Ok(TextDelta(\"a\"))\n\
        Ok(Done { usage: Usage { input_tokens: 0, output_tokens: 0, cache_read_tokens: 0, \
        cache_creation_tokens: 0 }, stop: Some(MaxTokens) })\n\
        tool_calls: Ok(TextDelta(\"a\"))\n\
        Ok(Done { usage: Usage { input_tokens: 0, output_tokens: 0, cache_read_tokens: 0, \
        cache_creation_tokens: 0 }, stop: Some(ToolUse) })\n\
        content_filter: Ok(TextDelta(\"a\"))\n\
        Ok(Done { usage: Usage { input_tokens: 0, output_tokens: 0, cache_read_tokens: 0, \
        cache_creation_tokens: 0 }, stop: Some(EndTurn) })"
    );
}

/// An `error` after events were sent: they come first, then the error, and
/// nothing after it.
#[tokio::test]
async fn an_error_after_events_comes_after_them() {
    let body = [
        delta(&json!({"content": "Partly"})),
        call(0, "c1", "{\"pa"),
        sse(&json!({"error": {"message": "Overloaded", "code": "overloaded"}})),
        delta(&json!({"content": " never"})),
    ]
    .concat();
    assert_eq!(
        decoded(body, false).await,
        "Ok(TextDelta(\"Partly\"))\n\
        Ok(ToolCallStart { id: \"c1\", name: \"read\" })\n\
        Ok(ToolCallArgsDelta { id: \"c1\", fragment: \"{\\\"pa\" })\n\
        Err(Stream { kind: Provider, message: \"Overloaded\", retryable: true, code: None })"
    );
}
