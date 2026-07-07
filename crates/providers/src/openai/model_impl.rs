use futures::StreamExt;
use secrecy::ExposeSecret;
use serde_json::{json, Value};
use tracing::debug;

use model::{
    BoxStream, CompletionRequest, CompletionResponse, ModelError, ModelSettings, Provider,
    StopReason, StreamErrorKind, StreamEvent, Usage,
};

use super::{
    apply_extra_body, apply_openai_settings, apply_tool_choice, buffer_tool_call_delta,
    terminal_usage, OpenAIModel, TcState, ThinkingSplit, OPENAI_EFFORTS,
};

#[async_trait::async_trait]
impl model::Model for OpenAIModel {
    fn name(&self) -> &str {
        &self.model_name
    }

    fn system(&self) -> &'static str {
        "openai"
    }

    fn endpoint(&self) -> &str {
        &self.base_url
    }

    fn context_window_tokens(&self) -> usize {
        // The per-model config window wins when set (the single source of truth,
        // edited from `/model` settings); otherwise use discovered metadata or a
        // heuristic.
        if let Some(window) = self.settings.context_window {
            return window;
        }
        if let Some(window) = crate::context_window::cached_context_window(
            Provider::OpenAi,
            &self.base_url,
            &self.model_name,
        ) {
            return window;
        }
        // Real OpenAI exposes large, predictable windows keyed off the
        // model name. A custom `base_url` means a self-hosted OpenAI-compatible
        // server that doesn't volunteer a number — and whose stock default is
        // often tiny (~2-4k tokens). Assume it's near that default so proactive
        // compaction fires before the server rejects for length; users with a
        // tuned setup set it from `/model` settings.
        if !self.official_cloud {
            return 4096;
        }
        let name = self.model_name.to_lowercase();
        if name.starts_with("gpt-4.1") || name.contains("gpt-5") {
            1_000_000
        } else if name.starts_with("o1") || name.starts_with("o3") {
            200_000
        } else {
            128_000
        }
    }

    fn settings(&self) -> ModelSettings {
        self.settings.clone()
    }

    fn effort_levels(&self) -> &'static [&'static str] {
        OPENAI_EFFORTS
    }

    async fn complete(&self, req: CompletionRequest) -> Result<CompletionResponse, ModelError> {
        crate::http::complete_from_stream(self.stream(req)).await
    }

    fn stream(&self, req: CompletionRequest) -> BoxStream {
        let client = self.client.clone();
        let base_url = self.base_url.clone();
        let api_key = self.api_key.clone();
        let thinking_active = req.thinking.is_some();
        let messages = self.build_messages(&req.messages, thinking_active);
        let tools = self.build_tools(&req.tools);
        let settings = self.settings.clone();
        let extra_body = self.extra_body.clone();
        let req_max_tokens = req.max_tokens;
        let effort = req.thinking;
        let tool_choice = req.tool_choice;
        let model_name = self.model_name.clone();

        let stream = async_stream::try_stream! {
            crate::validate_effort("openai", effort.as_deref(), OPENAI_EFFORTS)?;
            let mut body = json!({
                "model": model_name,
                "messages": messages,
                "stream": true,
                "stream_options": { "include_usage": true },
            });
            let has_tools = !tools.is_empty();
            if has_tools {
                body["tools"] = Value::Array(tools);
            }
            apply_tool_choice(&mut body, tool_choice, has_tools);
            apply_openai_settings(&mut body, &settings, req_max_tokens);
            // Reasoning effort via chat-completions `reasoning_effort`. `None`
            // omits it (reasoning off). The value is OpenAI's own
            // (none/low/medium/high/xhigh), sent verbatim; a local
            // OpenAI-compatible server that doesn't support it ignores the
            // unknown field (set effort to `off` for that provider if yours 400s).
            if let Some(effort) = effort {
                body["reasoning_effort"] = json!(effort);
            }
            // Merge configured extra fields LAST so a user's escape-hatch value
            // (e.g. local grammar/guided-decoding knobs) wins over lulu's computed
            // body. Empty by default → request shape unchanged.
            apply_extra_body(&mut body, &extra_body);

            let url = format!("{base_url}/chat/completions");
            let resp = crate::http::send_with_retry(|| {
                client
                    .post(&url)
                    .bearer_auth(api_key.expose_secret())
                    .json(&body)
                    .send()
            })
            .await?;

            let resp = crate::http::ensure_success(resp).await?;

            // Keyed by the provider's tool-call index and kept ordered (BTree,
            // not Hash) so the terminal `ToolCallEnd` sweep emits calls in
            // index order rather than arbitrary hash order (L7).
            let mut tc_index_map: std::collections::BTreeMap<u64, TcState> = std::collections::BTreeMap::new();
            // Set when the model signals it finished its tool call(s) via
            // `finish_reason: "tool_calls"`. If the stream ends with tool
            // calls accumulated but this was never seen, the arguments were
            // truncated mid-flight — surface an error instead of dispatching
            // a tool with half-formed args (CR3).
            let mut tool_calls_terminated = false;
            // Last `finish_reason` the model reported. `"length"` means the
            // output was cut off by the token cap — carried on `Done` so the
            // agent can flag truncation instead of treating it as a clean
            // finish (H7). Captured before the usage block emits `Done`.
            let mut finish_reason: Option<StopReason> = None;
            let mut final_usage = Usage::default();

            // Re-route inline `<thinking>…</thinking>` markers only while
            // thinking is active for this request. Otherwise literal tag text
            // is ordinary answer text, e.g. when the model writes parser code
            // or quotes a transcript.
            let mut think_split = thinking_active.then(ThinkingSplit::new);

            // Transport (chunking, idle timeout, UTF-8 line decoding) lives
            // in the shared SSE skeleton; this loop only parses OpenAI's
            // chunk payloads.
            let data = crate::http::sse_data(resp);
            let mut data = std::pin::pin!(data);

            while let Some(payload) = data.next().await {
                let payload = payload?;
                {
                    if payload == "[DONE]" { continue; }

                    let v: Value = match serde_json::from_str(&payload) {
                        Ok(v) => v,
                        Err(e) => {
                            debug!("openai sse parse error: {e}");
                            continue;
                        }
                    };
                    if v.get("error").is_some() {
                        Err(crate::http::classify_sse_error_event(&v))?;
                    }

                    // `choices` is empty on the documented usage-only terminal
                    // chunk. Explicit `.get(0)` rather than relying on
                    // serde_json's incidental Null-on-out-of-bounds array
                    // indexing — that behavior isn't part of `Value`'s
                    // documented contract, so a future refactor to e.g.
                    // `.get(0).unwrap()` would silently introduce a panic here.
                    let choice0 = v["choices"].get(0);

                    // Capture the finish_reason wherever it lands — it can
                    // arrive in its own chunk before the usage-only chunk, or
                    // share the final chunk with usage. Reading it here (ahead
                    // of the usage block's early `continue`) means `Done`
                    // always carries it. `"length"` → truncated by the cap.
                    if let Some(fr) = choice0
                        .and_then(|c| c.get("finish_reason"))
                        .and_then(Value::as_str)
                    {
                        finish_reason = Some(match fr {
                            "length" => StopReason::MaxTokens,
                            "tool_calls" => StopReason::ToolUse,
                            _ => StopReason::EndTurn,
                        });
                    }

                    // Usage in final chunk. OpenAI doesn't send
                    // incremental usage mid-stream, so this is also the
                    // only UsageUpdate the CLI sees — it lands a
                    // moment before Done removes the Working bar.
                    if let Some(usage_obj) = terminal_usage(&v) {
                        let inp = crate::http::u64_to_u32(usage_obj.get("prompt_tokens").and_then(Value::as_u64).unwrap_or(0));
                        let out = crate::http::u64_to_u32(usage_obj.get("completion_tokens").and_then(Value::as_u64).unwrap_or(0));
                        final_usage = Usage {
                            input_tokens: inp,
                            output_tokens: out,
                            ..Usage::default()
                        };
                        yield StreamEvent::UsageUpdate { input: inp, output: out };
                        continue;
                    }

                    // No choice in this chunk (and not a usage-only chunk,
                    // handled above) — nothing left to process.
                    let Some(choice0) = choice0 else { continue };
                    let delta = &choice0["delta"];
                    if delta.is_null() { continue; }

                    // Text delta — split inline `<thinking>` markers
                    // off into ThinkingDelta as we go.
                    if let Some(text) = delta.get("content").and_then(|v| v.as_str()) {
                        if !text.is_empty() {
                            if let Some(splitter) = &mut think_split {
                                let (t, th) = splitter.push(text);
                                if !t.is_empty() { yield StreamEvent::TextDelta(t); }
                                if !th.is_empty() { yield StreamEvent::ThinkingDelta(th); }
                            } else {
                                yield StreamEvent::TextDelta(text.to_string());
                            }
                        }
                    }

                    // Thinking delta (o3/reasoning models)
                    if let Some(think) = delta.get("reasoning_content").and_then(|v| v.as_str()) {
                        if !think.is_empty() {
                            yield StreamEvent::ThinkingDelta(think.to_string());
                        }
                    }

                    // Tool call deltas. Buffer each delta against its index's
                    // state via a helper (one `entry()` borrow per delta, no
                    // re-fetch across yields); the loop just drains the events
                    // it returns, preserving emit order.
                    if let Some(tcs) = delta.get("tool_calls").and_then(|v| v.as_array()) {
                        for tc in tcs {
                            let index = tc.get("index").and_then(Value::as_u64).unwrap_or(0);
                            let id = tc.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string();
                            let name = tc["function"].get("name").and_then(|v| v.as_str()).unwrap_or("").to_string();
                            let args_frag = tc["function"].get("arguments").and_then(|v| v.as_str()).unwrap_or("").to_string();

                            let entry = tc_index_map.entry(index).or_insert_with(|| TcState { id: None, pending: String::new() });
                            for ev in buffer_tool_call_delta(entry, id, name, args_frag) {
                                yield ev;
                            }
                        }
                    }

                    // finish_reason: tool_calls → emit ToolCallEnd for all accumulated.
                    // Reuse the already-parsed typed `finish_reason` (captured at the
                    // top of the chunk) rather than re-matching the raw string.
                    if finish_reason == Some(StopReason::ToolUse) {
                        tool_calls_terminated = true;
                        for state in tc_index_map.values() {
                            if let Some(id) = &state.id {
                                yield StreamEvent::ToolCallEnd { id: id.clone() };
                            }
                        }
                    }
                }
            }

            // A tool call was started but the stream ended before the model
            // signalled `finish_reason: "tool_calls"`. The accumulated
            // arguments are truncated; emitting them would dispatch a tool
            // with fabricated/partial input. Fail the stream instead (CR3).
            if !tc_index_map.is_empty() && !tool_calls_terminated {
                Err(ModelError::stream(
                    StreamErrorKind::Truncated,
                    "model stream ended before finishing its tool call(s); arguments truncated",
                    false,
                ))?;
            }

            // Stream ended — flush any bytes the active splitter held back
            // waiting on a possible-tag completion.
            if let Some(splitter) = &mut think_split {
                let (t, th) = splitter.finish();
                if !t.is_empty() { yield StreamEvent::TextDelta(t); }
                if !th.is_empty() { yield StreamEvent::ThinkingDelta(th); }
            }
            yield StreamEvent::Done {
                usage: final_usage,
                stop: finish_reason.clone()
            };
        };

        Box::pin(stream)
    }
}
