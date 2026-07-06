use crate::{AnthropicProvider, InstrumentedModel, OpenAIProvider};
use config::Config;
use model::{Model, ModelSettings, Provider};
use secrecy::SecretString;
use std::sync::Arc;
use std::time::Duration;

/// `max_tokens` floor sent to a CUSTOM (local) `OpenAI`-compatible endpoint when
/// the user configured none. Some local servers default to a tiny cap (every
/// response truncates) or to none (a generation can run away); a generous floor
/// avoids both. Cloud `OpenAI` is left unset so the account default applies, and
/// any truncation at this cap is handled by the grounding capability's
/// refuse-on-truncation check (R8).
const LOCAL_DEFAULT_MAX_TOKENS: u32 = 8192;

/// Apply lulu's agentic-coding defaults to a per-model settings bag: a low
/// [`temperature`](config::AGENT_DEFAULT_TEMPERATURE) when the user set no
/// override (a model's chat-tuned default is too hot for tool-calling on weak
/// local models). Every other field stays as the user left it — `None` = don't
/// send. This is the one place lulu injects a sampling value; `ModelSettings`
/// itself stays a faithful projection of config.
fn with_agent_defaults(mut settings: ModelSettings) -> ModelSettings {
    if settings.temperature.is_none() {
        settings.temperature = Some(config::AGENT_DEFAULT_TEMPERATURE);
    }
    settings
}

/// Wrap any concrete provider in [`InstrumentedModel`] so every model
/// call goes through `gen_ai.call` telemetry — the agent runtime and
/// any future caller all benefit automatically. This is the *only*
/// place models become
/// `Arc<dyn Model>`, so it's the natural choke-point for cross-cutting
/// concerns like telemetry, retries, or rate limiting.
fn wrap<M: Model>(m: M) -> Arc<dyn Model> {
    Arc::new(InstrumentedModel::new(m))
}

/// Ensure an `OpenAI`-compatible base URL ends in `/v1` (the path segment the
/// `OpenAI` client expects). Idempotent — a URL already ending in `/v1`[`/`]
/// is returned unchanged. Shared so the resolver and the model picker
/// normalize identically.
pub fn normalize_openai_base_url(url: String) -> String {
    if url.ends_with("/v1") || url.ends_with("/v1/") {
        url
    } else {
        format!("{}/v1", url.trim_end_matches('/'))
    }
}

/// Best-effort async metadata probe for the selected model. This keeps network
/// I/O out of the synchronous `Model::context_window_tokens()` getter while
/// still letting local/OpenAI-compatible endpoints advertise their true active
/// window (`max_model_len`, `max_input_tokens`, etc.) before the bundle is
/// built. Failure is non-fatal; providers fall back to their normal heuristics.
pub async fn preload_model_metadata(model_str: &str, cfg: &Config) -> Option<usize> {
    let (provider, model_name) = Provider::split_model_id(model_str).ok()?;
    let api_key = cfg
        .api_key(provider.as_str())
        .unwrap_or_else(|| SecretString::from(""));
    let custom = cfg.provider_base_url(provider.as_str());
    let base_url = match provider {
        Provider::Anthropic => custom.unwrap_or_else(|| "https://api.anthropic.com".to_string()),
        Provider::OpenAi => custom.map_or_else(
            || "https://api.openai.com/v1".to_string(),
            normalize_openai_base_url,
        ),
    };

    let fetch = async {
        match provider {
            Provider::Anthropic => {
                AnthropicProvider::with_base_url(&base_url, api_key)
                    .list_model_infos()
                    .await
            }
            Provider::OpenAi => {
                OpenAIProvider::with_base_url(&base_url, api_key)
                    .list_model_infos()
                    .await
            }
        }
    };

    let infos = match tokio::time::timeout(Duration::from_secs(4), fetch).await {
        Ok(Ok(infos)) => infos,
        Ok(Err(error)) => {
            tracing::debug!(%provider, model = model_name, %error, "model metadata probe failed");
            return None;
        }
        Err(_) => {
            tracing::debug!(%provider, model = model_name, "model metadata probe timed out");
            return None;
        }
    };

    infos
        .into_iter()
        .find(|info| info.id == model_name)
        .and_then(|info| info.context_window)
}

/// Parse "`provider:model_name`" and return `Arc<dyn Model>`.
///
/// lulu supports ONLY `anthropic` and `openai`. Any other provider id is a hard
/// error — see the final match arm.
#[allow(
    clippy::panic,
    reason = "an unsupported provider id is an unrecoverable config error; fail hard rather than route to the wrong endpoint"
)]
pub fn resolve_model(model_str: &str, cfg: &Config) -> Arc<dyn Model> {
    let (provider, model_name) = match Provider::split_model_id(model_str) {
        Ok(parsed) => parsed,
        Err(error) => {
            panic!("{error} in model `{model_str}` (use a `base_url` on those for a local or proxied endpoint)");
        }
    };

    // Only `anthropic` and `openai` are supported. Each honors an optional
    // `base_url` override, so a local or proxied OpenAI/Anthropic-compatible
    // endpoint works by setting `base_url` on `openai`/`anthropic`. Any other
    // provider id is unsupported.
    match provider {
        Provider::Anthropic => {
            let api_key = cfg
                .api_key(Provider::Anthropic.as_str())
                .unwrap_or_else(|| SecretString::from(""));
            let custom = cfg.provider_base_url(Provider::Anthropic.as_str());
            let official_cloud = custom.is_none();
            let base_url = custom.unwrap_or_else(|| "https://api.anthropic.com".to_string());
            let provider = AnthropicProvider::with_base_url_and_official_cloud(
                base_url,
                api_key,
                official_cloud,
            );
            wrap(
                provider
                    .model(model_name)
                    .with_settings(with_agent_defaults(cfg.model_settings(model_str))),
            )
        }
        Provider::OpenAi => {
            let api_key = cfg
                .api_key(Provider::OpenAi.as_str())
                .unwrap_or_else(|| SecretString::from(""));
            let custom = cfg.provider_base_url(Provider::OpenAi.as_str());
            // Strict-tools default: ON for the cloud endpoint, OFF for a custom
            // (local) one that may not support OpenAI's strict schema mode. The
            // per-provider `constrain_tools` flag (provider-edit panel toggle)
            // overrides it — that's how a weak local model opts into
            // schema-constrained tool arguments.
            let is_local = custom.is_some();
            let official_cloud = custom.is_none();
            let strict = cfg
                .constrain_tools(Provider::OpenAi.as_str())
                .unwrap_or(custom.is_none());
            let base_url = custom.map_or_else(
                || "https://api.openai.com/v1".to_string(),
                normalize_openai_base_url,
            );
            let model =
                OpenAIProvider::with_base_url_and_official_cloud(base_url, api_key, official_cloud)
                    .model(model_name);
            let mut settings = with_agent_defaults(cfg.model_settings(model_str));
            // Floor max_tokens for an unconfigured LOCAL endpoint (see the const).
            if is_local && settings.max_tokens.is_none() {
                settings.max_tokens = Some(LOCAL_DEFAULT_MAX_TOKENS);
            }
            wrap(
                model
                    .with_strict_tools(strict)
                    .with_extra_body(
                        cfg.provider_extra_body(Provider::OpenAi.as_str())
                            .unwrap_or_default(),
                    )
                    .with_settings(settings),
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use config::Config;

    /// An unsupported provider id is a hard error (constructing the model never
    /// hits the network, so this exercises only the routing decision).
    #[test]
    #[should_panic(expected = "unsupported provider")]
    fn unsupported_provider_hard_fails() {
        let _ = resolve_model("groq:llama-3", &Config::default());
    }

    /// The two supported providers — and a bare model name (defaults to
    /// anthropic) — resolve without panicking.
    #[test]
    fn supported_providers_resolve() {
        let cfg = Config::default();
        let _ = resolve_model("anthropic:claude-x", &cfg);
        let _ = resolve_model("openai:gpt-x", &cfg);
        let _ = resolve_model("bare-model-name", &cfg);
    }

    /// The per `provider:model` settings from config reach the resolved model
    /// (through the `InstrumentedModel` wrapper, which forwards `settings()`).
    #[test]
    fn resolve_model_applies_configured_settings() {
        let mut cfg = Config::default();
        cfg.set_model_settings(
            "openai:m",
            ModelSettings {
                temperature: Some(0.42),
                ..ModelSettings::default()
            },
        );
        // A user-set temperature is preserved (the agent default only fills an
        // unset one).
        assert_eq!(
            resolve_model("openai:m", &cfg).settings().temperature,
            Some(0.42)
        );
        // An unconfigured model id gets ONLY lulu's agent default temperature
        // (0.2); every other field stays unset.
        let s = resolve_model("openai:other", &cfg).settings();
        assert_eq!(
            s,
            ModelSettings {
                temperature: Some(config::AGENT_DEFAULT_TEMPERATURE),
                ..ModelSettings::default()
            }
        );
    }

    /// A custom (local) `OpenAI` endpoint with no configured `max_tokens` gets
    /// the floor; the cloud endpoint is left unset (account default applies).
    #[test]
    fn local_openai_gets_max_tokens_floor() {
        let mut cfg = Config::default();
        cfg.providers.insert(
            "openai".into(),
            config::schema::ProviderConfig {
                base_url: Some("http://localhost:8000".into()),
                ..Default::default()
            },
        );
        assert_eq!(
            resolve_model("openai:m", &cfg).settings().max_tokens,
            Some(LOCAL_DEFAULT_MAX_TOKENS)
        );
        // cloud OpenAI (no base_url) leaves max_tokens unset
        assert_eq!(
            resolve_model("openai:m", &Config::default())
                .settings()
                .max_tokens,
            None
        );
    }
}
