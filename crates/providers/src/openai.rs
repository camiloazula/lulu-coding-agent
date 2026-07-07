use model::{Message, ModelError, ModelSettings, Part, Provider, Role, ToolDef};
use reqwest::Client;
use secrecy::{ExposeSecret, SecretString};
use serde_json::{json, Value};

/// The reasoning-effort values `OpenAI`'s `reasoning_effort` accepts, in display
/// order (per the reasoning guide) — the single source for both
/// [`OpenAIModel::effort_levels`] and the `/thinking` picker. "off" (omit the
/// param entirely) is the universal lulu state and is distinct from `OpenAI`'s
/// own `none` value (which IS sent). Sent verbatim.
pub(crate) const OPENAI_EFFORTS: &[&str] = &["none", "low", "medium", "high", "xhigh"];

mod request;
mod strict_schema;
mod thinking_split;

use request::{
    apply_extra_body, apply_openai_settings, apply_tool_choice, buffer_tool_call_delta,
    terminal_usage, TcState,
};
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

mod model_impl;
#[cfg(test)]
mod tests;
