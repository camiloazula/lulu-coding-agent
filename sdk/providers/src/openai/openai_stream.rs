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
pub(super) fn decode(
    response: reqwest::Response,
    thinking_active: bool,
) -> impl futures::Stream<Item = Result<StreamEvent, ModelError>> {
    async_stream::try_stream! {
        let mut decoder = ChunkDecoder::new(thinking_active);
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
                    decoder.skipped.skip("unparseable", &format!("not JSON ({error})"));
                    continue;
                }
            };
            if value.get("error").is_some() {
                // What the splitter holds back (the start of a tag the text
                // may or may not have been opening) is text the model wrote
                // before the error: a reply the run keeps as its answer
                // needs it, so it is let go first.
                for event in decoder.let_go_of_thinking_split() {
                    yield event;
                }
                Err(crate::http::classify_sse_error_event(&value))?;
            }

            let choice = value["choices"].get(0);
            decoder.finish_reason(choice);
            let usage = decoder.usage(&value);
            let has_usage = usage.is_some();
            if let Some(event) = usage {
                yield event;
            }
            let Some(delta) = decoder.delta(choice, has_usage) else {
                continue;
            };
            for event in decoder.content(delta) {
                yield event;
            }
            if let Some(event) = thinking(delta) {
                yield event;
            }
            for event in decoder.tool_calls(delta) {
                yield event;
            }
            for event in decoder.end_tool_calls() {
                yield event;
            }
        }
        for event in decoder.finish()? {
            yield event;
        }
    }
}

/// The thinking a delta carries in one of [`REASONING_FIELDS`], the first
/// with text.
fn thinking(delta: &Value) -> Option<StreamEvent> {
    let thinking = REASONING_FIELDS.iter().find_map(|field| {
        delta
            .get(*field)
            .and_then(Value::as_str)
            .filter(|text| !text.is_empty())
    });
    thinking.map(|thinking| StreamEvent::ThinkingDelta(thinking.to_string()))
}

/// What [`decode`] keeps from one chunk to the next: the tool calls, the
/// finish reason and the usage read so far, the splitter of thinking from
/// text, and the chunks and fields skipped.
struct ChunkDecoder {
    tool_calls: BTreeMap<u64, TcState>,
    tool_calls_terminated: bool,
    finish_reason: Option<StopReason>,
    final_usage: Usage,
    thinking_split: Option<ThinkingSplit>,
    skipped: Skipped,
}

impl ChunkDecoder {
    fn new(thinking_active: bool) -> Self {
        Self {
            tool_calls: BTreeMap::new(),
            tool_calls_terminated: false,
            finish_reason: None,
            final_usage: Usage::default(),
            thinking_split: thinking_active.then(ThinkingSplit::new),
            skipped: Skipped::new(PROVIDER),
        }
    }

    /// The text and the thinking the splitter holds back, when there is one.
    fn let_go_of_thinking_split(&mut self) -> Vec<StreamEvent> {
        let mut events = Vec::new();
        if let Some(splitter) = &mut self.thinking_split {
            let (text, thinking) = splitter.finish();
            if !text.is_empty() {
                events.push(StreamEvent::TextDelta(text));
            }
            if !thinking.is_empty() {
                events.push(StreamEvent::ThinkingDelta(thinking));
            }
        }
        events
    }

    /// Records the choice's finish reason, when it has one.
    fn finish_reason(&mut self, choice: Option<&Value>) {
        if let Some(reason) = choice
            .and_then(|choice| choice.get("finish_reason"))
            .and_then(Value::as_str)
        {
            crate::http::record_raw_stop(reason);
            let (mapped, known) = map_finish_reason(reason);
            if !known {
                crate::http::warn_unrecognised_stop(PROVIDER, reason, &mapped);
            }
            self.finish_reason = Some(mapped);
        }
    }

    /// The chunk's usage, recorded as the final one so far, when it carries
    /// one.
    fn usage(&mut self, value: &Value) -> Option<StreamEvent> {
        // A chunk may carry usage AND content at the same time, so record
        // usage and keep going. OpenAI's own end-of-stream usage chunk sends
        // `choices: []`, so falling through costs nothing there — it exits
        // at the `choice` check below. But some local servers attach a
        // cumulative, NON-NULL usage object to EVERY content chunk, and
        // `continue`-ing here consumed the entire answer as end-of-stream
        // metadata: `Done` fired with zero text, lulu closed the connection,
        // and the server logged a cancelled decode. Counts are cumulative,
        // so the last one seen is the final one.
        let usage = chunk_usage(value)?;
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
        self.final_usage = Usage {
            input_tokens: input,
            output_tokens: output,
            cache_read_tokens: cached_prompt_tokens(value, usage, input),
            ..Usage::default()
        };
        Some(StreamEvent::UsageUpdate { input, output })
    }

    /// The choice's delta, the rest of the chunk to read; none, skipped with
    /// a warning when nothing else in the chunk was read either.
    fn delta<'a>(&mut self, choice: Option<&'a Value>, has_usage: bool) -> Option<&'a Value> {
        let Some(choice) = choice else {
            if !has_usage {
                self.skipped
                    .skip("chunk:no_choices", "a chunk with no choice and no usage");
            }
            return None;
        };
        let delta = &choice["delta"];
        if delta.is_null() {
            if choice.get("finish_reason").is_none_or(Value::is_null) {
                self.skipped.skip(
                    "choice:no_delta",
                    "a choice with no delta and no finish reason",
                );
            }
            return None;
        }
        skip_unused_delta_fields(delta, &mut self.skipped);
        Some(delta)
    }

    /// The delta's content: text, or text and thinking when the splitter
    /// reads thinking tags in it.
    fn content(&mut self, delta: &Value) -> Vec<StreamEvent> {
        let mut events = Vec::new();
        if let Some(text) = delta.get("content").and_then(Value::as_str) {
            if !text.is_empty() {
                if let Some(splitter) = &mut self.thinking_split {
                    let (text, thinking) = splitter.push(text);
                    if !text.is_empty() {
                        events.push(StreamEvent::TextDelta(text));
                    }
                    if !thinking.is_empty() {
                        events.push(StreamEvent::ThinkingDelta(thinking));
                    }
                } else {
                    events.push(StreamEvent::TextDelta(text.to_string()));
                }
            }
        }
        events
    }

    /// The delta's tool calls, each buffered by its index.
    fn tool_calls(&mut self, delta: &Value) -> Vec<StreamEvent> {
        let mut events = Vec::new();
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
                let state = self.tool_calls.entry(index).or_insert_with(|| TcState {
                    id: None,
                    pending: String::new(),
                });
                events.extend(buffer_tool_call_delta(state, id, name, arguments));
            }
        }
        events
    }

    /// Once the finish reason is `tool_calls`: the end of each tool call.
    fn end_tool_calls(&mut self) -> Vec<StreamEvent> {
        let mut events = Vec::new();
        if self.finish_reason == Some(StopReason::ToolUse) {
            self.tool_calls_terminated = true;
            for state in self.tool_calls.values() {
                if let Some(id) = &state.id {
                    events.push(StreamEvent::ToolCallEnd { id: id.clone() });
                }
            }
        }
        events
    }

    /// The stream's last events, once the chunks end: what the splitter
    /// holds back and `Done`, or the error of tool calls never ended.
    fn finish(&mut self) -> Result<Vec<StreamEvent>, ModelError> {
        // A reply the server cut at its length limit is not a dropped
        // connection: the server said why it stopped, so the calls it did
        // finish are kept and `Done` carries `MaxTokens` for the run to act
        // on. Only an end of stream that gave no reason is `Truncated`.
        let cut_at_length = self.finish_reason == Some(StopReason::MaxTokens);
        if !self.tool_calls.is_empty() && !self.tool_calls_terminated && !cut_at_length {
            return Err(ModelError::stream(
                StreamErrorKind::Truncated,
                "model stream ended before finishing its tool call(s); arguments truncated",
                false,
            ));
        }
        let mut events = self.let_go_of_thinking_split();
        events.push(StreamEvent::Done {
            usage: std::mem::take(&mut self.final_usage),
            stop: self.finish_reason.take(),
        });
        Ok(events)
    }
}
