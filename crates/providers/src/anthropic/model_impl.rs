use futures::StreamExt;
use secrecy::ExposeSecret;
use serde_json::{json, Value};
use tracing::debug;

use model::{
    BoxStream, CompletionRequest, CompletionResponse, ModelError, ModelSettings, Provider,
    StopReason, StreamErrorKind, StreamEvent, Usage,
};

use super::{
    apply_anthropic_settings, apply_tool_choice, has_prompt_usage, parse_anthropic_usage,
    AnthropicModel, ANTHROPIC_EFFORTS,
};

#[async_trait::async_trait]
impl model::Model for AnthropicModel {
    fn name(&self) -> &str {
        &self.model_name
    }

    fn system(&self) -> &'static str {
        "anthropic"
    }

    fn endpoint(&self) -> &str {
        &self.base_url
    }

    fn context_window_tokens(&self) -> usize {
        // The per-model config window wins when set (single source of truth,
        // edited from `/model` settings); otherwise use discovered metadata or a
        // heuristic.
        if let Some(window) = self.settings.context_window {
            return window;
        }
        if let Some(window) = crate::context_window::cached_context_window(
            Provider::Anthropic,
            &self.base_url,
            &self.model_name,
        ) {
            return window;
        }
        // The `[1m]` suffix is Anthropic's marker for the 1M-token beta
        // (Sonnet 4.5+ and Opus 4.7 expose it). Everything else current
        // is 200k; older 100k models are rare enough we'd rather
        // over-estimate and let the real overflow path catch it.
        let name = self.model_name.to_lowercase();
        if name.contains("[1m]") || name.contains("-1m") {
            1_000_000
        } else {
            200_000
        }
    }

    fn settings(&self) -> ModelSettings {
        self.settings.clone()
    }

    fn effort_levels(&self) -> &'static [&'static str] {
        ANTHROPIC_EFFORTS
    }

    async fn complete(&self, req: CompletionRequest) -> Result<CompletionResponse, ModelError> {
        crate::http::complete_from_stream(self.stream(req)).await
    }

    fn stream(&self, req: CompletionRequest) -> BoxStream {
        let client = self.client.clone();
        let base_url = self.base_url.clone();
        let api_key = self.api_key.clone();
        let model_name = self.model_name.clone();
        let (system, messages) = self.build_messages(&req.messages);
        let tools = self.build_tools(&req.tools);
        let thinking = req.thinking;
        let official_cloud = self.official_cloud;
        let settings = self.settings.clone();
        let req_max_tokens = req.max_tokens;
        let tool_choice = req.tool_choice;

        let stream = async_stream::try_stream! {
            crate::validate_effort("anthropic", thinking.as_deref(), ANTHROPIC_EFFORTS)?;
            // `max_tokens` is REQUIRED by the Anthropic wire API, so fall back to
            // a protocol floor (8192) when neither the request nor config set it.
            // This is the one unavoidable wire requirement, not a tunable default.
            let max_tokens = req_max_tokens.or(settings.max_tokens).unwrap_or(8192);
            let mut body = json!({
                "model": model_name,
                "max_tokens": max_tokens,
                "messages": messages,
                "stream": true,
            });
            apply_anthropic_settings(&mut body, &settings);
            if let Some(sys) = system {
                // System as a cacheable content block: the cache_control
                // breakpoint caches tools + system — the stable prefix that is
                // identical across every agentic-loop iteration. `cache_control`
                // is an Anthropic-cloud feature; a local Anthropic-compatible
                // server may 400 on the unknown field, so only send it to the
                // official endpoint.
                let mut sys_block = json!({ "type": "text", "text": sys });
                if official_cloud {
                    sys_block["cache_control"] = json!({ "type": "ephemeral" });
                }
                body["system"] = json!([sys_block]);
            }
            let has_tools = !tools.is_empty();
            if has_tools {
                body["tools"] = Value::Array(tools);
            }
            apply_tool_choice(&mut body, tool_choice, has_tools);
            // Reasoning effort via Anthropic's `output_config.effort` — the
            // current knob. (The old `thinking: {type:enabled, budget_tokens}` is
            // deprecated and 400s on the newest models, e.g. Opus 4.8.) `None`
            // omits it (reasoning off); the value is Anthropic's own
            // (low/medium/high/xhigh/max), sent verbatim.
            if let Some(effort) = thinking {
                body["output_config"] = json!({ "effort": effort });
            }

            let url = format!("{base_url}/v1/messages");
            let resp = crate::http::send_with_retry(|| {
                client
                    .post(&url)
                    .header("x-api-key", api_key.expose_secret())
                    .header("anthropic-version", "2023-06-01")
                    .header("content-type", "application/json")
                    .json(&body)
                    .send()
            })
            .await?;

            let resp = crate::http::ensure_success(resp).await?;

            // Per-block streaming state keyed by the content-block index, all
            // three facts in one record so the three handler sites read/mutate
            // a single entry instead of three lockstep maps:
            //   `btype` — "text" | "thinking" | "tool_use",
            //   `id`    — the block's id (the tool-call id for `tool_use`),
            //   `open`  — set true for a `tool_use` block opened by
            //             `content_block_start` and cleared by its matching
            //             `content_block_stop`. If the stream ends with any
            //             still open, the model's tool arguments were truncated
            //             mid-flight — surface an error rather than dispatching a
            //             tool with half-formed input (CR3).
            struct BlockState { btype: String, id: String, open: bool }
            let mut blocks: std::collections::HashMap<u64, BlockState> = std::collections::HashMap::new();
            // Anthropic reports prompt-side usage once, in `message_start`,
            // and often does NOT repeat it in `message_delta`. Cache
            // read/creation tokens arrive as separate native fields, so retain
            // the normalized total and the cache breakdown for terminal usage.
            let mut prompt_usage = Usage::default();
            let mut terminal_usage = Usage::default();
            let mut terminal_stop: Option<StopReason> = None;

            // Transport (chunking, idle timeout, UTF-8 line decoding) lives
            // in the shared SSE skeleton; this loop only parses Anthropic's
            // event payloads.
            let data = crate::http::sse_data(resp);
            let mut data = std::pin::pin!(data);

            while let Some(payload) = data.next().await {
                let payload = payload?;
                {
                    let v: Value = match serde_json::from_str(&payload) {
                        Ok(v) => v,
                        Err(e) => { debug!("anthropic sse parse: {e}"); continue; }
                    };

                    let event_type = v.get("type").and_then(|v| v.as_str()).unwrap_or("");

                    match event_type {
                        "content_block_start" => {
                            let index = v["index"].as_u64().unwrap_or(0);
                            let block = &v["content_block"];
                            let btype = block["type"].as_str().unwrap_or("").to_string();
                            let bid   = block.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string();
                            let bname = block.get("name").and_then(|v| v.as_str()).unwrap_or("").to_string();
                            let is_tool = btype == "tool_use";
                            blocks.insert(index, BlockState { btype, id: bid.clone(), open: is_tool });
                            if is_tool {
                                yield StreamEvent::ToolCallStart { id: bid, name: bname };
                            }
                        }
                        "content_block_delta" => {
                            let index = v["index"].as_u64().unwrap_or(0);
                            let delta = &v["delta"];
                            let dtype = delta["type"].as_str().unwrap_or("");
                            match dtype {
                                "text_delta" => {
                                    if let Some(text) = delta["text"].as_str() {
                                        if !text.is_empty() {
                                            yield StreamEvent::TextDelta(text.to_string());
                                        }
                                    }
                                }
                                "thinking_delta" => {
                                    if let Some(think) = delta["thinking"].as_str() {
                                        if !think.is_empty() {
                                            yield StreamEvent::ThinkingDelta(think.to_string());
                                        }
                                    }
                                }
                                "signature_delta" => {
                                    if let Some(sig) = delta["signature"].as_str() {
                                        if !sig.is_empty() {
                                            yield StreamEvent::SignatureDelta(sig.to_string());
                                        }
                                    }
                                }
                                "input_json_delta" => {
                                    if let Some(frag) = delta["partial_json"].as_str() {
                                        if let Some(block) = blocks.get(&index) {
                                            yield StreamEvent::ToolCallArgsDelta {
                                                id: block.id.clone(),
                                                fragment: frag.to_string(),
                                            };
                                        }
                                    }
                                }
                                _ => {}
                            }
                        }
                        "content_block_stop" => {
                            let index = v["index"].as_u64().unwrap_or(0);
                            if let Some(block) = blocks.get_mut(&index) {
                                if block.btype == "tool_use" {
                                    block.open = false;
                                    yield StreamEvent::ToolCallEnd { id: block.id.clone() };
                                }
                            }
                        }
                        "message_start" => {
                            // Anthropic ships `usage.input_tokens` on
                            // the very first event — the UI's "Working"
                            // bar uses this to show live input-token
                            // counts from the start of the stream.
                            if let Some(usage) = v.get("message").and_then(|m| m.get("usage")) {
                                let usage = parse_anthropic_usage(usage);
                                if has_prompt_usage(&usage) {
                                    prompt_usage = usage.clone();
                                    terminal_usage.input_tokens = usage.input_tokens;
                                    terminal_usage.cache_read_tokens = usage.cache_read_tokens;
                                    terminal_usage.cache_creation_tokens =
                                        usage.cache_creation_tokens;
                                    yield StreamEvent::UsageUpdate {
                                        input: usage.input_tokens,
                                        output: 0,
                                    };
                                }
                            }
                        }
                        "message_delta" => {
                            // `message_delta.usage` carries the cumulative
                            // output count but omits `input_tokens`; fall back
                            // to the prompt count captured at `message_start`
                            // so the terminal usage isn't reported as ~0 (M3).
                            let delta_usage = parse_anthropic_usage(&v["usage"]);
                            let prompt_side = if has_prompt_usage(&delta_usage) {
                                delta_usage.clone()
                            } else {
                                prompt_usage.clone()
                            };
                            let inp = prompt_side.input_tokens;
                            let out = delta_usage.output_tokens;
                            // `message_delta` carries the terminal stop_reason.
                            // `"max_tokens"` means the response hit the cap and
                            // was truncated — relayed on `Done` so the agent can
                            // flag it rather than treat it as a clean finish (H7).
                            let stop = v["delta"].get("stop_reason").and_then(Value::as_str).map(|s| match s {
                                "max_tokens" => StopReason::MaxTokens,
                                "tool_use" => StopReason::ToolUse,
                                _ => StopReason::EndTurn,
                            });
                            terminal_usage = Usage {
                                input_tokens: inp,
                                output_tokens: out,
                                cache_read_tokens: prompt_side.cache_read_tokens,
                                cache_creation_tokens: prompt_side.cache_creation_tokens,
                            };
                            terminal_stop = stop;
                            if inp > 0 || out > 0 {
                                // Final cumulative usage for live UI; the
                                // terminal `Done` is emitted once after the
                                // stream closes, even when this frame carries
                                // no usage.
                                yield StreamEvent::UsageUpdate { input: inp, output: out };
                            }
                        }
                        "error" => {
                            Err(crate::http::classify_sse_error_event(&v))?;
                        }
                        _ => {}
                    }
                }
            }

            // A `tool_use` block was opened but never closed before the
            // stream ended; its arguments are truncated. Emitting them would
            // dispatch a tool with partial input. Fail the stream instead (CR3).
            if blocks.values().any(|b| b.open) {
                Err(ModelError::stream(
                    StreamErrorKind::Truncated,
                    "model stream ended before finishing its tool call(s); arguments truncated",
                    false,
                ))?;
            }

            yield StreamEvent::Done { usage: terminal_usage, stop: terminal_stop };
        };

        Box::pin(stream)
    }
}
