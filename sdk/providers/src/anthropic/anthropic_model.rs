use futures::StreamExt;
use serde_json::{json, Value};

use model::{
    BackendProtocol, BoxStream, CompletionRequest, CompletionResponse, ModelError, ModelSettings,
};

use super::{apply_anthropic_settings, apply_tool_choice, AnthropicModel, ANTHROPIC_EFFORTS};

#[async_trait::async_trait]
impl model::Model for AnthropicModel {
    fn name(&self) -> &str {
        &self.model_name
    }

    fn protocol(&self) -> Option<BackendProtocol> {
        Some(BackendProtocol::Anthropic)
    }

    fn provider(&self) -> Option<&model::ProviderName> {
        self.provider_name.as_ref()
    }

    fn endpoint(&self) -> &str {
        &self.base_url
    }

    fn engine_profile(&self) -> model::EngineProfile {
        crate::engine::known_engine(BackendProtocol::Anthropic, &self.base_url).map_or(
            model::EngineProfile::UNKNOWN,
            |engine| {
                crate::engine::profile_for(
                    BackendProtocol::Anthropic,
                    &self.base_url,
                    engine,
                    &self.model_name,
                )
            },
        )
    }

    fn limits(&self) -> model::ModelLimits {
        // By precedence: the per-model config (`/model` settings) wins, then
        // what the endpoint reported (the official model list names each
        // model's window and output cap), then the official cloud's published
        // facts. A custom endpoint can front any Anthropic-compatible service,
        // so when it does not volunteer a number there is no defensible
        // fallback: the window stays unknown, and a value set in `/model`
        // settings restores proactive budgeting.
        let cloud = if self.official_cloud {
            crate::engine::cloud::anthropic_facts(&self.model_name)
        } else {
            model::ModelLimits::UNKNOWN
        };
        crate::context_window::resolve_limits(
            BackendProtocol::Anthropic,
            &self.base_url,
            &self.model_name,
            &self.settings,
            cloud,
        )
    }

    fn memory_limit(&self, tokens: Option<usize>) {
        crate::context_window::remember_memory_limit(
            BackendProtocol::Anthropic,
            &self.base_url,
            &self.model_name,
            tokens,
        );
    }

    fn settings(&self) -> ModelSettings {
        self.settings.clone()
    }

    fn effort_levels(&self) -> &'static [&'static str] {
        ANTHROPIC_EFFORTS
    }

    fn effort_step(&self, level: &str) -> Option<model::EffortStep> {
        crate::engine::effort_step(
            BackendProtocol::Anthropic,
            &self.base_url,
            &self.model_name,
            &self.declared_effort_levels,
            level,
        )
    }

    async fn count_tokens(&self, request: &CompletionRequest) -> Option<usize> {
        // The prompt as it would be sent: system, messages and tools.
        let (system, messages) = self.build_messages(&request.messages);
        let mut body = json!({ "model": self.model_name, "messages": messages });
        if let Some(system) = system {
            body["system"] = json!([{ "type": "text", "text": system }]);
        }
        let tools = self.build_tools(&request.tools);
        if !tools.is_empty() {
            body["tools"] = Value::Array(tools);
        }
        if self.official_cloud && self.api_key.is_none() {
            return None;
        }
        crate::engine::count_request_tokens(
            BackendProtocol::Anthropic,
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
        let model_name = self.model_name.clone();
        let (system, messages) = self.build_messages(&request.messages);
        let tools = self.build_tools(&request.tools);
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
                    BackendProtocol::Anthropic,
                    &self.base_url,
                    &self.model_name,
                    &self.declared_effort_levels,
                    level,
                )
            });
        let official_cloud = self.official_cloud;
        let keyring_note = self.keyring_note;
        let settings = self.settings.clone();
        let req_max_tokens = request.max_tokens;
        let reasoning = request.reasoning;
        let tool_choice = request.tool_choice;

        let stream = async_stream::try_stream! {
            crate::validate_effort(
                BackendProtocol::Anthropic.as_str(),
                effort.as_deref(),
                ANTHROPIC_EFFORTS,
            )?;
            if official_cloud && api_key.is_none() {
                Err(ModelError::request(crate::missing_key_message("anthropic", keyring_note)))?;
            }
            // `max_tokens` is REQUIRED by the Anthropic wire API. The agent's
            // requests always name one; a request that names none (a
            // capability's own call) gets the shared fallback.
            let max_tokens = req_max_tokens
                .or(settings.max_tokens)
                .unwrap_or(crate::UNSET_MAX_TOKENS);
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
            // deprecated and 400s on the newest models, e.g. Opus 4.8.) `Off`,
            // a `Capped` with no level and no instruction omit it; the value
            // is Anthropic's own (low/medium/high/xhigh/max), sent verbatim.
            if let Some(effort) = effort {
                body["output_config"] = json!({ "effort": effort });
            }
            // What the engine needs (OpenRouter: no silent compression).
            crate::engine::adjust_request(BackendProtocol::Anthropic, &base_url, &mut body);
            // The engine's own way to say off / cap, from what its profile
            // records (oMLX), on top of the body as a person's own settings
            // leave it; that body is kept for the fail-soft retry should the
            // engine reject what was written.
            let plain = body;
            let (body, written, plain) = match crate::engine::write_reasoning(
                BackendProtocol::Anthropic,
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
                    BackendProtocol::Anthropic,
                    &base_url,
                    &model_name,
                    error,
                );
            };
            let url = format!("{base_url}/v1/messages");
            let (client, url, api_key, learn) = (&client, &url, &api_key, &learn);
            let attempt = |body: Value| async move {
                let response = crate::http::send_with_retry(|| {
                    crate::engine::adapter::authorize(
                        BackendProtocol::Anthropic,
                        client
                            .post(url)
                            .header("content-type", "application/json")
                            .json(&body),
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
                BackendProtocol::Anthropic,
                &base_url,
                body,
                &written,
                || plain,
                attempt,
            ).await?;

            let decoded = super::anthropic_stream::decode(response);
            let mut decoded = std::pin::pin!(decoded);
            while let Some(event) = decoded.next().await {
                yield event?;
            }
        };

        Box::pin(stream)
    }
}
