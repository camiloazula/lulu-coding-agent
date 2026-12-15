use futures::StreamExt;
use model::{
    BoxStream, CompletionResponse, Message, ModelError, Part, Role, StopReason, StreamErrorKind,
    StreamEvent, Usage,
};
use serde_json::Value;

/// Saturating narrow of a token count to the `u32` the `Usage` type uses.
/// Token counts never approach `u32::MAX` in practice; this just makes the
/// boundary explicit instead of a silently-wrapping `as u32` cast (L4).
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(crate) fn u64_to_u32(v: u64) -> u32 {
    u32::try_from(v).unwrap_or(u32::MAX)
}

/// The error a `complete()` drain returns when a stream closed cleanly but
/// produced neither a terminal `Done` nor any content — truncated/empty.
/// Surfacing it as success with zero usage would mask the failure (H12).
/// Shared so both providers report the identical message.
pub(crate) fn empty_stream_error() -> ModelError {
    ModelError::stream(
        StreamErrorKind::Empty,
        "model stream closed before producing a response",
        false,
    )
}

/// Shared fold for provider stream events into the assistant message shape used
/// by non-streaming `complete()` and telemetry payload capture.
#[derive(Default)]
pub(crate) struct StreamAccumulator {
    text: String,
    think_blocks: Vec<(String, String)>,
    cur_think: String,
    cur_sig: String,
    tool_calls: std::collections::HashMap<String, (String, String)>,
    tool_order: Vec<String>,
    usage: Usage,
    saw_done: bool,
    reported_stop: Option<StopReason>,
}

impl StreamAccumulator {
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    pub(crate) fn push(&mut self, event: StreamEvent) {
        match event {
            StreamEvent::TextDelta(d) => self.text.push_str(&d),
            StreamEvent::ThinkingDelta(d) => {
                if !self.cur_sig.is_empty() {
                    self.think_blocks.push((
                        std::mem::take(&mut self.cur_think),
                        std::mem::take(&mut self.cur_sig),
                    ));
                }
                self.cur_think.push_str(&d);
            }
            StreamEvent::SignatureDelta(d) => self.cur_sig.push_str(&d),
            StreamEvent::ToolCallStart { id, name } => {
                if !self.tool_calls.contains_key(&id) {
                    self.tool_order.push(id.clone());
                    self.tool_calls.insert(id, (name, String::new()));
                } else if let Some((stored_name, _)) = self.tool_calls.get_mut(&id) {
                    *stored_name = name;
                }
            }
            StreamEvent::ToolCallArgsDelta { id, fragment } => {
                if let Some((_, args)) = self.tool_calls.get_mut(&id) {
                    args.push_str(&fragment);
                }
            }
            StreamEvent::ToolCallEnd { .. } | StreamEvent::UsageUpdate { .. } => {}
            StreamEvent::Done { usage, stop } => {
                self.usage = usage;
                self.reported_stop = stop;
                self.saw_done = true;
            }
        }
    }

    fn has_content(&self) -> bool {
        !self.text.is_empty()
            || !self.cur_think.is_empty()
            || !self.cur_sig.is_empty()
            || !self.think_blocks.is_empty()
            || !self.tool_order.is_empty()
    }

    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    pub(crate) fn parts(&self) -> Result<Vec<Part>, ModelError> {
        let mut parts = Vec::new();
        for (content, signature) in &self.think_blocks {
            if !content.is_empty() || !signature.is_empty() {
                parts.push(Part::Thinking {
                    content: content.clone().into(),
                    signature: signature.clone(),
                });
            }
        }
        if !self.cur_think.is_empty() || !self.cur_sig.is_empty() {
            parts.push(Part::Thinking {
                content: self.cur_think.clone().into(),
                signature: self.cur_sig.clone(),
            });
        }
        if !self.text.is_empty() {
            parts.push(Part::Text {
                content: self.text.clone().into(),
            });
        }
        for id in &self.tool_order {
            let Some((name, args_str)) = self.tool_calls.get(id) else {
                continue;
            };
            let trimmed = args_str.trim();
            let args = if trimmed.is_empty() {
                Value::Object(serde_json::Map::new())
            } else {
                serde_json::from_str(trimmed).map_err(|e| {
                    ModelError::stream(
                        StreamErrorKind::Malformed,
                        format!("tool call '{name}' has truncated/malformed arguments: {e}"),
                        false,
                    )
                })?
            };
            parts.push(Part::ToolCall {
                id: id.clone(),
                name: name.clone(),
                args,
            });
        }
        Ok(parts)
    }

    pub(crate) fn response(&self) -> Result<CompletionResponse, ModelError> {
        let has_default_usage = self.usage.input_tokens == 0 && self.usage.output_tokens == 0;
        if !self.has_content() && (!self.saw_done || has_default_usage) {
            return Err(empty_stream_error());
        }
        Ok(finish_message(
            self.parts()?,
            self.usage.clone(),
            self.reported_stop.clone(),
        ))
    }

    pub(crate) fn assistant_message(&self) -> Result<Message, ModelError> {
        Ok(Message::new(Role::Assistant, self.parts()?))
    }
}

pub(crate) async fn complete_from_stream(
    mut stream: BoxStream,
) -> Result<CompletionResponse, ModelError> {
    let mut accumulator = StreamAccumulator::default();
    while let Some(event) = stream.next().await {
        accumulator.push(event?);
    }
    accumulator.response()
}

/// Assemble the [`CompletionResponse`] a `complete()` drain returns once the
/// stream is fully consumed: the assistant message, the final usage, and the
/// stop reason inferred from the reported value + the produced parts. Shared so
/// both providers build the terminal response identically.
pub(crate) fn finish_message(
    parts: Vec<Part>,
    usage: Usage,
    reported_stop: Option<StopReason>,
) -> CompletionResponse {
    let stop_reason = crate::infer_stop_reason(reported_stop, &parts);
    CompletionResponse {
        message: Message::new(Role::Assistant, parts),
        usage,
        stop_reason,
    }
}
