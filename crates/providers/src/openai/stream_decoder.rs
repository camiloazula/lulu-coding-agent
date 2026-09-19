use std::collections::BTreeMap;

use futures::StreamExt;
use model::{ModelError, StopReason, StreamErrorKind, StreamEvent, Usage};
use serde_json::Value;
use tracing::debug;

use super::{buffer_tool_call_delta, chunk_usage, TcState, ThinkingSplit};

/// Decode OpenAI-compatible SSE payloads into the provider-neutral stream
/// contract. Request construction and transport/retry policy stay with the
/// model adapter; this type owns only protocol state.
pub(super) fn decode(
    response: reqwest::Response,
    thinking_active: bool,
) -> impl futures::Stream<Item = Result<StreamEvent, ModelError>> {
    async_stream::try_stream! {
        let mut tool_calls: BTreeMap<u64, TcState> = BTreeMap::new();
        let mut tool_calls_terminated = false;
        let mut finish_reason: Option<StopReason> = None;
        let mut final_usage = Usage::default();
        let mut thinking_split = thinking_active.then(ThinkingSplit::new);

        let data = crate::http::sse_data(response);
        let mut data = std::pin::pin!(data);
        while let Some(payload) = data.next().await {
            let payload = payload?;
            if payload == "[DONE]" {
                continue;
            }

            let value: Value = match serde_json::from_str(&payload) {
                Ok(value) => value,
                Err(error) => {
                    debug!("openai sse parse error: {error}");
                    continue;
                }
            };
            if value.get("error").is_some() {
                Err(crate::http::classify_sse_error_event(&value))?;
            }

            let choice = value["choices"].get(0);
            if let Some(reason) = choice
                .and_then(|choice| choice.get("finish_reason"))
                .and_then(Value::as_str)
            {
                finish_reason = Some(match reason {
                    "length" => StopReason::MaxTokens,
                    "tool_calls" => StopReason::ToolUse,
                    _ => StopReason::EndTurn,
                });
            }

            // A chunk may carry usage AND content at the same time, so record
            // usage and keep going. OpenAI's own end-of-stream usage chunk sends
            // `choices: []`, so falling through costs nothing there — it exits
            // at the `choice` check below. But some local servers attach a
            // cumulative, NON-NULL usage object to EVERY content chunk, and
            // `continue`-ing here consumed the entire answer as end-of-stream
            // metadata: `Done` fired with zero text, lulu closed the connection,
            // and the server logged a cancelled decode. Counts are cumulative,
            // so the last one seen is the final one.
            if let Some(usage) = chunk_usage(&value) {
                let input = crate::http::u64_to_u32(
                    usage
                        .get("prompt_tokens")
                        .and_then(Value::as_u64)
                        .unwrap_or(0),
                );
                let output = crate::http::u64_to_u32(
                    usage
                        .get("completion_tokens")
                        .and_then(Value::as_u64)
                        .unwrap_or(0),
                );
                final_usage = Usage {
                    input_tokens: input,
                    output_tokens: output,
                    ..Usage::default()
                };
                yield StreamEvent::UsageUpdate { input, output };
            }

            let Some(choice) = choice else { continue };
            let delta = &choice["delta"];
            if delta.is_null() {
                continue;
            }

            if let Some(text) = delta.get("content").and_then(Value::as_str) {
                if !text.is_empty() {
                    if let Some(splitter) = &mut thinking_split {
                        let (text, thinking) = splitter.push(text);
                        if !text.is_empty() {
                            yield StreamEvent::TextDelta(text);
                        }
                        if !thinking.is_empty() {
                            yield StreamEvent::ThinkingDelta(thinking);
                        }
                    } else {
                        yield StreamEvent::TextDelta(text.to_string());
                    }
                }
            }

            if let Some(thinking) = delta.get("reasoning_content").and_then(Value::as_str) {
                if !thinking.is_empty() {
                    yield StreamEvent::ThinkingDelta(thinking.to_string());
                }
            }

            if let Some(deltas) = delta.get("tool_calls").and_then(Value::as_array) {
                for tool_call in deltas {
                    let index = tool_call.get("index").and_then(Value::as_u64).unwrap_or(0);
                    let id = tool_call
                        .get("id")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    let name = tool_call["function"]
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    let arguments = tool_call["function"]
                        .get("arguments")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    let state = tool_calls.entry(index).or_insert_with(|| TcState {
                        id: None,
                        pending: String::new(),
                    });
                    for event in buffer_tool_call_delta(state, id, name, arguments) {
                        yield event;
                    }
                }
            }

            if finish_reason == Some(StopReason::ToolUse) {
                tool_calls_terminated = true;
                for state in tool_calls.values() {
                    if let Some(id) = &state.id {
                        yield StreamEvent::ToolCallEnd { id: id.clone() };
                    }
                }
            }
        }

        if !tool_calls.is_empty() && !tool_calls_terminated {
            Err(ModelError::stream(
                StreamErrorKind::Truncated,
                "model stream ended before finishing its tool call(s); arguments truncated",
                false,
            ))?;
        }

        if let Some(splitter) = &mut thinking_split {
            let (text, thinking) = splitter.finish();
            if !text.is_empty() {
                yield StreamEvent::TextDelta(text);
            }
            if !thinking.is_empty() {
                yield StreamEvent::ThinkingDelta(thinking);
            }
        }
        yield StreamEvent::Done {
            usage: final_usage,
            stop: finish_reason,
        };
    }
}
