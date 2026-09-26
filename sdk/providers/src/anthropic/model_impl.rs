use futures::StreamExt;
use secrecy::ExposeSecret;
use serde_json::{json, Value};

use model::{
    BoxStream, CompletionRequest, CompletionResponse, ModelError, ModelSettings, Provider,
};

use super::{apply_anthropic_settings, apply_tool_choice, AnthropicModel, ANTHROPIC_EFFORTS};

#[async_trait::async_trait]
impl model::Model for AnthropicModel {
    fn name(&self) -> &str {
        &self.model_name
    }

    fn provider(&self) -> Option<Provider> {
        Some(Provider::Anthropic)
    }

    fn endpoint(&self) -> &str {
        &self.base_url
    }

    fn context_window_tokens(&self) -> usize {
        // The per-model config window wins when set (single source of truth,
        // edited from `/model` settings); otherwise use discovered metadata,
        // official-cloud model facts, or unknown. A configured value still has
        // to be plausible — the discovery path has always rejected sentinels,
        // and a hand-edited one deserves the same check.
        if let Some(window) = self
            .settings
            .context_window
            .and_then(crate::context_window::plausible_context_window)
        {
            return window;
        }
        if let Some(window) = crate::context_window::cached_context_window(
            Provider::Anthropic,
            &self.base_url,
            &self.model_name,
        ) {
            return window;
        }
        // Anthropic's official cloud has predictable windows keyed off the model
        // name. A custom endpoint can front any Anthropic-compatible service, so
        // when it does not volunteer a number there is no defensible fallback.
        // `0` is the shared "unknown" sentinel; users can set an exact value from
        // `/model` settings to restore proactive budgeting.
        if !self.official_cloud {
            return 0;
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
            crate::validate_effort(
                Provider::Anthropic.as_str(),
                thinking.as_deref(),
                ANTHROPIC_EFFORTS,
            )?;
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

            let decoded = super::stream_decoder::decode(resp);
            let mut decoded = std::pin::pin!(decoded);
            while let Some(event) = decoded.next().await {
                yield event?;
            }
        };

        Box::pin(stream)
    }
}
