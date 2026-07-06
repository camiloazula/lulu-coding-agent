use futures::StreamExt;
use reqwest::Client;
use serde_json::{json, Value};
use tracing::debug;

use model::{
    BoxStream, CompletionRequest, CompletionResponse, Message, ModelError, ModelSettings, Part,
    Provider, Role, StopReason, StreamErrorKind, StreamEvent, ToolDef, Usage,
};
use secrecy::{ExposeSecret, SecretString};

/// The reasoning-effort values `OpenAI`'s `reasoning_effort` accepts, in display
/// order (per the reasoning guide) — the single source for both
/// [`OpenAIModel::effort_levels`] and the `/thinking` picker. "off" (omit the
/// param entirely) is the universal lulu state and is distinct from `OpenAI`'s
/// own `none` value (which IS sent). Sent verbatim.
pub(crate) const OPENAI_EFFORTS: &[&str] = &["none", "low", "medium", "high", "xhigh"];

mod strict_schema;
mod thinking_split;

use strict_schema::strictify_schema;
use thinking_split::ThinkingSplit;

pub struct OpenAIModel {
    client: Client,
    base_url: String,
    api_key: SecretString,
    model_name: String,
    official_cloud: bool,
    strict_tools: bool,
    /// Per `provider:model` settings (temperature, `max_tokens`, …), resolved from
    /// config — the single source of truth. Emitted as-is in [`Self::stream`];
    /// an empty bag sends nothing.
    settings: ModelSettings,
    /// Extra request-body fields merged verbatim into each request (config's
    /// `providers.openai.extra_body`). Empty by default. The reach for local
    /// grammar/guided-decoding knobs; user keys override computed body fields.
    extra_body: serde_json::Map<String, Value>,
}

/// Connection to an OpenAI-compatible endpoint. Owns the auth, base
/// URL, and HTTP client. Produces [`OpenAIModel`] handles for specific
/// model names via [`Self::model`], and exposes the provider-level
/// [`Self::list_models`] API.
#[derive(Clone)]
pub struct OpenAIProvider {
    client: Client,
    base_url: String,
    api_key: SecretString,
    official_cloud: bool,
}

impl OpenAIProvider {
    /// Connect to the standard `api.openai.com` endpoint.
    pub fn openai(api_key: impl Into<SecretString>) -> Self {
        Self::with_base_url_and_official_cloud("https://api.openai.com/v1", api_key, true)
    }

    /// Connect to a custom OpenAI-compatible endpoint (a self-hosted server or
    /// an enterprise proxy). `base_url` should include the `/v1` suffix;
    /// trailing slash is stripped.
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
    pub fn model(&self, model_name: impl Into<String>) -> OpenAIModel {
        OpenAIModel {
            client: self.client.clone(),
            base_url: self.base_url.clone(),
            api_key: self.api_key.clone(),
            model_name: model_name.into(),
            official_cloud: self.official_cloud,
            strict_tools: true,
            settings: ModelSettings::default(),
            extra_body: serde_json::Map::new(),
        }
    }

    /// `GET {base_url}/models` — list every model the endpoint advertises,
    /// preserving any context-window metadata present on each item.
    pub async fn list_model_infos(&self) -> Result<Vec<crate::ModelInfo>, ModelError> {
        let url = format!("{}/models", self.base_url);
        // Route through the shared retry/backoff wrapper so a transient 429 or
        // 5xx on the model-list endpoint is retried rather than surfaced as an
        // immediate hard failure (M17).
        let raw = crate::http::send_with_retry(|| {
            self.client
                .get(&url)
                .bearer_auth(self.api_key.expose_secret())
                .send()
        })
        .await?;
        let raw = crate::http::ensure_success(raw).await?;
        let value: Value = raw.json().await.map_err(ModelError::Request)?;
        let mut infos = crate::context_window::parse_model_infos(&value);
        if should_probe_native_metadata(&self.base_url)
            && infos.iter().any(|info| info.context_window.is_none())
        {
            let default_id = (infos.len() == 1).then(|| infos[0].id.as_str());
            if let Ok(native_infos) = self.list_native_model_infos(default_id).await {
                merge_context_windows(&mut infos, native_infos);
            }
        }
        crate::context_window::remember_model_infos(Provider::OpenAi, &self.base_url, &infos);
        Ok(infos)
    }

    /// `GET {base_url}/models` — list every model the endpoint
    /// advertises. Returns bare model identifiers (the part the agent
    /// uses after `openai:`).
    pub async fn list_models(&self) -> Result<Vec<String>, ModelError> {
        Ok(self
            .list_model_infos()
            .await?
            .into_iter()
            .map(|info| info.id)
            .collect())
    }

    async fn list_native_model_infos(
        &self,
        default_id: Option<&str>,
    ) -> Result<Vec<crate::ModelInfo>, ModelError> {
        let native_base = self
            .base_url
            .strip_suffix("/v1")
            .unwrap_or(&self.base_url)
            .trim_end_matches('/');

        let mut infos = Vec::new();
        for path in ["api/tags", "api/v1/models", "api/v0/models", "props"] {
            let url = format!("{native_base}/{path}");
            if let Ok(mut discovered) = self.fetch_native_model_infos(&url, default_id).await {
                infos.append(&mut discovered);
            }
        }
        Ok(infos)
    }

    async fn fetch_native_model_infos(
        &self,
        url: &str,
        default_id: Option<&str>,
    ) -> Result<Vec<crate::ModelInfo>, ModelError> {
        let raw = crate::http::send_with_retry(|| {
            self.client
                .get(url)
                .bearer_auth(self.api_key.expose_secret())
                .send()
        })
        .await?;
        let raw = crate::http::ensure_success(raw).await?;
        let value: Value = raw.json().await.map_err(ModelError::Request)?;
        let infos = match default_id {
            Some(id) => crate::context_window::parse_model_infos_with_default_id(&value, id),
            None => crate::context_window::parse_model_infos(&value),
        };
        Ok(infos)
    }
}

fn should_probe_native_metadata(base_url: &str) -> bool {
    let lower = base_url.to_ascii_lowercase();
    lower.starts_with("http://localhost")
        || lower.starts_with("http://127.")
        || lower.starts_with("http://[::1]")
        || lower.starts_with("http://0.0.0.0")
        || lower.starts_with("https://localhost")
        || lower.starts_with("https://127.")
        || lower.starts_with("https://[::1]")
        || lower.starts_with("https://0.0.0.0")
}

fn merge_context_windows(base: &mut [crate::ModelInfo], discovered: Vec<crate::ModelInfo>) {
    for info in base {
        if info.context_window.is_some() {
            continue;
        }
        info.context_window = discovered
            .iter()
            .find(|other| other.id == info.id)
            .and_then(|other| other.context_window);
    }
}

impl OpenAIModel {
    /// Set `OpenAI`'s strict-tools schema mode. When on, each tool carries
    /// `strict: true` so the endpoint constrains arguments to the schema (the
    /// big win for weak local models); when off, the flag is dropped (some
    /// compatible endpoints don't support it). Driven per-provider by the
    /// `constrain_tools` config flag via `resolve_model`.
    pub fn with_strict_tools(mut self, on: bool) -> Self {
        self.strict_tools = on;
        self
    }

    /// Disable strict-tools schema mode. Shorthand for
    /// `with_strict_tools(false)`.
    pub fn without_strict_tools(self) -> Self {
        self.with_strict_tools(false)
    }

    /// Set extra request-body fields merged verbatim into each request (config's
    /// `providers.openai.extra_body`) — the reach for a local server's
    /// grammar/guided-decoding knobs. Empty = nothing added. Driven per-provider
    /// from config via `resolve_model`.
    #[must_use]
    pub fn with_extra_body(mut self, extra: serde_json::Map<String, Value>) -> Self {
        self.extra_body = extra;
        self
    }

    /// Set the [`ModelSettings`] this model sends — the per `provider:model`
    /// config bag, the single source of truth. An empty bag emits nothing.
    /// Driven from config via `resolve_model`.
    pub fn with_settings(mut self, settings: ModelSettings) -> Self {
        self.settings = settings;
        self
    }

    fn build_messages(&self, msgs: &[Message], thinking_active: bool) -> Vec<Value> {
        let mut out = Vec::new();
        for msg in msgs {
            let role = match msg.role {
                Role::System => "system",
                Role::User => "user",
                Role::Assistant => "assistant",
            };

            // Collect tool results separately (OpenAI wants them as role=tool messages)
            let tool_results: Vec<&Part> = msg
                .parts
                .iter()
                .filter(|p| matches!(p, Part::ToolResult { .. }))
                .collect();
            let other_parts: Vec<&Part> = msg
                .parts
                .iter()
                .filter(|p| !matches!(p, Part::ToolResult { .. }))
                .collect();

            // Tool result parts become separate "tool" role messages
            for part in &tool_results {
                if let Part::ToolResult { call_id, content } = part {
                    out.push(
                        json!({ "role": "tool", "tool_call_id": call_id, "content": content }),
                    );
                }
            }

            if other_parts.is_empty() {
                continue;
            }

            let mut content_parts: Vec<Value> = Vec::new();
            let mut tool_calls: Vec<Value> = Vec::new();

            for part in &other_parts {
                match part {
                    Part::Text { content } => {
                        content_parts.push(json!({ "type": "text", "text": content }));
                    }
                    Part::Thinking { content, .. } => {
                        let text = if thinking_active {
                            // OpenAI doesn't have a thinking part. While
                            // thinking is active, keep the historical wrapper
                            // so echoed reasoning can be split back out of
                            // streamed text.
                            format!("<thinking>{content}</thinking>")
                        } else {
                            content.to_string()
                        };
                        content_parts.push(json!({ "type": "text", "text": text }));
                    }
                    Part::ToolCall { id, name, args } => {
                        tool_calls.push(json!({
                            "id": id,
                            "type": "function",
                            "function": { "name": name, "arguments": args.to_string() }
                        }));
                    }
                    Part::Image { media_type, data } => {
                        content_parts.push(json!({
                            "type": "image_url",
                            "image_url": { "url": format!("data:{media_type};base64,{data}") }
                        }));
                    }
                    Part::ToolResult { .. } => {} // handled above
                }
            }

            let mut msg_obj = json!({ "role": role });
            if !content_parts.is_empty() {
                // Flatten to string if single text part for simpler messages
                if content_parts.len() == 1 {
                    if let Some(text) = content_parts[0].get("text") {
                        msg_obj["content"] = text.clone();
                    } else {
                        msg_obj["content"] = Value::Array(content_parts);
                    }
                } else {
                    msg_obj["content"] = Value::Array(content_parts);
                }
            }
            if !tool_calls.is_empty() {
                msg_obj["tool_calls"] = Value::Array(tool_calls);
            }
            out.push(msg_obj);
        }
        out
    }

    fn build_tools(&self, tools: &[ToolDef]) -> Vec<Value> {
        tools
            .iter()
            .map(|t| {
                let mut parameters = t.parameters.clone();
                // Strict mode demands a schema that declares `additionalProperties:
                // false` and lists EVERY property in `required`. schemars emits
                // optional fields by omitting them from `required`, which strict
                // rejects with a 400 — exactly when a weak-model user enables it.
                // Rewrite the schema to conform before sending.
                if self.strict_tools {
                    strictify_schema(&mut parameters);
                }
                let mut func = json!({
                    "name": t.name,
                    "description": t.description,
                    "parameters": parameters,
                });
                if self.strict_tools {
                    func["strict"] = Value::Bool(true);
                }
                json!({ "type": "function", "function": func })
            })
            .collect()
    }
}

/// The terminal usage object of a streaming chunk, if this chunk carries one.
///
/// Load-bearing. With `stream_options.include_usage` (which lulu always sends),
/// `OpenAI`'s OWN documented behavior is `"usage": null` on every intermediate
/// chunk, with the real token counts only on a final chunk that has an empty
/// `choices: []`. NVIDIA NIM / vLLM / etc. follow the same convention. A bare
/// `get("usage")` returns `Some(Value::Null)` for that explicit null, so treating
/// "key present" as "terminal chunk" emits a premature `Done` and skips
/// `delta.content` on every content chunk — dropping the whole answer (H13). This
/// hit `OpenAI` proper too, not just compatible servers; it was just never
/// exercised. Only a non-null value is the real end-of-stream usage. (`get`
/// returning `None` for an omitted key is also handled — also not terminal.)
fn terminal_usage(chunk: &Value) -> Option<&Value> {
    chunk.get("usage").filter(|u| !u.is_null())
}

/// Write the OpenAI-supported subset of [`ModelSettings`] onto a request body.
/// Single source of truth: only configured (`Some`) keys are written — an empty
/// bag adds nothing. `top_k` is Anthropic-only and intentionally omitted.
/// `req_max_tokens` (a per-request override, if any) wins over the bag's value.
fn apply_openai_settings(body: &mut Value, settings: &ModelSettings, req_max_tokens: Option<u32>) {
    if let Some(t) = settings.temperature {
        body["temperature"] = json!(t);
    }
    if let Some(m) = req_max_tokens.or(settings.max_tokens) {
        body["max_tokens"] = json!(m);
    }
    if let Some(p) = settings.top_p {
        body["top_p"] = json!(p);
    }
    if let Some(s) = settings.seed {
        body["seed"] = json!(s);
    }
    if let Some(p) = settings.presence_penalty {
        body["presence_penalty"] = json!(p);
    }
    if let Some(f) = settings.frequency_penalty {
        body["frequency_penalty"] = json!(f);
    }
    if let Some(stop) = &settings.stop_sequences {
        if !stop.is_empty() {
            body["stop"] = json!(stop);
        }
    }
}

/// Emit `OpenAI`'s `tool_choice` when a tool call is forced. Only with tools
/// present (a `"required"` choice with no tools 400s); `Auto` omits it entirely.
fn apply_tool_choice(body: &mut Value, choice: model::ToolChoice, has_tools: bool) {
    if has_tools && choice == model::ToolChoice::Required {
        body["tool_choice"] = json!("required");
    }
}

/// Merge configured `extra_body` fields onto a request body (verbatim). Called
/// last in request assembly so a user's escape-hatch values override lulu's
/// computed fields. The `body` must be a JSON object (it always is here).
fn apply_extra_body(body: &mut Value, extra: &serde_json::Map<String, Value>) {
    if let Some(obj) = body.as_object_mut() {
        for (k, v) in extra {
            obj.insert(k.clone(), v.clone());
        }
    }
}

/// Per-index tool-call state: the assigned id (once the model sends it) and any
/// argument fragments that arrived before it. `OpenAI` usually sends id+name
/// first, but a fragment can land before the id; buffering here means we never
/// drop those (H12).
struct TcState {
    id: Option<String>,
    pending: String,
}

/// Fold one streamed tool-call delta into its index's [`TcState`] and return the
/// [`StreamEvent`]s to emit, in order. Taking the already-fetched entry (one
/// `entry()` borrow at the call site) keeps the borrow from being released and
/// re-fetched across `yield`s, collapsing the prior three same-key lookups into
/// one. Behavior is identical to the inline version: announce the call (and
/// flush any early-buffered args) the first time the id is known, then forward
/// each non-empty fragment — buffering it instead if the id hasn't arrived yet.
fn buffer_tool_call_delta(
    entry: &mut TcState,
    id: String,
    name: String,
    args_frag: String,
) -> Vec<StreamEvent> {
    let mut events = Vec::new();

    // First time we learn the id: announce the call, then flush any
    // fragments that arrived early.
    if entry.id.is_none() && !id.is_empty() && !name.is_empty() {
        entry.id = Some(id.clone());
        events.push(StreamEvent::ToolCallStart {
            id: id.clone(),
            name,
        });
        if !entry.pending.is_empty() {
            let buffered = std::mem::take(&mut entry.pending);
            events.push(StreamEvent::ToolCallArgsDelta {
                id,
                fragment: buffered,
            });
        }
    }

    if !args_frag.is_empty() {
        match &entry.id {
            // id known → forward immediately
            Some(tc_id) => events.push(StreamEvent::ToolCallArgsDelta {
                id: tc_id.clone(),
                fragment: args_frag,
            }),
            // id not yet seen → buffer until it is
            None => entry.pending.push_str(&args_frag),
        }
    }

    events
}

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

#[cfg(test)]
mod terminal_usage_tests {
    use super::*;
    use model::Model;

    #[test]
    fn usage_key_absent_is_not_terminal() {
        // OpenAI's content chunks omit `usage` entirely → keep parsing content.
        let chunk = serde_json::json!({"choices":[{"delta":{"content":"hi"}}]});
        assert!(terminal_usage(&chunk).is_none());
    }

    #[test]
    fn explicit_null_usage_is_not_terminal() {
        // NVIDIA NIM / vLLM send `"usage": null` on EVERY content chunk; this
        // must NOT be mistaken for the end-of-stream usage chunk (H13) — doing
        // so dropped the entire answer.
        let chunk = serde_json::json!({"choices":[{"delta":{"content":"hi"}}],"usage":null});
        assert!(terminal_usage(&chunk).is_none());
    }

    #[test]
    fn real_usage_object_is_terminal() {
        let chunk =
            serde_json::json!({"choices":[],"usage":{"prompt_tokens":5,"completion_tokens":3}});
        let usage = terminal_usage(&chunk).expect("non-null usage is terminal");
        assert_eq!(
            usage.get("completion_tokens").and_then(Value::as_u64),
            Some(3)
        );
    }

    #[tokio::test]
    async fn stream_emits_done_after_normal_close_without_usage_chunk() {
        let body = concat!(
            "data: {\"choices\":[{\"delta\":{\"content\":\"hi\"},\"finish_reason\":null}]}\n\n",
            "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"length\"}]}\n\n",
            "data: [DONE]\n\n",
        );
        let base_url = crate::http::serve_sse_once(body).await;
        let model = OpenAIProvider::with_base_url(base_url, "k").model("m");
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
        assert!(matches!(&events[0], StreamEvent::TextDelta(text) if text == "hi"));
        assert!(matches!(
            events.last(),
            Some(StreamEvent::Done {
                usage,
                stop: Some(StopReason::MaxTokens)
            }) if usage.input_tokens == 0 && usage.output_tokens == 0
        ));
    }

    #[tokio::test]
    async fn thinking_tags_are_plain_text_when_thinking_inactive() {
        let body = concat!(
            "data: {\"choices\":[{\"delta\":{\"content\":\"a<thinking>b</thinking>c\"},\"finish_reason\":null}]}\n\n",
            "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n",
            "data: [DONE]\n\n",
        );
        let base_url = crate::http::serve_sse_once(body).await;
        let model = OpenAIProvider::with_base_url(base_url, "k").model("m");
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

        assert!(matches!(
            &events[0],
            StreamEvent::TextDelta(text) if text == "a<thinking>b</thinking>c"
        ));
        assert!(!events
            .iter()
            .any(|event| matches!(event, StreamEvent::ThinkingDelta(_))));
    }

    #[tokio::test]
    async fn thinking_tags_split_when_thinking_active() {
        let body = concat!(
            "data: {\"choices\":[{\"delta\":{\"content\":\"a<thinking>b</thinking>c\"},\"finish_reason\":null}]}\n\n",
            "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n",
            "data: [DONE]\n\n",
        );
        let base_url = crate::http::serve_sse_once(body).await;
        let model = OpenAIProvider::with_base_url(base_url, "k").model("m");
        let req = CompletionRequest {
            messages: vec![Message::user("hi")],
            tools: Vec::new(),
            thinking: Some("low".into()),
            max_tokens: None,
            tool_choice: model::ToolChoice::Auto,
        };

        let events: Vec<StreamEvent> = model
            .stream(req)
            .map(|event| event.expect("stream event"))
            .collect()
            .await;

        assert!(matches!(&events[0], StreamEvent::TextDelta(text) if text == "ac"));
        assert!(matches!(&events[1], StreamEvent::ThinkingDelta(text) if text == "b"));
    }

    #[test]
    fn thinking_replay_wrapper_is_gated_on_active_thinking() {
        let model = OpenAIProvider::with_base_url("http://127.0.0.1:9/v1", "k").model("m");
        let msgs = vec![Message {
            role: Role::Assistant,
            parts: vec![Part::Thinking {
                content: "reason".into(),
                signature: String::new(),
            }],
        }];

        let inactive = model.build_messages(&msgs, false);
        assert_eq!(inactive[0]["content"], "reason");

        let active = model.build_messages(&msgs, true);
        assert_eq!(active[0]["content"], "<thinking>reason</thinking>");
    }
}

#[cfg(test)]
mod official_cloud_tests {
    use super::*;
    use futures::StreamExt;
    use model::Model;

    #[test]
    fn context_window_uses_official_cloud_fact_not_url_substring() {
        let custom_with_old_substring = OpenAIProvider::with_base_url_and_official_cloud(
            "http://api.openai.com.local/v1",
            "k",
            false,
        )
        .model("gpt-5-mini");
        assert_eq!(custom_with_old_substring.context_window_tokens(), 4096);

        let official_without_old_substring =
            OpenAIProvider::with_base_url_and_official_cloud("http://localhost/v1", "k", true)
                .model("gpt-5-mini");
        assert_eq!(
            official_without_old_substring.context_window_tokens(),
            1_000_000
        );
    }

    #[tokio::test]
    async fn invalid_thinking_effort_fails_before_http() {
        let model = OpenAIProvider::with_base_url("http://127.0.0.1:9/v1", "k").model("m");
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
            message.contains("none, low, medium, high, xhigh"),
            "{message}"
        );
    }
}

#[cfg(test)]
mod strict_tools_tests {
    use super::*;
    use model::ToolDef;

    fn sample_tool() -> ToolDef {
        ToolDef::new(
            "do_it",
            "does it",
            serde_json::json!({"type":"object","properties":{}}),
        )
    }

    #[test]
    fn strict_on_emits_strict_flag() {
        // Default model() has strict_tools on.
        let m = OpenAIProvider::openai("k").model("m");
        let tools = m.build_tools(&[sample_tool()]);
        assert_eq!(tools[0]["function"]["strict"], serde_json::json!(true));
    }

    #[test]
    fn strict_off_drops_strict_flag() {
        let m = OpenAIProvider::openai("k")
            .model("m")
            .with_strict_tools(false);
        let tools = m.build_tools(&[sample_tool()]);
        assert!(
            tools[0]["function"].get("strict").is_none(),
            "strict flag must be absent when strict_tools is off"
        );
    }

    fn tool_with_optional() -> ToolDef {
        // Mirrors schemars output for a struct with one required + one optional
        // field: the optional is simply omitted from `required`.
        ToolDef::new(
            "search",
            "search",
            serde_json::json!({
                "type": "object",
                "properties": {
                    "pattern": { "type": "string" },
                    "limit": { "type": "integer" },
                },
                "required": ["pattern"],
            }),
        )
    }

    #[test]
    fn strict_schema_requires_all_props_and_forbids_extras() {
        // The ship-blocker fix: under strict, OpenAI 400s unless every property
        // is `required` and `additionalProperties:false` is set.
        let m = OpenAIProvider::openai("k").model("m"); // strict on by default
        let tools = m.build_tools(&[tool_with_optional()]);
        let params = &tools[0]["function"]["parameters"];

        assert_eq!(params["additionalProperties"], serde_json::json!(false));
        let required = params["required"].as_array().unwrap();
        assert!(required.iter().any(|v| v == "pattern"));
        assert!(
            required.iter().any(|v| v == "limit"),
            "previously-optional field must be promoted to required"
        );
        // ...and made nullable so "may be omitted" is preserved as "may be null".
        assert_eq!(
            params["properties"]["limit"]["type"],
            serde_json::json!(["integer", "null"])
        );
    }

    #[test]
    fn strict_off_leaves_schema_untouched() {
        let m = OpenAIProvider::openai("k")
            .model("m")
            .with_strict_tools(false);
        let tools = m.build_tools(&[tool_with_optional()]);
        let params = &tools[0]["function"]["parameters"];
        assert!(params.get("additionalProperties").is_none());
        assert_eq!(params["required"], serde_json::json!(["pattern"]));
    }

    #[test]
    fn strict_strips_default_and_int_format_but_keeps_minimum() {
        // schemars emits `default` for #[serde(default)] fields and integer
        // `format`s — both rejected by strict; `minimum` and supported string
        // formats must survive. Regression for the strict-mode 400 the prior
        // (hand-built) tests couldn't catch because they omitted `default`.
        let tool = ToolDef::new(
            "t",
            "t",
            serde_json::json!({
                "type": "object",
                "properties": {
                    "limit": { "type": "integer", "format": "uint32", "minimum": 0, "default": 10 },
                    "id": { "type": "string", "format": "uuid" },
                },
                "required": ["id"],
            }),
        );
        let m = OpenAIProvider::openai("k").model("m"); // strict on
        let tools = m.build_tools(&[tool]);
        let limit = &tools[0]["function"]["parameters"]["properties"]["limit"];
        assert!(limit.get("default").is_none(), "default must be stripped");
        assert!(
            limit.get("format").is_none(),
            "integer format must be stripped"
        );
        assert_eq!(limit["minimum"], serde_json::json!(0), "minimum kept");
        // A supported string format survives.
        assert_eq!(
            tools[0]["function"]["parameters"]["properties"]["id"]["format"],
            serde_json::json!("uuid")
        );
    }

    #[test]
    fn empty_settings_emit_no_sampling_keys() {
        let mut body = serde_json::json!({});
        apply_openai_settings(&mut body, &ModelSettings::default(), None);
        assert_eq!(body, serde_json::json!({}));
    }

    #[test]
    fn emits_openai_subset_not_anthropic_only_top_k() {
        let s = ModelSettings {
            temperature: Some(0.3),
            max_tokens: Some(1000),
            top_p: Some(0.9),
            seed: Some(7),
            presence_penalty: Some(0.1),
            frequency_penalty: Some(0.2),
            stop_sequences: Some(vec!["X".into()]),
            top_k: Some(40),           // Anthropic-only
            context_window: Some(123), // config-only, never on the wire
        };
        let mut body = serde_json::json!({});
        apply_openai_settings(&mut body, &s, None);
        assert_eq!(body["temperature"], serde_json::json!(0.3));
        assert_eq!(body["max_tokens"], serde_json::json!(1000));
        assert_eq!(body["top_p"], serde_json::json!(0.9));
        assert_eq!(body["seed"], serde_json::json!(7));
        assert_eq!(body["presence_penalty"], serde_json::json!(0.1));
        assert_eq!(body["frequency_penalty"], serde_json::json!(0.2));
        assert_eq!(body["stop"], serde_json::json!(["X"]));
        assert!(body.get("top_k").is_none(), "top_k is Anthropic-only");
        assert!(
            body.get("context_window").is_none(),
            "context_window is config-only — never sent on the wire"
        );
    }

    #[test]
    fn per_request_max_tokens_overrides_settings() {
        let s = ModelSettings {
            max_tokens: Some(100),
            ..ModelSettings::default()
        };
        let mut body = serde_json::json!({});
        apply_openai_settings(&mut body, &s, Some(500));
        assert_eq!(body["max_tokens"], serde_json::json!(500));
    }

    #[test]
    fn extra_body_merges_and_overrides() {
        let mut body = serde_json::json!({ "model": "m", "temperature": 0.2 });
        let extra = serde_json::json!({
            "guided_decoding_backend": "outlines",
            "temperature": 0.0
        })
        .as_object()
        .unwrap()
        .clone();
        apply_extra_body(&mut body, &extra);
        // new field added
        assert_eq!(
            body["guided_decoding_backend"],
            serde_json::json!("outlines")
        );
        // user key overrides lulu's computed field
        assert_eq!(body["temperature"], serde_json::json!(0.0));
        // empty bag is a no-op
        let mut untouched = serde_json::json!({ "model": "m" });
        apply_extra_body(&mut untouched, &serde_json::Map::new());
        assert_eq!(untouched, serde_json::json!({ "model": "m" }));
    }

    #[test]
    fn tool_choice_required_emits_only_with_tools() {
        let mut body = serde_json::json!({});
        apply_tool_choice(&mut body, model::ToolChoice::Required, true);
        assert_eq!(body["tool_choice"], serde_json::json!("required"));
        // Auto omits it
        let mut auto = serde_json::json!({});
        apply_tool_choice(&mut auto, model::ToolChoice::Auto, true);
        assert!(auto.get("tool_choice").is_none());
        // Required with no tools omits it (a required choice with no tools 400s)
        let mut no_tools = serde_json::json!({});
        apply_tool_choice(&mut no_tools, model::ToolChoice::Required, false);
        assert!(no_tools.get("tool_choice").is_none());
    }
}
