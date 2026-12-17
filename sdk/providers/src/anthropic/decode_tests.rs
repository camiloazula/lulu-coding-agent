//! What `decode` makes of a recorded Anthropic stream: every event, in order,
//! and where an error falls among them.

use futures::StreamExt;
use model::{CompletionRequest, Message, Model};
use serde_json::json;

use super::AnthropicProvider;

fn sse(value: &serde_json::Value) -> String {
    format!("data: {value}\n\n")
}

/// Each event the stream of `body` decodes to, one a line (`Ok(..)` or
/// `Err(..)`, as `Debug` shows them).
async fn decoded(body: String) -> String {
    let base_url = crate::http::serve_sse_once(body).await;
    let model = AnthropicProvider::with_base_url(base_url, "k").model("m");
    let request = CompletionRequest {
        messages: vec![Message::user("hi")],
        tools: Vec::new(),
        reasoning: None,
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

fn block_start(index: u32, block: &serde_json::Value) -> String {
    sse(&json!({"type": "content_block_start", "index": index, "content_block": block}))
}

fn block_delta(index: u32, delta: &serde_json::Value) -> String {
    sse(&json!({"type": "content_block_delta", "index": index, "delta": delta}))
}

fn block_stop(index: u32) -> String {
    sse(&json!({"type": "content_block_stop", "index": index}))
}

fn tool_start(index: u32, id: &str) -> String {
    block_start(
        index,
        &json!({"type": "tool_use", "id": id, "name": "read", "input": {}}),
    )
}

fn tool_args(index: u32, fragment: &str) -> String {
    block_delta(
        index,
        &json!({"type": "input_json_delta", "partial_json": fragment}),
    )
}

fn message_delta(reason: &str) -> String {
    sse(
        &json!({"type": "message_delta", "delta": {"stop_reason": reason},
        "usage": {"output_tokens": 20}}),
    )
}

/// Usage, thinking with its signature, text, a line that is not JSON and two
/// tool calls whose arguments interleave.
#[tokio::test]
async fn a_whole_reply_decodes_to_its_events_in_order() {
    let body = [
        sse(&json!({"type": "message_start", "message": {"usage":
            {"input_tokens": 10, "cache_read_input_tokens": 2}}})),
        block_start(0, &json!({"type": "thinking", "thinking": ""})),
        block_delta(0, &json!({"type": "thinking_delta", "thinking": "plan"})),
        block_delta(0, &json!({"type": "signature_delta", "signature": "sig"})),
        block_stop(0),
        block_start(1, &json!({"type": "text", "text": ""})),
        block_delta(1, &json!({"type": "text_delta", "text": "Hello"})),
        "data: {not json\n\n".to_string(),
        block_delta(1, &json!({"type": "text_delta", "text": " world"})),
        block_stop(1),
        tool_start(2, "t1"),
        tool_start(3, "t2"),
        tool_args(2, "{\"path\":"),
        tool_args(3, "{\"path\":"),
        tool_args(2, "\"a\"}"),
        tool_args(3, "\"b\"}"),
        block_stop(3),
        block_stop(2),
        message_delta("tool_use"),
        sse(&json!({"type": "message_stop"})),
    ]
    .concat();
    assert_eq!(
        decoded(body).await,
        "Ok(UsageUpdate { input: 12, output: 0 })\n\
        Ok(ThinkingDelta(\"plan\"))\n\
        Ok(SignatureDelta(\"sig\"))\n\
        Ok(TextDelta(\"Hello\"))\n\
        Ok(TextDelta(\" world\"))\n\
        Ok(ToolCallStart { id: \"t1\", name: \"read\" })\n\
        Ok(ToolCallStart { id: \"t2\", name: \"read\" })\n\
        Ok(ToolCallArgsDelta { id: \"t1\", fragment: \"{\\\"path\\\":\" })\n\
        Ok(ToolCallArgsDelta { id: \"t2\", fragment: \"{\\\"path\\\":\" })\n\
        Ok(ToolCallArgsDelta { id: \"t1\", fragment: \"\\\"a\\\"}\" })\n\
        Ok(ToolCallArgsDelta { id: \"t2\", fragment: \"\\\"b\\\"}\" })\n\
        Ok(ToolCallEnd { id: \"t2\" })\n\
        Ok(ToolCallEnd { id: \"t1\" })\n\
        Ok(UsageUpdate { input: 12, output: 20 })\n\
        Ok(Done { usage: Usage { input_tokens: 12, output_tokens: 20, cache_read_tokens: 2, \
        cache_creation_tokens: 0 }, stop: Some(ToolUse) })"
    );
}

/// Each stop reason the stream can end with, as `Done` carries it.
#[tokio::test]
async fn each_stop_reason_ends_the_stream_with_its_mapping() {
    let mut ends = Vec::new();
    for reason in [
        "end_turn",
        "stop_sequence",
        "max_tokens",
        "model_context_window_exceeded",
        "tool_use",
        "pause_turn",
    ] {
        let body = [
            block_start(0, &json!({"type": "text", "text": "a"})),
            block_stop(0),
            message_delta(reason),
        ]
        .concat();
        ends.push(format!("{reason}: {}", decoded(body).await));
    }
    assert_eq!(
        ends.join("\n"),
        "end_turn: Ok(TextDelta(\"a\"))\n\
        Ok(UsageUpdate { input: 0, output: 20 })\n\
        Ok(Done { usage: Usage { input_tokens: 0, output_tokens: 20, cache_read_tokens: 0, \
        cache_creation_tokens: 0 }, stop: Some(EndTurn) })\n\
        stop_sequence: Ok(TextDelta(\"a\"))\n\
        Ok(UsageUpdate { input: 0, output: 20 })\n\
        Ok(Done { usage: Usage { input_tokens: 0, output_tokens: 20, cache_read_tokens: 0, \
        cache_creation_tokens: 0 }, stop: Some(EndTurn) })\n\
        max_tokens: Ok(TextDelta(\"a\"))\n\
        Ok(UsageUpdate { input: 0, output: 20 })\n\
        Ok(Done { usage: Usage { input_tokens: 0, output_tokens: 20, cache_read_tokens: 0, \
        cache_creation_tokens: 0 }, stop: Some(MaxTokens) })\n\
        model_context_window_exceeded: Ok(TextDelta(\"a\"))\n\
        Ok(UsageUpdate { input: 0, output: 20 })\n\
        Ok(Done { usage: Usage { input_tokens: 0, output_tokens: 20, cache_read_tokens: 0, \
        cache_creation_tokens: 0 }, stop: Some(MaxTokens) })\n\
        tool_use: Ok(TextDelta(\"a\"))\n\
        Ok(UsageUpdate { input: 0, output: 20 })\n\
        Ok(Done { usage: Usage { input_tokens: 0, output_tokens: 20, cache_read_tokens: 0, \
        cache_creation_tokens: 0 }, stop: Some(ToolUse) })\n\
        pause_turn: Ok(TextDelta(\"a\"))\n\
        Ok(UsageUpdate { input: 0, output: 20 })\n\
        Ok(Done { usage: Usage { input_tokens: 0, output_tokens: 20, cache_read_tokens: 0, \
        cache_creation_tokens: 0 }, stop: Some(EndTurn) })"
    );
}

/// An `error` event after events were sent: they come first, then the error,
/// and nothing after it.
#[tokio::test]
async fn an_error_after_events_comes_after_them() {
    let body = [
        block_start(0, &json!({"type": "text", "text": ""})),
        block_delta(0, &json!({"type": "text_delta", "text": "Partly"})),
        tool_start(1, "t1"),
        tool_args(1, "{\"pa"),
        sse(&json!({"type": "error", "error":
            {"type": "overloaded_error", "message": "Overloaded"}})),
        block_delta(0, &json!({"type": "text_delta", "text": " never"})),
    ]
    .concat();
    assert_eq!(
        decoded(body).await,
        "Ok(TextDelta(\"Partly\"))\n\
        Ok(ToolCallStart { id: \"t1\", name: \"read\" })\n\
        Ok(ToolCallArgsDelta { id: \"t1\", fragment: \"{\\\"pa\" })\n\
        Err(Stream { kind: Provider, message: \"Overloaded\", retryable: true, code: None })"
    );
}
