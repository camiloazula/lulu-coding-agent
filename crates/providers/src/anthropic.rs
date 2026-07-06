use futures::StreamExt;
use serde_json::{json, Value};
use tracing::debug;

use model::{
    BoxStream, CompletionRequest, CompletionResponse, Message, ModelError, ModelSettings, Part,
    Provider, Role, StopReason, StreamErrorKind, StreamEvent, ToolDef, Usage,
};
use secrecy::{ExposeSecret, SecretString};

/// The reasoning-effort values Anthropic's `output_config.effort` accepts, in
/// display order — the single source for both [`AnthropicModel::effort_levels`]
/// and the `/thinking` picker. "off" (omit the param) is universal and not
/// listed here; `xhigh`/`max` are Anthropic-only. Sent verbatim.
pub(crate) const ANTHROPIC_EFFORTS: &[&str] = &["low", "medium", "high", "xhigh", "max"];

pub struct AnthropicModel {
    client: reqwest::Client,
    base_url: String,
    api_key: SecretString,
    model_name: String,
    official_cloud: bool,
    /// Per `provider:model` settings (temperature, `max_tokens`, …), resolved from
    /// config — the single source of truth. Emitted as-is in [`Self::stream`]
    /// (Anthropic-supported subset); an empty bag sends nothing but the required
    /// `max_tokens` wire floor.
    settings: ModelSettings,
}

/// Connection to the Anthropic Messages API (or a compatible endpoint).
/// Owns auth, base URL, and HTTP client. Produces [`AnthropicModel`]
/// handles via [`Self::model`] and exposes [`Self::list_models`].
#[derive(Clone)]
pub struct AnthropicProvider {
    client: reqwest::Client,
    base_url: String,
    api_key: SecretString,
    official_cloud: bool,
}

impl AnthropicProvider {
    /// Connect to the standard `api.anthropic.com` endpoint.
    pub fn anthropic(api_key: impl Into<SecretString>) -> Self {
        Self::with_base_url_and_official_cloud("https://api.anthropic.com", api_key, true)
    }

    /// Connect to a custom endpoint. `base_url` is the host without the
    /// `/v1` suffix; the trailing slash is stripped.
    pub fn with_base_url(base_url: impl Into<String>, api_key: impl Into<SecretString>) -> Self {
        Self::with_base_url_and_official_cloud(base_url, api_key, false)
    }

    pub(crate) fn with_base_url_and_official_cloud(
        base_url: impl Into<String>,
        api_key: impl Into<SecretString>,
        official_cloud: bool,
    ) -> Self {
        Self {
            client: crate::http::build_client(),
            base_url: base_url.into().trim_end_matches('/').to_string(),
            api_key: api_key.into(),
            official_cloud,
        }
    }

    /// Build a [`Model`](model::Model) handle for inference against
    /// the named model.
    pub fn model(&self, model_name: impl Into<String>) -> AnthropicModel {
        AnthropicModel {
            client: self.client.clone(),
            base_url: self.base_url.clone(),
            api_key: self.api_key.clone(),
            model_name: model_name.into(),
            official_cloud: self.official_cloud,
            settings: ModelSettings::default(),
        }
    }

    /// `GET {base_url}/v1/models` — list available Claude models, preserving
    /// any context-window metadata the endpoint advertises.
    pub async fn list_model_infos(&self) -> Result<Vec<crate::ModelInfo>, ModelError> {
        let url = format!("{}/v1/models", self.base_url);
        // Route through the shared retry/backoff wrapper so a transient 429 or
        // 5xx on the model-list endpoint is retried rather than surfaced as an
        // immediate hard failure (M17).
        let raw = crate::http::send_with_retry(|| {
            self.client
                .get(&url)
                .header("x-api-key", self.api_key.expose_secret())
                .header("anthropic-version", "2023-06-01")
                .send()
        })
        .await?;
        let raw = crate::http::ensure_success(raw).await?;
        let value: Value = raw.json().await.map_err(ModelError::Request)?;
        let infos = crate::context_window::parse_model_infos(&value);
        crate::context_window::remember_model_infos(Provider::Anthropic, &self.base_url, &infos);
        Ok(infos)
    }

    /// `GET {base_url}/v1/models` — list available Claude models.
    /// Returns bare model identifiers (the part the agent uses after
    /// `anthropic:`).
    pub async fn list_models(&self) -> Result<Vec<String>, ModelError> {
        Ok(self
            .list_model_infos()
            .await?
            .into_iter()
            .map(|info| info.id)
            .collect())
    }
}

impl AnthropicModel {
    /// Set the [`ModelSettings`] this model sends — the per `provider:model`
    /// config bag, the single source of truth. An empty bag emits nothing beyond
    /// the required `max_tokens` wire floor. Driven from config via `resolve_model`.
    pub fn with_settings(mut self, settings: ModelSettings) -> Self {
        self.settings = settings;
        self
    }

    fn build_messages(&self, msgs: &[Message]) -> (Option<String>, Vec<Value>) {
        let mut system: Option<String> = None;
        let mut out: Vec<Value> = Vec::new();

        for msg in msgs {
            match msg.role {
                Role::System => {
                    let text = msg.text_content();
                    system = Some(match system {
                        Some(s) => format!("{s}\n\n{text}"),
                        None => text,
                    });
                }
                Role::User | Role::Assistant => {
                    let role_str = if msg.role == Role::User {
                        "user"
                    } else {
                        "assistant"
                    };
                    let content = self.parts_to_anthropic_content(&msg.parts);
                    if !content.is_empty() {
                        out.push(json!({ "role": role_str, "content": content }));
                    }
                }
            }
        }
        (system, out)
    }

    fn parts_to_anthropic_content(&self, parts: &[Part]) -> Vec<Value> {
        let mut out = Vec::new();
        for part in parts {
            match part {
                Part::Text { content } if !content.is_empty() => {
                    out.push(json!({ "type": "text", "text": content }));
                }
                Part::Thinking { content, signature } if !signature.is_empty() => {
                    out.push(json!({
                        "type": "thinking",
                        "thinking": content,
                        "signature": signature,
                    }));
                }
                Part::ToolCall { id, name, args } => {
                    out.push(json!({
                        "type": "tool_use",
                        "id": id,
                        "name": name,
                        "input": args,
                    }));
                }
                Part::ToolResult { call_id, content } => {
                    out.push(json!({
                        "type": "tool_result",
                        "tool_use_id": call_id,
                        "content": content,
                    }));
                }
                Part::Image { media_type, data } => {
                    out.push(json!({
                        "type": "image",
                        "source": {
                            "type": "base64",
                            "media_type": media_type,
                            "data": data,
                        }
                    }));
                }
                _ => {}
            }
        }
        out
    }

    fn build_tools(&self, tools: &[ToolDef]) -> Vec<Value> {
        tools
            .iter()
            .map(|t| {
                json!({
                    "name": t.name,
                    "description": t.description,
                    "input_schema": t.parameters,
                })
            })
            .collect()
    }
}

/// Write the Anthropic-supported subset of [`ModelSettings`] onto a request
/// body. Single source of truth: only configured (`Some`) keys are written.
/// `max_tokens` is handled separately by the caller (it's a required wire field
/// that also interacts with the thinking budget). `seed`/penalties are
/// OpenAI-only and intentionally omitted.
fn apply_anthropic_settings(body: &mut Value, settings: &ModelSettings) {
    if let Some(t) = settings.temperature {
        body["temperature"] = json!(t);
    }
    if let Some(p) = settings.top_p {
        body["top_p"] = json!(p);
    }
    if let Some(k) = settings.top_k {
        body["top_k"] = json!(k);
    }
    if let Some(stop) = &settings.stop_sequences {
        if !stop.is_empty() {
            body["stop_sequences"] = json!(stop);
        }
    }
}

/// Emit Anthropic's `tool_choice` when a tool call is forced. `{"type":"any"}` =
/// "must use a tool"; only with tools present, and `Auto` omits it (the default).
fn apply_tool_choice(body: &mut Value, choice: model::ToolChoice, has_tools: bool) {
    if has_tools && choice == model::ToolChoice::Required {
        body["tool_choice"] = json!({ "type": "any" });
    }
}

fn parse_anthropic_usage(usage: &Value) -> Usage {
    let native_input = crate::http::u64_to_u32(
        usage
            .get("input_tokens")
            .and_then(Value::as_u64)
            .unwrap_or(0),
    );
    let cache_read_tokens = crate::http::u64_to_u32(
        usage
            .get("cache_read_input_tokens")
            .and_then(Value::as_u64)
            .unwrap_or(0),
    );
    let cache_creation_tokens = crate::http::u64_to_u32(
        usage
            .get("cache_creation_input_tokens")
            .and_then(Value::as_u64)
            .unwrap_or(0),
    );
    let output_tokens = crate::http::u64_to_u32(
        usage
            .get("output_tokens")
            .and_then(Value::as_u64)
            .unwrap_or(0),
    );
    Usage {
        input_tokens: native_input
            .saturating_add(cache_read_tokens)
            .saturating_add(cache_creation_tokens),
        output_tokens,
        cache_read_tokens,
        cache_creation_tokens,
    }
}

fn has_prompt_usage(usage: &Usage) -> bool {
    usage.input_tokens > 0 || usage.cache_read_tokens > 0 || usage.cache_creation_tokens > 0
}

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

#[cfg(test)]
mod settings_tests {
    use super::*;
    use model::Model;

    #[test]
    fn empty_settings_emit_nothing() {
        let mut body = json!({});
        apply_anthropic_settings(&mut body, &ModelSettings::default());
        assert_eq!(body, json!({}));
    }

    #[test]
    fn emits_anthropic_subset_not_openai_only_knobs() {
        let s = ModelSettings {
            temperature: Some(0.2),
            top_p: Some(0.8),
            top_k: Some(40),
            stop_sequences: Some(vec!["STOP".into()]),
            // OpenAI-only — must NOT reach the Anthropic body:
            seed: Some(7),
            presence_penalty: Some(0.5),
            frequency_penalty: Some(0.5),
            max_tokens: Some(123),
            context_window: Some(456), // config-only, never on the wire
        };
        let mut body = json!({});
        apply_anthropic_settings(&mut body, &s);
        assert_eq!(body["temperature"], json!(0.2));
        assert_eq!(body["top_p"], json!(0.8));
        assert_eq!(body["top_k"], json!(40));
        assert_eq!(body["stop_sequences"], json!(["STOP"]));
        assert!(body.get("seed").is_none(), "seed is OpenAI-only");
        assert!(body.get("presence_penalty").is_none());
        assert!(body.get("frequency_penalty").is_none());
        // max_tokens is applied by the caller (wire floor + thinking interplay),
        // not by this helper.
        assert!(body.get("max_tokens").is_none());
        assert!(
            body.get("context_window").is_none(),
            "context_window is config-only — never sent on the wire"
        );
    }

    #[test]
    fn tool_choice_required_emits_any_only_with_tools() {
        let mut body = json!({});
        apply_tool_choice(&mut body, model::ToolChoice::Required, true);
        assert_eq!(body["tool_choice"], json!({ "type": "any" }));
        // Auto omits it (Anthropic's default)
        let mut auto = json!({});
        apply_tool_choice(&mut auto, model::ToolChoice::Auto, true);
        assert!(auto.get("tool_choice").is_none());
        // Required with no tools omits it
        let mut no_tools = json!({});
        apply_tool_choice(&mut no_tools, model::ToolChoice::Required, false);
        assert!(no_tools.get("tool_choice").is_none());
    }

    #[tokio::test]
    async fn stream_emits_done_after_message_delta_without_usage_counts() {
        let body = concat!(
            "data: {\"type\":\"message_start\",\"message\":{\"usage\":{\"input_tokens\":7}}}\n\n",
            "data: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"text\"}}\n\n",
            "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"hi\"}}\n\n",
            "data: {\"type\":\"content_block_stop\",\"index\":0}\n\n",
            "data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\"},\"usage\":{}}\n\n",
        );
        let base_url = crate::http::serve_sse_once(body).await;
        let model = AnthropicProvider::with_base_url(base_url, "k").model("m");
        let req = CompletionRequest {
            messages: vec![Message::user("hi")],
            tools: Vec::new(),
            thinking: None,
            max_tokens: None,
            tool_choice: model::ToolChoice::Auto,
        };

        let events: Vec<StreamEvent> = model
            .stream(req)
            .map(|event| event.expect("stream event"))
            .collect()
            .await;
        assert!(events.iter().any(|event| matches!(
            event,
            StreamEvent::UsageUpdate {
                input: 7,
                output: 0
            }
        )));
        assert!(events
            .iter()
            .any(|event| matches!(event, StreamEvent::TextDelta(text) if text == "hi")));
        assert!(matches!(
            events.last(),
            Some(StreamEvent::Done {
                usage,
                stop: Some(StopReason::EndTurn)
            }) if usage.input_tokens == 7 && usage.output_tokens == 0
        ));
    }

    #[tokio::test]
    async fn usage_includes_anthropic_cache_tokens_and_keeps_breakdown() {
        let body = concat!(
            "data: {\"type\":\"message_start\",\"message\":{\"usage\":{\"input_tokens\":7,\"cache_read_input_tokens\":11,\"cache_creation_input_tokens\":13}}}\n\n",
            "data: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"text\"}}\n\n",
            "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"hi\"}}\n\n",
            "data: {\"type\":\"content_block_stop\",\"index\":0}\n\n",
            "data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\"},\"usage\":{\"output_tokens\":2}}\n\n",
        );
        let base_url = crate::http::serve_sse_once(body).await;
        let model = AnthropicProvider::with_base_url(base_url, "k").model("m");
        let req = CompletionRequest {
            messages: vec![Message::user("hi")],
            tools: Vec::new(),
            thinking: None,
            max_tokens: None,
            tool_choice: model::ToolChoice::Auto,
        };

        let events: Vec<StreamEvent> = model
            .stream(req)
            .map(|event| event.expect("stream event"))
            .collect()
            .await;

        assert!(events.iter().any(|event| matches!(
            event,
            StreamEvent::UsageUpdate {
                input: 31,
                output: 0
            }
        )));
        assert!(matches!(
            events.last(),
            Some(StreamEvent::Done {
                usage,
                stop: Some(StopReason::EndTurn)
            }) if usage.input_tokens == 31
                && usage.output_tokens == 2
                && usage.cache_read_tokens == 11
                && usage.cache_creation_tokens == 13
        ));
    }

    #[tokio::test]
    async fn invalid_thinking_effort_fails_before_http() {
        let model = AnthropicProvider::with_base_url("http://127.0.0.1:9", "k").model("m");
        let req = CompletionRequest {
            messages: vec![Message::user("hi")],
            tools: Vec::new(),
            thinking: Some("turbo".into()),
            max_tokens: None,
            tool_choice: model::ToolChoice::Auto,
        };

        let mut stream = model.stream(req);
        let err = stream
            .next()
            .await
            .expect("stream should emit preflight error")
            .expect_err("invalid effort should fail");
        assert!(matches!(&err, ModelError::InvalidRequest { status: 0, .. }));
        let message = err.to_string();
        assert!(message.contains("turbo"), "{message}");
        assert!(
            message.contains("low, medium, high, xhigh, max"),
            "{message}"
        );
    }

    async fn captured_system_block(official_cloud: bool, url_suffix: &str) -> Value {
        let body = concat!(
            "data: {\"type\":\"message_start\",\"message\":{\"usage\":{\"input_tokens\":7}}}\n\n",
            "data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\"},\"usage\":{}}\n\n",
        );
        let (base_url, request_body) = crate::http::serve_sse_once_capturing_request(body).await;
        let model = AnthropicProvider::with_base_url_and_official_cloud(
            format!("{base_url}{url_suffix}"),
            "k",
            official_cloud,
        )
        .model("m");
        let req = CompletionRequest {
            messages: vec![Message::system("system prompt"), Message::user("hi")],
            tools: Vec::new(),
            thinking: None,
            max_tokens: None,
            tool_choice: model::ToolChoice::Auto,
        };

        let events: Vec<StreamEvent> = model
            .stream(req)
            .map(|event| event.expect("stream event"))
            .collect()
            .await;
        assert!(matches!(
            events.last(),
            Some(StreamEvent::Done {
                stop: Some(StopReason::EndTurn),
                ..
            })
        ));
        let body: Value = serde_json::from_str(&request_body.await.expect("captured request body"))
            .expect("json request body");
        body["system"][0].clone()
    }

    #[tokio::test]
    async fn official_cloud_fact_controls_cache_control_not_url_substring() {
        let official = captured_system_block(true, "").await;
        assert_eq!(official["cache_control"], json!({ "type": "ephemeral" }));

        let custom_with_old_substring =
            captured_system_block(false, "/api.anthropic.com-compatible").await;
        assert!(
            custom_with_old_substring.get("cache_control").is_none(),
            "custom/proxy endpoints must not be treated as official cloud just because the URL contains the old substring"
        );
    }
}
