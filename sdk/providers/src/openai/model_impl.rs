use futures::StreamExt;
use secrecy::ExposeSecret;
use serde_json::{json, Value};

use model::{
    BoxStream, CompletionRequest, CompletionResponse, ModelError, ModelSettings, Provider,
};

use super::{
    apply_extra_body, apply_openai_settings, apply_tool_choice, OpenAIModel, OPENAI_EFFORTS,
};

#[async_trait::async_trait]
impl model::Model for OpenAIModel {
    fn name(&self) -> &str {
        &self.model_name
    }

    fn provider(&self) -> Option<Provider> {
        Some(Provider::OpenAi)
    }

    fn endpoint(&self) -> &str {
        &self.base_url
    }

    fn context_window_tokens(&self) -> usize {
        // The per-model config window wins when set (the single source of truth,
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
            Provider::OpenAi,
            &self.base_url,
            &self.model_name,
        ) {
            return window;
        }
        // Real OpenAI exposes large, predictable windows keyed off the model
        // name. A custom `base_url` can front any OpenAI-compatible service, so
        // when it does not volunteer a number there is no defensible fallback.
        // `0` is the shared "unknown" sentinel: local hard-limit checks and
        // auto-compaction stay disabled, while the provider's real overflow
        // response remains authoritative. Users can set an exact value from
        // `/model` settings to restore proactive budgeting.
        if !self.official_cloud {
            return 0;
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
            crate::validate_effort(Provider::OpenAi.as_str(), effort.as_deref(), OPENAI_EFFORTS)?;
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

            let decoded = super::stream_decoder::decode(resp, thinking_active);
            let mut decoded = std::pin::pin!(decoded);
            while let Some(event) = decoded.next().await {
                yield event?;
            }
        };

        Box::pin(stream)
    }
}
