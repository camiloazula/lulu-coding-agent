use std::collections::HashMap;

use futures::StreamExt;
use model::{ModelError, StopReason, StreamErrorKind, StreamEvent, Usage};
use serde_json::Value;

use super::{has_prompt_usage, parse_anthropic_usage};
use crate::http::Skipped;

const PROVIDER: &str = "anthropic";

struct BlockState {
    kind: String,
    id: String,
    open: bool,
    /// A tool call's `input` when `content_block_start` already carried it.
    /// Anthropic sends `{}` there and streams the arguments as
    /// `input_json_delta`; a compatible server that sends the whole input up
    /// front and no deltas would otherwise lose the arguments.
    initial_input: Option<String>,
    saw_args: bool,
}

/// Map Anthropic's `stop_reason`, and say whether the value is one this
/// mapping knows exactly (anything else is logged with its raw value).
fn map_stop_reason(raw: &str) -> (StopReason, bool) {
    match raw {
        "end_turn" | "stop_sequence" => (StopReason::EndTurn, true),
        // The window ended the reply rather than `max_tokens` (current models
        // accept prompt + `max_tokens` over the window and stop at its end):
        // the same unfinished reply, continued the same way.
        "max_tokens" | "model_context_window_exceeded" => (StopReason::MaxTokens, true),
        "tool_use" => (StopReason::ToolUse, true),
        _ => (StopReason::EndTurn, false),
    }
}

/// Decode Anthropic SSE payloads into the provider-neutral stream contract.
/// The state here is intentionally provider-specific: block framing and usage
/// placement differ from OpenAI-compatible streams. A payload this decoder
/// cannot parse or does not recognise is skipped with a warning
/// ([`Skipped`]), never silently.
#[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(super) fn decode(
    response: reqwest::Response,
) -> impl futures::Stream<Item = Result<StreamEvent, ModelError>> {
    async_stream::try_stream! {
        let mut blocks: HashMap<u64, BlockState> = HashMap::new();
        let mut prompt_usage = Usage::default();
        let mut terminal_usage = Usage::default();
        let mut terminal_stop: Option<StopReason> = None;
        let mut skipped = Skipped::new(PROVIDER);

        let data = crate::http::sse_data(response, PROVIDER);
        let mut data = std::pin::pin!(data);
        while let Some(payload) = data.next().await {
            let payload = payload?;
            let value: Value = match serde_json::from_str(&payload) {
                Ok(value) => value,
                Err(error) => {
                    skipped.skip("unparseable", &format!("not JSON ({error})"));
                    continue;
                }
            };

            match value.get("type").and_then(Value::as_str).unwrap_or("") {
                "content_block_start" => {
                    let index = value["index"].as_u64().unwrap_or(0);
                    let content = &value["content_block"];
                    let kind = content["type"].as_str().unwrap_or("").to_string();
                    let id = content
                        .get("id")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    let name = content
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    let initial_input = content
                        .get("input")
                        .filter(|input| input.as_object().is_some_and(|map| !map.is_empty()))
                        .map(Value::to_string);
                    let is_tool = kind == "tool_use";
                    match kind.as_str() {
                        "tool_use" | "thinking" => {}
                        "text" => {
                            if let Some(text) = content["text"].as_str().filter(|t| !t.is_empty()) {
                                yield StreamEvent::TextDelta(text.to_string());
                            }
                        }
                        _ => skipped.skip(
                            format!("content_block:{kind}"),
                            "a content block this reader does not use",
                        ),
                    }
                    blocks.insert(
                        index,
                        BlockState {
                            kind,
                            id: id.clone(),
                            open: is_tool,
                            initial_input,
                            saw_args: false,
                        },
                    );
                    if is_tool {
                        yield StreamEvent::ToolCallStart { id, name };
                    }
                }
                "content_block_delta" => {
                    let index = value["index"].as_u64().unwrap_or(0);
                    let delta = &value["delta"];
                    match delta["type"].as_str().unwrap_or("") {
                        "text_delta" => {
                            if let Some(text) = delta["text"].as_str() {
                                if !text.is_empty() {
                                    yield StreamEvent::TextDelta(text.to_string());
                                }
                            }
                        }
                        "thinking_delta" => {
                            if let Some(thinking) = delta["thinking"].as_str() {
                                if !thinking.is_empty() {
                                    yield StreamEvent::ThinkingDelta(thinking.to_string());
                                }
                            }
                        }
                        "signature_delta" => {
                            if let Some(signature) = delta["signature"].as_str() {
                                if !signature.is_empty() {
                                    yield StreamEvent::SignatureDelta(signature.to_string());
                                }
                            }
                        }
                        "input_json_delta" => {
                            let fragment = delta["partial_json"].as_str().unwrap_or("");
                            match blocks.get_mut(&index) {
                                Some(block) if block.kind == "tool_use" => {
                                    block.saw_args = true;
                                    yield StreamEvent::ToolCallArgsDelta {
                                        id: block.id.clone(),
                                        fragment: fragment.to_string(),
                                    };
                                }
                                _ => skipped.skip(
                                    "delta:input_json_delta_without_tool_use",
                                    "tool arguments for a block that is not an open tool call",
                                ),
                            }
                        }
                        other => skipped.skip(
                            format!("delta:{other}"),
                            "a content delta this reader does not use",
                        ),
                    }
                }
                "content_block_stop" => {
                    let index = value["index"].as_u64().unwrap_or(0);
                    if let Some(block) = blocks.get_mut(&index) {
                        if block.kind == "tool_use" {
                            block.open = false;
                            if !block.saw_args {
                                if let Some(input) = block.initial_input.take() {
                                    yield StreamEvent::ToolCallArgsDelta {
                                        id: block.id.clone(),
                                        fragment: input,
                                    };
                                }
                            }
                            yield StreamEvent::ToolCallEnd {
                                id: block.id.clone(),
                            };
                        }
                    }
                }
                "message_start" => {
                    if let Some(usage) = value.get("message").and_then(|message| message.get("usage")) {
                        let usage = parse_anthropic_usage(usage);
                        if has_prompt_usage(&usage) {
                            prompt_usage = usage.clone();
                            terminal_usage.input_tokens = usage.input_tokens;
                            terminal_usage.cache_read_tokens = usage.cache_read_tokens;
                            terminal_usage.cache_creation_tokens = usage.cache_creation_tokens;
                            yield StreamEvent::UsageUpdate {
                                input: usage.input_tokens,
                                output: 0,
                            };
                        }
                    }
                }
                "message_delta" => {
                    let delta_usage = parse_anthropic_usage(&value["usage"]);
                    let prompt_side = if has_prompt_usage(&delta_usage) {
                        delta_usage.clone()
                    } else {
                        prompt_usage.clone()
                    };
                    let input = prompt_side.input_tokens;
                    let output = delta_usage.output_tokens;
                    terminal_stop = value["delta"]
                        .get("stop_reason")
                        .and_then(Value::as_str)
                        .map(|raw| {
                            crate::http::record_raw_stop(raw);
                            let (mapped, known) = map_stop_reason(raw);
                            if !known {
                                crate::http::warn_unrecognised_stop(PROVIDER, raw, &mapped);
                            }
                            mapped
                        });
                    terminal_usage = Usage {
                        input_tokens: input,
                        output_tokens: output,
                        cache_read_tokens: prompt_side.cache_read_tokens,
                        cache_creation_tokens: prompt_side.cache_creation_tokens,
                    };
                    if input > 0 || output > 0 {
                        yield StreamEvent::UsageUpdate { input, output };
                    }
                }
                "error" => Err(crate::http::classify_sse_error_event(&value))?,
                "message_stop" | "ping" => {}
                "" => skipped.skip("event:untyped", "a payload with no `type`"),
                other => skipped.skip(
                    format!("event:{other}"),
                    "an event type this reader does not use",
                ),
            }
        }

        // A reply cut at the length limit says so (`max_tokens`): the run
        // keeps the calls that finished and acts on the stop. Only an end of
        // stream that gave no reason is `Truncated`.
        let cut_at_length = terminal_stop == Some(StopReason::MaxTokens);
        if !cut_at_length && blocks.values().any(|block| block.open) {
            Err(ModelError::stream(
                StreamErrorKind::Truncated,
                "model stream ended before finishing its tool call(s); arguments truncated",
                false,
            ))?;
        }

        yield StreamEvent::Done {
            usage: terminal_usage,
            stop: terminal_stop,
        };
    }
}

#[cfg(test)]
mod tests {
    use super::map_stop_reason;
    use model::StopReason;

    #[test]
    fn stop_reasons_map_and_unknown_ones_are_flagged() {
        assert_eq!(map_stop_reason("end_turn"), (StopReason::EndTurn, true));
        assert_eq!(
            map_stop_reason("stop_sequence"),
            (StopReason::EndTurn, true)
        );
        assert_eq!(map_stop_reason("max_tokens"), (StopReason::MaxTokens, true));
        assert_eq!(
            map_stop_reason("model_context_window_exceeded"),
            (StopReason::MaxTokens, true)
        );
        assert_eq!(map_stop_reason("tool_use"), (StopReason::ToolUse, true));
        assert_eq!(map_stop_reason("pause_turn"), (StopReason::EndTurn, false));
    }
}
