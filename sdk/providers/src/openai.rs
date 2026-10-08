use model::{BackendProtocol, Message, ModelError, ModelSettings, ToolDef};
use reqwest::Client;
use secrecy::{ExposeSecret, SecretString};
use serde_json::{json, Value};

/// The reasoning-effort values `OpenAI`'s `reasoning_effort` accepts, in display
/// order (per the reasoning guide) — the single source for both
/// [`OpenAIModel::effort_levels`] and the effort picker. Thinking off is a
/// separate setting, not a level; `OpenAI`'s own `none` is a level and IS sent.
/// Sent verbatim.
pub(crate) const OPENAI_EFFORTS: &[&str] = &["none", "low", "medium", "high", "xhigh"];

pub(crate) mod request;
mod stream_decoder;
mod strict_schema;
pub(crate) mod thinking_split;

use request::{
    apply_extra_body, apply_openai_settings, apply_tool_choice, buffer_tool_call_delta,
    cached_prompt_tokens, chunk_usage, TcState,
};
use strict_schema::strictify_schema;
use thinking_split::ThinkingSplit;

pub struct OpenAIModel {
    client: Client,
    base_url: String,
    api_key: Option<SecretString>,
    model_name: String,
    official_cloud: bool,
    strict_tools: bool,
    /// The configured provider this handle was built for, when it was.
    provider_name: Option<model::ProviderName>,
    /// The OS keyring could not be asked, so a missing key says so.
    keyring_unavailable: bool,
    /// Per `provider:model` settings (temperature, `max_tokens`, …), resolved from
    /// config — the single source of truth. Emitted as-is in [`Self::stream`];
    /// an empty bag sends nothing.
    settings: ModelSettings,
    /// Extra request-body fields merged verbatim into each request (config's
    /// `providers.openai.extra_body`). Empty by default. The reach for local
    /// grammar/guided-decoding knobs; user keys override computed body fields.
    extra_body: serde_json::Map<String, Value>,
    /// The effort levels the person declared for this provider (config's
    /// `effort_levels`): with the model's published list and the engine's row,
    /// what decides whether a reasoning effort is sent at all (#356).
    declared_effort_levels: Vec<String>,
}

/// Connection to an OpenAI-compatible endpoint. Owns the auth, base
/// URL, and HTTP client. Produces [`OpenAIModel`] handles for specific
/// model names via [`Self::model`], and exposes the provider-level
/// [`Self::list_models`] API.
#[derive(Clone)]
pub struct OpenAIProvider {
    client: Client,
    base_url: String,
    api_key: Option<SecretString>,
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
    pub fn model(&self, model_name: impl Into<String>) -> OpenAIModel {
        OpenAIModel {
            client: self.client.clone(),
            base_url: self.base_url.clone(),
            api_key: self.api_key.clone(),
            model_name: model_name.into(),
            official_cloud: self.official_cloud,
            strict_tools: true,
            provider_name: None,
            keyring_unavailable: false,
            settings: ModelSettings::default(),
            extra_body: serde_json::Map::new(),
            declared_effort_levels: Vec::new(),
        }
    }

    /// `GET {base_url}/models` — list every model the endpoint advertises,
    /// preserving any context-window metadata present on each item.
    pub async fn list_model_infos(&self) -> Result<Vec<crate::ModelInfo>, ModelError> {
        if self.official_cloud && self.api_key.is_none() {
            return Err(ModelError::request("no API key configured for openai"));
        }
        let url = format!("{}/models", self.base_url);
        // Route through the shared retry/backoff wrapper so a transient 429 or
        // 5xx on the model-list endpoint is retried rather than surfaced as an
        // immediate hard failure (M17).
        let raw = crate::http::send_with_retry(|| {
            crate::engine::adapter::authorize(
                BackendProtocol::OpenAi,
                self.client.get(&url),
                self.api_key.as_ref(),
            )
            .send()
        })
        .await?;
        let raw = crate::http::ensure_success(raw).await?;
        let value: Value = raw.json().await.map_err(crate::http::request_error)?;
        let mut infos = crate::engine::generic::parse_model_infos(&value);
        if crate::engine::may_probe(&self.base_url)
            && infos.iter().any(|info| {
                info.context_window
                    .is_none_or(|window| window.source != model::LimitSource::Engine)
            })
        {
            let default_id = (infos.len() == 1).then(|| infos[0].id.as_str());
            if let Ok(native_infos) = self.list_native_model_infos(default_id).await {
                merge_context_windows(&mut infos, native_infos);
            }
        }
        crate::context_window::remember_model_infos(
            BackendProtocol::OpenAi,
            &self.base_url,
            &infos,
        );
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
        for path in crate::engine::generic::NATIVE_PROBES {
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
            crate::engine::adapter::authorize(
                BackendProtocol::OpenAi,
                self.client.get(url),
                self.api_key.as_ref(),
            )
            .send()
        })
        .await?;
        let raw = crate::http::ensure_success(raw).await?;
        let value: Value = raw.json().await.map_err(crate::http::request_error)?;
        let infos = match default_id {
            Some(id) => crate::engine::generic::parse_model_infos_with_default_id(&value, id),
            None => crate::engine::generic::parse_model_infos(&value),
        };
        Ok(infos)
    }
}

/// Fill each listed model's window from what the native probes found. Of
/// several answers for the same model the best one wins: one that names a
/// window over one that does not (a server that answers `/api/tags` with no
/// window before its `/props` names one, as `KoboldCpp` does), and an enforced
/// window over a training maximum, whatever order the probes answered in.
fn merge_context_windows(base: &mut [crate::ModelInfo], discovered: Vec<crate::ModelInfo>) {
    for info in base {
        let found = discovered
            .iter()
            .filter(|other| other.id == info.id)
            .filter_map(|other| other.context_window)
            .reduce(|best, next| best.or_better(Some(next)));
        info.context_window = match (info.context_window, found) {
            (Some(listed), found) => Some(listed.or_better(found)),
            (None, found) => found,
        };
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

    /// Set the effort levels the person declared for this provider (config's
    /// `effort_levels`). Empty = none declared: a model whose levels lulu cannot
    /// find is then sent no effort.
    #[must_use]
    pub fn with_declared_effort_levels(mut self, levels: Vec<String>) -> Self {
        self.declared_effort_levels = levels;
        self
    }

    /// Say which configured provider this handle serves, so per-provider state
    /// (the chosen reasoning effort) follows its name. Driven from config via
    /// `resolve_model`.
    #[must_use]
    pub fn with_provider_name(mut self, name: model::ProviderName) -> Self {
        self.provider_name = Some(name);
        self
    }

    /// Say, in the missing-key error, that the OS keyring was unavailable.
    #[must_use]
    pub fn with_keyring_unavailable(mut self, unavailable: bool) -> Self {
        self.keyring_unavailable = unavailable;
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
        let replay = if thinking_active {
            request::ThinkingReplay::Tagged
        } else {
            request::ThinkingReplay::PlainText
        };
        request::encode_messages(msgs, replay)
    }

    fn build_tools(&self, tools: &[ToolDef]) -> Vec<Value> {
        tools
            .iter()
            .map(|t| {
                let mut parameters = model::with_object_properties(t.parameters.clone());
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
mod stream_tests;
#[cfg(test)]
mod tests;
