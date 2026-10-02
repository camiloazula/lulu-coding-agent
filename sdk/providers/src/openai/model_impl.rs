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

    fn limits(&self) -> model::ModelLimits {
        // By precedence: the per-model config (`/model` settings) wins, then
        // what the endpoint advertised, then the official cloud's facts.
        // Real OpenAI exposes large, predictable windows keyed off the model
        // name. A custom `base_url` can front any OpenAI-compatible service, so
        // when it does not volunteer a number there is no defensible fallback:
        // the window stays unknown, local hard-limit checks and auto-compaction
        // stay off, and the provider's real overflow response remains
        // authoritative. A value set in `/model` settings restores proactive
        // budgeting.
        // Window and output cap by family; the output caps matter now that
        // every request names a `max_completion_tokens`.
        let cloud = if self.official_cloud {
            let name = self.model_name.to_lowercase();
            // From OpenAI's model pages (`docs/design/engines/openai.md`). The
            // output cap counts reasoning too, which is why a reasoning
            // request asks for all of it (`BudgetLadder::reasoning_reply`).
            let (window, input, output) = if name.contains("gpt-6") || name.contains("gpt-5.6") {
                (1_050_000, Some(922_000), 128_000)
            } else if name.contains("gpt-5") {
                (1_050_000, None, 128_000)
            } else if name.starts_with("gpt-4.1") {
                (1_047_576, None, 32_768)
            } else if name.starts_with("o1") || name.starts_with("o3") {
                (200_000, None, 100_000)
            } else {
                // The gpt-4o class.
                (128_000, None, 16_384)
            };
            let fact = |tokens| model::Limit::new(tokens, model::LimitSource::CloudFacts);
            model::ModelLimits {
                window: Some(fact(window)),
                input: input.map(fact),
                output_cap: Some(fact(output)),
            }
        } else {
            model::ModelLimits::UNKNOWN
        };
        crate::context_window::resolve_limits(
            Provider::OpenAi,
            &self.base_url,
            &self.model_name,
            &self.settings,
            cloud,
        )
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
        let official_cloud = self.official_cloud;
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
            apply_openai_settings(&mut body, &settings, req_max_tokens, official_cloud);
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

            // An overflow that names the window teaches it for the next request.
            let learn = |error: &ModelError| {
                crate::engine::generic::learn_from_error(
                    Provider::OpenAi,
                    &base_url,
                    &model_name,
                    error,
                );
            };
            let url = format!("{base_url}/chat/completions");
            let resp = crate::http::send_with_retry(|| {
                client
                    .post(&url)
                    .bearer_auth(api_key.expose_secret())
                    .json(&body)
                    .send()
            })
            .await
            .inspect_err(|error| learn(error))?;

            let resp = crate::http::ensure_success(resp)
                .await
                .inspect_err(|error| learn(error))?;

            let decoded = super::stream_decoder::decode(resp, thinking_active);
            let mut decoded = std::pin::pin!(decoded);
            while let Some(event) = decoded.next().await {
                yield event?;
            }
        };

        Box::pin(stream)
    }
}
