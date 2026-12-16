use futures::StreamExt;
use serde_json::{json, Value};

use model::{
    BackendProtocol, BoxStream, CompletionRequest, CompletionResponse, ModelError, ModelSettings,
};

use super::{
    apply_extra_body, apply_openai_settings, apply_tool_choice, OpenAIModel, OPENAI_EFFORTS,
};

#[async_trait::async_trait]
impl model::Model for OpenAIModel {
    fn name(&self) -> &str {
        &self.model_name
    }

    fn protocol(&self) -> Option<BackendProtocol> {
        Some(BackendProtocol::OpenAi)
    }

    fn provider(&self) -> Option<&model::ProviderName> {
        self.provider_name.as_ref()
    }

    fn endpoint(&self) -> &str {
        &self.base_url
    }

    fn engine_profile(&self) -> model::EngineProfile {
        crate::engine::known_engine(BackendProtocol::OpenAi, &self.base_url).map_or(
            model::EngineProfile::UNKNOWN,
            |engine| {
                crate::engine::profile_for(
                    BackendProtocol::OpenAi,
                    &self.base_url,
                    engine,
                    &self.model_name,
                )
            },
        )
    }

    fn limits(&self) -> model::ModelLimits {
        // By precedence: the per-model config (`/model` settings) wins, then
        // what the endpoint reported, then the official cloud's published
        // facts (its API names none). A custom `base_url` can front any
        // OpenAI-compatible service, so when it does not volunteer a number
        // there is no defensible fallback: the window stays unknown, local
        // hard-limit checks and auto-compaction stay off, and the provider's
        // real overflow response remains authoritative. A value set in
        // `/model` settings restores proactive budgeting.
        let cloud = if self.official_cloud {
            crate::engine::cloud::openai_facts(&self.model_name)
        } else {
            model::ModelLimits::UNKNOWN
        };
        crate::context_window::resolve_limits(
            BackendProtocol::OpenAi,
            &self.base_url,
            &self.model_name,
            &self.settings,
            cloud,
        )
    }

    fn memory_limit(&self, tokens: Option<usize>) {
        crate::context_window::remember_memory_limit(
            BackendProtocol::OpenAi,
            &self.base_url,
            &self.model_name,
            tokens,
        );
    }

    fn settings(&self) -> ModelSettings {
        self.settings.clone()
    }

    fn effort_levels(&self) -> &'static [&'static str] {
        OPENAI_EFFORTS
    }

    fn effort_step(&self, level: &str) -> Option<model::EffortStep> {
        crate::engine::effort_step(
            BackendProtocol::OpenAi,
            &self.base_url,
            &self.model_name,
            &self.declared_effort_levels,
            level,
        )
    }

    async fn count_tokens(&self, request: &CompletionRequest) -> Option<usize> {
        // The prompt as it would be sent: messages and tools; the engine's
        // count endpoint applies its own template (`engine::count_request_tokens`).
        let mut body = json!({
            "model": self.model_name,
            "messages": self.build_messages(&request.messages),
        });
        let tools = self.build_tools(&request.tools);
        if !tools.is_empty() {
            body["tools"] = Value::Array(tools);
        }
        if self.official_cloud && self.api_key.is_none() {
            return None;
        }
        crate::engine::count_request_tokens(
            BackendProtocol::OpenAi,
            &self.base_url,
            self.api_key.as_ref(),
            &body,
        )
        .await
    }

    async fn complete(&self, request: CompletionRequest) -> Result<CompletionResponse, ModelError> {
        crate::http::complete_from_stream(self.stream(request)).await
    }

    fn stream(&self, request: CompletionRequest) -> BoxStream {
        let client = self.client.clone();
        let base_url = self.base_url.clone();
        let api_key = self.api_key.clone();
        let thinking_active = request
            .reasoning
            .as_ref()
            .is_some_and(model::Reasoning::is_on);
        let messages = self.build_messages(&request.messages);
        let tools = self.build_tools(&request.tools);
        let settings = self.settings.clone();
        let extra_body = self.extra_body.clone();
        let req_max_tokens = request.max_tokens;
        let official_cloud = self.official_cloud;
        let keyring_note = self.keyring_note;
        let effort = request
            .reasoning
            .as_ref()
            .and_then(model::Reasoning::effort)
            // An engine that ignores the hint is sent no level, and a model
            // the nearest level its list publishes; the request keeps its
            // reasoning, so the reply room and the thinking cut-off still
            // follow it.
            .and_then(|level| {
                crate::engine::effort_for_wire(
                    BackendProtocol::OpenAi,
                    &self.base_url,
                    &self.model_name,
                    &self.declared_effort_levels,
                    level,
                )
            });
        let reasoning = request.reasoning;
        let tool_choice = request.tool_choice;
        let model_name = self.model_name.clone();

        let stream = async_stream::try_stream! {
            crate::validate_effort(BackendProtocol::OpenAi.as_str(), effort.as_deref(), OPENAI_EFFORTS)?;
            if official_cloud && api_key.is_none() {
                Err(ModelError::request(crate::missing_key_message("openai", keyring_note)))?;
            }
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
            // Reasoning effort via chat-completions `reasoning_effort`. `Off`,
            // a `Capped` with no level and no instruction omit it. The value
            // is OpenAI's own (none/low/medium/high/xhigh), sent verbatim; a local
            // OpenAI-compatible server that doesn't support it ignores the
            // unknown field (turn thinking off for that provider if its engine records an off switch).
            if let Some(effort) = effort {
                body["reasoning_effort"] = json!(effort);
            }
            // What the engine needs (OpenRouter: no silent compression).
            crate::engine::adjust_request(BackendProtocol::OpenAi, &base_url, &mut body);
            // Merge configured extra fields LAST so a user's escape-hatch value
            // (e.g. local grammar/guided-decoding knobs) wins over lulu's computed
            // body. Empty by default → request shape unchanged.
            apply_extra_body(&mut body, &extra_body);
            // The engine's own way to say off / cap, from what its profile
            // records (oMLX; llama.cpp, `mlx_lm` and `SGLang` too), on top of the body as a person's own settings
            // leave it; that body is kept for the fail-soft retry should the
            // engine reject what was written.
            let plain = body;
            let (body, written, plain) = match crate::engine::write_reasoning(
                BackendProtocol::OpenAi,
                &base_url,
                &model_name,
                reasoning.as_ref(),
                &plain,
            ) {
                Some((with, written)) => (with, written, plain),
                None => (plain, crate::engine::Written::default(), Value::Null),
            };

            // An overflow that names the window teaches it for the next request.
            let learn = |error: &ModelError| {
                crate::engine::generic::learn_from_error(
                    BackendProtocol::OpenAi,
                    &base_url,
                    &model_name,
                    error,
                );
            };
            let url = format!("{base_url}/chat/completions");
            let (client, url, api_key, learn) = (&client, &url, &api_key, &learn);
            let attempt = |body: Value| async move {
                let response = crate::http::send_with_retry(|| {
                    crate::engine::adapter::authorize(
                        BackendProtocol::OpenAi,
                        client.post(url).json(&body),
                        api_key.as_ref(),
                    )
                    .send()
                })
                .await
                .inspect_err(|error| learn(error))?;
                crate::http::ensure_success(response)
                    .await
                    .inspect_err(|error| learn(error))
            };
            let response = crate::engine::send_failing_soft(
                BackendProtocol::OpenAi,
                &base_url,
                body,
                &written,
                || plain,
                attempt,
            ).await?;

            let decoded = super::openai_stream::decode(response, thinking_active);
            let mut decoded = std::pin::pin!(decoded);
            while let Some(event) = decoded.next().await {
                yield event?;
            }
        };

        Box::pin(stream)
    }
}
