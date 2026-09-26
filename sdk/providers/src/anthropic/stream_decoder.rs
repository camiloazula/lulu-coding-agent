use std::collections::HashMap;

use futures::StreamExt;
use model::{ModelError, StopReason, StreamErrorKind, StreamEvent, Usage};
use serde_json::Value;
use tracing::debug;

use super::{has_prompt_usage, parse_anthropic_usage};

struct BlockState {
    kind: String,
    id: String,
    open: bool,
}

/// Decode Anthropic SSE payloads into the provider-neutral stream contract.
/// The state here is intentionally provider-specific: block framing and usage
/// placement differ from OpenAI-compatible streams.
pub(super) fn decode(
    response: reqwest::Response,
) -> impl futures::Stream<Item = Result<StreamEvent, ModelError>> {
    async_stream::try_stream! {
        let mut blocks: HashMap<u64, BlockState> = HashMap::new();
        let mut prompt_usage = Usage::default();
        let mut terminal_usage = Usage::default();
        let mut terminal_stop: Option<StopReason> = None;

        let data = crate::http::sse_data(response);
        let mut data = std::pin::pin!(data);
        while let Some(payload) = data.next().await {
            let payload = payload?;
            let value: Value = match serde_json::from_str(&payload) {
                Ok(value) => value,
                Err(error) => {
                    debug!("anthropic sse parse: {error}");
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
                    let is_tool = kind == "tool_use";
                    blocks.insert(
                        index,
                        BlockState {
                            kind,
                            id: id.clone(),
                            open: is_tool,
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
                            if let Some(fragment) = delta["partial_json"].as_str() {
                                if let Some(block) = blocks.get(&index) {
                                    yield StreamEvent::ToolCallArgsDelta {
                                        id: block.id.clone(),
                                        fragment: fragment.to_string(),
                                    };
                                }
                            }
                        }
                        _ => {}
                    }
                }
                "content_block_stop" => {
                    let index = value["index"].as_u64().unwrap_or(0);
                    if let Some(block) = blocks.get_mut(&index) {
                        if block.kind == "tool_use" {
                            block.open = false;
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
                        .map(|reason| match reason {
                            "max_tokens" => StopReason::MaxTokens,
                            "tool_use" => StopReason::ToolUse,
                            _ => StopReason::EndTurn,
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
                _ => {}
            }
        }

        if blocks.values().any(|block| block.open) {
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
