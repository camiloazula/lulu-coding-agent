use model::{BackendProtocol, Message, ModelError, ModelSettings, Part, Role, ToolDef, Usage};
use secrecy::{ExposeSecret, SecretString};
use serde_json::{json, Value};

/// The reasoning-effort values Anthropic's `output_config.effort` accepts, in
/// display order — the single source for both [`AnthropicModel::effort_levels`]
/// and the effort picker. Thinking off is a separate setting, not a level;
/// `xhigh`/`max` are Anthropic-only. Sent verbatim.
pub(crate) const ANTHROPIC_EFFORTS: &[&str] = &["low", "medium", "high", "xhigh", "max"];

mod anthropic_stream;

pub struct AnthropicModel {
    client: reqwest::Client,
    base_url: String,
    api_key: Option<SecretString>,
    model_name: String,
    official_cloud: bool,
    /// The configured provider this handle was built for, when it was.
    provider_name: Option<model::ProviderName>,
    /// The OS keyring could not be asked, so a missing key says so.
    keyring_note: Option<&'static str>,
    /// Per `provider:model` settings (temperature, `max_tokens`, …), resolved from
    /// config — the single source of truth. Emitted as-is in [`Self::stream`]
    /// (Anthropic-supported subset); an empty bag sends nothing but the required
    /// `max_tokens` wire floor.
    settings: ModelSettings,
    /// The effort levels the person declared for this provider (config's
    /// `effort_levels`), as for the `OpenAI` backend (#356).
    declared_effort_levels: Vec<String>,
}

/// Connection to the Anthropic Messages API (or a compatible endpoint).
/// Owns auth, base URL, and HTTP client. Produces [`AnthropicModel`]
/// handles via [`Self::model`] and exposes [`Self::list_models`].
#[derive(Clone)]
pub struct AnthropicProvider {
    client: reqwest::Client,
    base_url: String,
    api_key: Option<SecretString>,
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
        Self::with_optional_api_key(base_url, Some(api_key.into()), official_cloud)
    }

    pub(crate) fn with_optional_api_key(
        base_url: impl Into<String>,
        api_key: Option<SecretString>,
        official_cloud: bool,
    ) -> Self {
        Self {
            client: crate::http::build_client(),
            base_url: base_url.into().trim_end_matches('/').to_string(),
            api_key: api_key.filter(|key| !key.expose_secret().is_empty()),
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
            provider_name: None,
            keyring_note: None,
            settings: ModelSettings::default(),
            declared_effort_levels: Vec::new(),
        }
    }

    /// `GET {base_url}/v1/models` — list available Claude models, preserving
    /// any context-window metadata the endpoint advertises.
    pub async fn list_model_infos(&self) -> Result<Vec<crate::ListedModel>, ModelError> {
        if self.official_cloud && self.api_key.is_none() {
            return Err(ModelError::request("no API key configured for anthropic"));
        }
        let url = format!("{}/v1/models", self.base_url);
        // Route through the shared retry/backoff wrapper so a transient 429 or
        // 5xx on the model-list endpoint is retried rather than surfaced as an
        // immediate hard failure (M17).
        let raw = crate::http::send_with_retry(|| {
            crate::engine::adapter::authorize(
                BackendProtocol::Anthropic,
                self.client.get(&url),
                self.api_key.as_ref(),
            )
            .send()
        })
        .await?;
        let raw = crate::http::ensure_success(raw).await?;
        let value: Value = raw.json().await.map_err(crate::http::request_error)?;
        let infos = crate::engine::generic::parse_model_infos(&value);
        crate::context_window::remember_model_infos(
            BackendProtocol::Anthropic,
            &self.base_url,
            &infos,
        );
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
    /// Say which configured provider this handle serves, so per-provider state
    /// (the chosen reasoning effort) follows its name. Driven from config via
    /// `resolve_model`.
    #[must_use]
    pub fn with_provider_name(mut self, provider: model::ProviderName) -> Self {
        self.provider_name = Some(provider);
        self
    }

    /// Say, in the missing-key error, why the OS keyring gave no key
    /// (`Config::keyring_missing_note`): unavailable, or off by choice.
    #[must_use]
    pub fn with_keyring_note(mut self, note: Option<&'static str>) -> Self {
        self.keyring_note = note;
        self
    }

    /// Set the effort levels the person declared for this provider (config's
    /// `effort_levels`). Empty = none declared: a model whose levels lulu cannot
    /// find is then sent no effort.
    #[must_use]
    pub fn with_declared_effort_levels(mut self, levels: Vec<String>) -> Self {
        self.declared_effort_levels = levels;
        self
    }

    /// Set the [`ModelSettings`] this model sends — the per `provider:model`
    /// config bag, the single source of truth. An empty bag emits nothing beyond
    /// the required `max_tokens` wire floor. Driven from config via `resolve_model`.
    pub fn with_settings(mut self, settings: ModelSettings) -> Self {
        self.settings = settings;
        self
    }

    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    fn build_messages(&self, messages: &[Message]) -> (Option<String>, Vec<Value>) {
        let mut system: Option<String> = None;
        let mut out: Vec<Value> = Vec::new();

        for message in messages {
            match message.role {
                Role::System => {
                    let text = message.text_content();
                    system = Some(match system {
                        Some(s) => format!("{s}\n\n{text}"),
                        None => text,
                    });
                }
                Role::User | Role::Assistant => {
                    let role_str = if message.role == Role::User {
                        "user"
                    } else {
                        "assistant"
                    };
                    let mut content = self.parts_to_anthropic_content(&message.parts);
                    // A step that was only unsigned thinking (a local engine's
                    // reply cut off mid-reasoning) encodes to nothing, since
                    // the API takes only signed blocks back. It still takes
                    // its turn, as on the `OpenAI` transport, or the nudge
                    // after it makes two user messages in a row, which chat
                    // templates that demand alternating roles reject.
                    if content.is_empty()
                        && message.role == Role::Assistant
                        && message
                            .parts
                            .iter()
                            .any(|p| matches!(p, Part::Thinking { .. }))
                    {
                        content.push(json!({ "type": "text", "text": model::NO_OUTPUT }));
                    }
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

    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    fn build_tools(&self, tools: &[ToolDef]) -> Vec<Value> {
        tools
            .iter()
            .map(|t| {
                json!({
                    "name": t.name,
                    "description": t.description,
                    "input_schema": model::with_object_properties(t.parameters.clone()),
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
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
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

mod anthropic_model;
#[cfg(test)]
mod stream_tests;
#[cfg(test)]
mod tests;
