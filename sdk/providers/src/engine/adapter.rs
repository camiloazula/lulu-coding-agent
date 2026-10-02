//! Engine adapters: what lulu knows about a server beyond the generic
//! reading (`docs/design/engines.md`, "`model::Engine` and the adapters").
//!
//! An adapter reads a model's limits from the engine's own endpoint, where
//! the enforced window lives, and names the endpoint that counts a whole
//! request. Each answer is judged by its shape; a missing or unreadable one
//! leaves the generic reading in place.

use std::time::Duration;

use model::{Engine, LimitSource, ModelLimits, Provider};
use secrecy::{ExposeSecret, SecretString};
use serde_json::Value;

/// How long one adapter request may take: adapters run in the background.
const ADAPTER_TIMEOUT: Duration = Duration::from_secs(2);

/// A server's root (its `base_url` without `/v1`) and the key to reach it.
pub(crate) struct Server<'a> {
    root: String,
    api_key: &'a SecretString,
    client: reqwest::Client,
}

impl<'a> Server<'a> {
    pub(crate) fn new(base_url: &str, api_key: &'a SecretString) -> Self {
        let root = base_url
            .trim_end_matches('/')
            .trim_end_matches("/v1")
            .trim_end_matches('/')
            .to_string();
        Self {
            root,
            api_key,
            client: crate::http::build_client(),
        }
    }

    /// `GET {root}/{path}?{query}` as JSON, when it answers 200 with JSON.
    pub(crate) async fn get_json(&self, path: &str, query: &[(&str, &str)]) -> Option<Value> {
        let mut url = reqwest::Url::parse(&format!("{}/{path}", self.root)).ok()?;
        if !query.is_empty() {
            url.query_pairs_mut().extend_pairs(query);
        }
        let response = self
            .client
            .get(url)
            .bearer_auth(self.api_key.expose_secret())
            .timeout(ADAPTER_TIMEOUT)
            .send()
            .await
            .ok()?;
        if response.status().as_u16() != 200 {
            return None;
        }
        response.json().await.ok()
    }

    /// `POST {root}/{path}` with `body`; the answer's `input_tokens`.
    pub(crate) async fn count(&self, path: &str, body: &Value) -> Option<usize> {
        let response = self
            .client
            .post(format!("{}/{path}", self.root))
            .bearer_auth(self.api_key.expose_secret())
            .header("x-api-key", self.api_key.expose_secret())
            .json(body)
            .timeout(ADAPTER_TIMEOUT)
            .send()
            .await
            .ok()?;
        if response.status().as_u16() != 200 {
            return None;
        }
        let answer: Value = response.json().await.ok()?;
        input_tokens(&answer)
    }
}

/// The `input_tokens` a count endpoint answers with.
pub(crate) fn input_tokens(answer: &Value) -> Option<usize> {
    answer
        .get("input_tokens")
        .and_then(Value::as_u64)
        .and_then(|tokens| usize::try_from(tokens).ok())
}

/// A window of `tokens` from `source`; none for a missing or zero count.
fn window(tokens: Option<&Value>, source: LimitSource) -> Option<ModelLimits> {
    let tokens = usize::try_from(tokens?.as_u64()?).ok()?;
    let limits = ModelLimits::with_window(tokens, source);
    limits.window.is_some().then_some(limits)
}

/// The limits `engine` reports for `model`, read from its own endpoint, if
/// it has an adapter and the endpoint answers. `local` says whether the
/// server is on a loopback or private network: a public one is asked for
/// nothing beyond its model list (`docs/design/engines.md`, "Detection").
pub(crate) async fn limits(
    engine: Engine,
    server: &Server<'_>,
    model: &str,
    local: bool,
) -> Option<ModelLimits> {
    match engine {
        // oMLX: its model list's `max_model_len` is the enforced window
        // (`get_max_context_window`), per model. (`/v1/models/status` names
        // it too, but needs the admin key.)
        Engine::Omlx => {
            let models = server.get_json("v1/models", &[]).await?;
            omlx_limits(&models, model)
        }
        _ if !local => None,
        // Ollama: the runtime `context_length` of a loaded model; nothing
        // before it is loaded (the training maximum is not the window).
        Engine::Ollama => {
            let ps = server.get_json("api/ps", &[]).await?;
            ollama_limits(&ps, model)
        }
        // LM Studio: a loaded instance's `context_length`; only the
        // training maximum while nothing is loaded, labelled as such.
        Engine::LmStudio => {
            let models = server.get_json("api/v1/models", &[]).await?;
            lm_studio_limits(&models, model)
        }
        // llama.cpp: a slot's `n_ctx` from `/props`; in router mode only
        // `/props?model=` names it (a bare `/props` reads 0).
        Engine::LlamaCpp => {
            let routed = server.get_json("props", &[("model", model)]).await;
            match routed.as_ref().and_then(llama_cpp_limits) {
                Some(limits) => Some(limits),
                None => llama_cpp_limits(&server.get_json("props", &[]).await?),
            }
        }
        // mlx_lm.server enforces no window and reports none: nothing to
        // read, so the window stays what config says.
        _ => None,
    }
}

pub(crate) fn omlx_limits(models: &Value, model: &str) -> Option<ModelLimits> {
    let item = models
        .get("data")?
        .as_array()?
        .iter()
        .find(|item| item.get("id").and_then(Value::as_str) == Some(model))?;
    window(item.get("max_model_len"), LimitSource::Engine)
}

/// Ollama names a model with its tag (`qwen3-coder:latest`); a model asked
/// for without one is its `:latest`.
pub(crate) fn ollama_limits(ps: &Value, model: &str) -> Option<ModelLimits> {
    let untagged = !model.rsplit('/').next().unwrap_or(model).contains(':');
    let latest = format!("{model}:latest");
    let names = |name: &str| name == model || (untagged && name == latest);
    let loaded = ps.get("models")?.as_array()?.iter().find(|item| {
        ["name", "model"]
            .iter()
            .any(|key| item.get(key).and_then(Value::as_str).is_some_and(names))
    })?;
    window(loaded.get("context_length"), LimitSource::Engine)
}

/// The instance the model id names (an `id` of any model's loaded instances),
/// else the model whose `key` it is and its first loaded instance.
pub(crate) fn lm_studio_limits(models: &Value, model: &str) -> Option<ModelLimits> {
    let models = models.get("models")?.as_array()?;
    let instances = |item: &Value| {
        item.get("loaded_instances")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
    };
    let named = models.iter().find_map(|item| {
        instances(item)
            .into_iter()
            .find(|instance| instance.get("id").and_then(Value::as_str) == Some(model))
    });
    let keyed = models
        .iter()
        .find(|item| item.get("key").and_then(Value::as_str) == Some(model));
    let instance = named.or_else(|| keyed.and_then(|item| instances(item).into_iter().next()));
    if let Some(limits) = instance.and_then(|instance| {
        window(
            instance
                .get("config")
                .and_then(|config| config.get("context_length")),
            LimitSource::Engine,
        )
    }) {
        return Some(limits);
    }
    window(keyed?.get("max_context_length"), LimitSource::TrainingMax)
}

pub(crate) fn llama_cpp_limits(props: &Value) -> Option<ModelLimits> {
    window(
        props
            .get("default_generation_settings")
            .and_then(|settings| settings.get("n_ctx")),
        LimitSource::Engine,
    )
}

/// The path, under the server's root, that counts a whole request in
/// `provider`'s protocol with its chat template applied, if `engine` has one.
/// Each answers with `input_tokens`.
pub(crate) fn count_path(engine: Engine, provider: Provider) -> Option<&'static str> {
    match (engine, provider) {
        (Engine::Omlx | Engine::LlamaCpp, Provider::Anthropic) => Some("v1/messages/count_tokens"),
        (Engine::LlamaCpp, Provider::OpenAi) => Some("v1/chat/completions/input_tokens"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn json(path: &str) -> Value {
        serde_json::from_str(
            &std::fs::read_to_string(
                std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("tests/fixtures/engines")
                    .join(path),
            )
            .unwrap_or_else(|error| panic!("{path}: {error}")),
        )
        .unwrap_or_else(|error| panic!("{path}: {error}"))
    }

    fn engine(tokens: usize) -> ModelLimits {
        ModelLimits::with_window(tokens, LimitSource::Engine)
    }

    /// Each Tier 1 engine's recorded limits endpoint gives its enforced
    /// window, never the training maximum beside it.
    #[test]
    fn each_engine_reports_its_enforced_window() {
        assert_eq!(
            omlx_limits(
                &json("omlx/models.json"),
                "NVIDIA-Nemotron-3.5-Lightning-30B-A3B-4bit"
            ),
            Some(engine(262_144))
        );
        assert_eq!(
            ollama_limits(&json("ollama/api-ps.json"), "qwen3-coder:30b"),
            Some(engine(32_768)),
            "the runtime num_ctx, not the GGUF training maximum"
        );
        assert_eq!(
            lm_studio_limits(
                &json("lmstudio/api-v1-models.json"),
                "google/gemma-4-26b-a4b"
            ),
            Some(engine(4_096)),
            "the loaded length, not max_context_length"
        );
        assert_eq!(
            llama_cpp_limits(&json("llamacpp/props.json")),
            Some(engine(65_536))
        );
    }

    /// Nothing enforced to read: an unloaded Ollama model is unknown, and an
    /// unloaded LM Studio model has only its training maximum, labelled so.
    #[test]
    fn an_unloaded_model_is_unknown_or_its_training_maximum() {
        assert_eq!(
            ollama_limits(&json("ollama/api-ps.json"), "not-loaded"),
            None
        );
        assert_eq!(
            lm_studio_limits(&json("lmstudio/api-v1-models.json"), "deepseek-r1"),
            Some(ModelLimits::with_window(131_072, LimitSource::TrainingMax))
        );
        assert_eq!(
            llama_cpp_limits(&serde_json::json!({ "default_generation_settings": { "n_ctx": 0 } })),
            None,
            "router mode's bare /props reads 0"
        );
    }

    /// Ollama names models with their tag; one asked for without a tag is
    /// its `:latest`, and a namespaced name is tagged after its last `/`.
    #[test]
    fn ollama_matches_an_untagged_model_to_latest() {
        let ps = serde_json::json!({ "models": [
            { "name": "qwen3-coder:latest", "model": "qwen3-coder:latest", "context_length": 8_192 },
            { "name": "hf.co/org/m:Q4", "model": "hf.co/org/m:Q4", "context_length": 4_096 }
        ]});
        assert_eq!(ollama_limits(&ps, "qwen3-coder"), Some(engine(8_192)));
        assert_eq!(
            ollama_limits(&ps, "qwen3-coder:latest"),
            Some(engine(8_192))
        );
        assert_eq!(ollama_limits(&ps, "hf.co/org/m:Q4"), Some(engine(4_096)));
        assert_eq!(ollama_limits(&ps, "hf.co/org/m"), None, "a different tag");
    }

    /// LM Studio: the instance the model id names, whichever model it
    /// belongs to, wins over the first instance of a model by key.
    #[test]
    fn lm_studio_reads_the_instance_the_id_names() {
        let models = serde_json::json!({ "models": [{
            "key": "qwen", "max_context_length": 262_144,
            "loaded_instances": [
                { "id": "qwen", "config": { "context_length": 4_096 } },
                { "id": "qwen:2", "config": { "context_length": 32_768 } }
            ]
        }]});
        assert_eq!(lm_studio_limits(&models, "qwen:2"), Some(engine(32_768)));
        assert_eq!(lm_studio_limits(&models, "qwen"), Some(engine(4_096)));
    }

    #[test]
    fn count_endpoints_answer_with_input_tokens() {
        assert_eq!(input_tokens(&json("omlx/count.json")), Some(288));
        assert_eq!(input_tokens(&json("llamacpp/count.json")), Some(1_874));
        assert_eq!(
            input_tokens(&json("llamacpp/count-anthropic.json")),
            Some(1_874)
        );
        assert_eq!(
            count_path(Engine::Omlx, Provider::Anthropic),
            Some("v1/messages/count_tokens")
        );
        assert_eq!(count_path(Engine::Omlx, Provider::OpenAi), None);
        assert_eq!(
            count_path(Engine::LlamaCpp, Provider::OpenAi),
            Some("v1/chat/completions/input_tokens")
        );
        assert_eq!(count_path(Engine::Ollama, Provider::OpenAi), None);
    }
}
