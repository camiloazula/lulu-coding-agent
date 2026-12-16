use std::collections::BTreeMap;

use futures::StreamExt;
use model::{ModelError, StopReason, StreamErrorKind, StreamEvent, Usage};
use serde_json::Value;

use super::{buffer_tool_call_delta, cached_prompt_tokens, chunk_usage, TcState, ThinkingSplit};
use crate::http::Skipped;

const PROVIDER: &str = "openai";

/// The delta fields a server streams its thinking in: `reasoning_content` (the
/// original name) and `reasoning` (what vLLM, Ollama, LM Studio and `mlx_lm`
/// send now). Which one a server sends is its own; a delta that carries both
/// with text is read once, from the first (`reasoning_content`).
const REASONING_FIELDS: &[&str] = &["reasoning_content", "reasoning"];

/// Delta fields this reader turns into stream events, or knows carry nothing
/// (`role`), besides [`REASONING_FIELDS`]. Any other field with a value is
/// skipped with a warning.
const DELTA_FIELDS: &[&str] = &["content", "tool_calls", "role"];

/// Map an `OpenAI` `finish_reason`, and say whether the value is one this
/// mapping knows exactly (anything else is logged with its raw value).
fn map_finish_reason(raw: &str) -> (StopReason, bool) {
    match raw {
        "stop" => (StopReason::EndTurn, true),
        "length" => (StopReason::MaxTokens, true),
        "tool_calls" => (StopReason::ToolUse, true),
        _ => (StopReason::EndTurn, false),
    }
}

/// Log each delta field with a value this reader does not use.
fn skip_unused_delta_fields(delta: &Value, skipped: &mut Skipped) {
    let Some(fields) = delta.as_object() else {
        return;
    };
    for (field, value) in fields {
        let empty = value.is_null() || value.as_str().is_some_and(str::is_empty);
        let known =
            DELTA_FIELDS.contains(&field.as_str()) || REASONING_FIELDS.contains(&field.as_str());
        if !empty && !known {
            skipped.skip(
                format!("delta:{field}"),
                "a delta field this reader does not use",
            );
        }
    }
}

/// Decode OpenAI-compatible SSE payloads into the provider-neutral stream
/// contract. Request construction and transport/retry policy stay with the
/// model adapter; this type owns only protocol state. A chunk or field this
/// decoder cannot parse or does not recognise is skipped with a warning
/// ([`Skipped`]), never silently.
#[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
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
        let mut skipped = Skipped::new(PROVIDER);

        let data = crate::http::sse_data(response, PROVIDER);
        let mut data = std::pin::pin!(data);
        while let Some(payload) = data.next().await {
            let payload = payload?;
            if payload == "[DONE]" {
                continue;
            }

            let value: Value = match serde_json::from_str(&payload) {
                Ok(value) => value,
                Err(error) => {
                    skipped.skip("unparseable", &format!("not JSON ({error})"));
                    continue;
                }
            };
            if value.get("error").is_some() {
                // What the splitter holds back (the start of a tag the text
                // may or may not have been opening) is text the model wrote
                // before the error: a reply the run keeps as its answer
                // needs it, so it is let go first.
                if let Some(splitter) = &mut thinking_split {
                    let (text, thinking) = splitter.finish();
                    if !text.is_empty() {
                        yield StreamEvent::TextDelta(text);
                    }
                    if !thinking.is_empty() {
                        yield StreamEvent::ThinkingDelta(thinking);
                    }
                }
                Err(crate::http::classify_sse_error_event(&value))?;
            }

            let choice = value["choices"].get(0);
            if let Some(reason) = choice
                .and_then(|choice| choice.get("finish_reason"))
                .and_then(Value::as_str)
            {
                crate::http::record_raw_stop(reason);
                let (mapped, known) = map_finish_reason(reason);
                if !known {
                    crate::http::warn_unrecognised_stop(PROVIDER, reason, &mapped);
                }
                finish_reason = Some(mapped);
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
            let usage = chunk_usage(&value);
            let has_usage = usage.is_some();
            if let Some(usage) = usage {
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
                    cache_read_tokens: cached_prompt_tokens(&value, usage, input),
                    ..Usage::default()
                };
                yield StreamEvent::UsageUpdate { input, output };
            }

            let Some(choice) = choice else {
                if !has_usage {
                    skipped.skip("chunk:no_choices", "a chunk with no choice and no usage");
                }
                continue;
            };
            let delta = &choice["delta"];
            if delta.is_null() {
                if choice.get("finish_reason").is_none_or(Value::is_null) {
                    skipped.skip(
                        "choice:no_delta",
                        "a choice with no delta and no finish reason",
                    );
                }
                continue;
            }
            skip_unused_delta_fields(delta, &mut skipped);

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

            let thinking = REASONING_FIELDS.iter().find_map(|field| {
                delta
                    .get(*field)
                    .and_then(Value::as_str)
                    .filter(|text| !text.is_empty())
            });
            if let Some(thinking) = thinking {
                yield StreamEvent::ThinkingDelta(thinking.to_string());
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

        // A reply the server cut at its length limit is not a dropped
        // connection: the server said why it stopped, so the calls it did
        // finish are kept and `Done` carries `MaxTokens` for the run to act
        // on. Only an end of stream that gave no reason is `Truncated`.
        let cut_at_length = finish_reason == Some(StopReason::MaxTokens);
        if !tool_calls.is_empty() && !tool_calls_terminated && !cut_at_length {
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
