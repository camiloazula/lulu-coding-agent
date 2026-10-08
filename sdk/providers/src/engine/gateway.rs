//! The gateway (`docs/design/engines/openrouter.md`): a server that routes to
//! another model server, so a number it publishes is not always one it
//! enforces.
//!
//! `OpenRouter` routes each request to one of a model's provider endpoints;
//! the window that applies is that endpoint's, so lulu takes the smallest
//! among the endpoints that are up. Its catalog's own `context_length` is the
//! model's maximum, only advertised.

use model::{Engine, Limit, LimitSource, ModelLimits};
use serde_json::Value;

/// Whether a window `engine`'s model list names is only advertised: a
/// gateway's catalog, not a limit the server enforces.
pub(crate) fn lists_advertised_windows(engine: Engine) -> bool {
    engine == Engine::OpenRouter
}

/// `OpenRouter`'s limits for a model from its endpoints list
/// (`/models/{author}/{slug}/endpoints`): the smallest window, prompt limit
/// and output cap among the endpoints that are up (`status` 0), or among all
/// of them when none says so. Each is the routed endpoint's own, so
/// `LimitSource::Engine`.
pub(crate) fn openrouter_limits(endpoints: &Value) -> Option<ModelLimits> {
    let all = endpoints.get("data")?.get("endpoints")?.as_array()?;
    let up: Vec<&Value> = all
        .iter()
        .filter(|endpoint| endpoint.get("status").and_then(Value::as_i64) == Some(0))
        .collect();
    let chosen: Vec<&Value> = if up.is_empty() {
        all.iter().collect()
    } else {
        up
    };
    let smallest = |key: &str| {
        chosen
            .iter()
            .filter_map(|endpoint| endpoint.get(key).and_then(Value::as_u64))
            .filter(|tokens| *tokens > 0)
            .min()
            .and_then(|tokens| usize::try_from(tokens).ok())
            .map(|tokens| Limit::new(tokens, LimitSource::Engine))
    };
    let window = smallest("context_length");
    let limits = ModelLimits {
        window,
        // A prompt limit only when it is below the window: providers declare
        // one "only when it differs from the context window".
        input: smallest("max_prompt_tokens")
            .filter(|input| window.is_none_or(|window| input.tokens < window.tokens)),
        output_cap: smallest("max_completion_tokens"),
        reasoning_budget: None,
        training_max: None,
    };
    (limits != ModelLimits::UNKNOWN).then_some(limits)
}

/// The path, under the server's root, of `OpenRouter`'s endpoints list for
/// `model` (`author/slug`).
pub(crate) fn openrouter_endpoints_path(model: &str) -> Option<String> {
    let (author, slug) = model.split_once('/')?;
    (!author.is_empty() && !slug.is_empty()).then(|| format!("v1/models/{author}/{slug}/endpoints"))
}

/// `OpenRouter` compresses the middle of a prompt that does not fit an endpoint
/// of 8k or less, silently, unless the request turns the plugin off; lulu
/// wants the overflow error instead. Adds the opt-out to `body` unless the
/// request already names the plugin.
pub(crate) fn openrouter_disable_compression(body: &mut Value) {
    let opt_out = serde_json::json!({ "id": "context-compression", "enabled": false });
    let Some(object) = body.as_object_mut() else {
        return;
    };
    let plugins = object
        .entry("plugins")
        .or_insert_with(|| Value::Array(Vec::new()));
    let Some(plugins) = plugins.as_array_mut() else {
        return;
    };
    let named = plugins
        .iter()
        .any(|plugin| plugin.get("id").and_then(Value::as_str) == Some("context-compression"));
    if !named {
        plugins.push(opt_out);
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

    fn engine(tokens: usize) -> Limit {
        Limit::new(tokens, LimitSource::Engine)
    }

    #[test]
    fn openrouter_reads_the_routed_endpoints_limits() {
        let limits = openrouter_limits(&json("openrouter/endpoints.json")).expect("one endpoint");
        assert_eq!(limits.window, Some(engine(8_192)));
        assert_eq!(limits.output_cap, Some(engine(4_096)));
        assert_eq!(limits.input, None, "a prompt limit equal to the window");
    }

    /// The smallest among the endpoints that are up: any of them may serve
    /// the request. One that is down does not count.
    #[test]
    fn openrouter_takes_the_smallest_endpoint_that_is_up() {
        let endpoints = serde_json::json!({ "data": { "endpoints": [
            { "context_length": 131_072, "max_completion_tokens": 16_384, "max_prompt_tokens": null, "status": 0 },
            { "context_length": 32_768, "max_completion_tokens": null, "max_prompt_tokens": 30_000, "status": 0 },
            { "context_length": 8_192, "max_completion_tokens": 2_048, "max_prompt_tokens": null, "status": -2 }
        ]}});
        let limits = openrouter_limits(&endpoints).expect("endpoints");
        assert_eq!(limits.window, Some(engine(32_768)));
        assert_eq!(limits.input, Some(engine(30_000)));
        assert_eq!(limits.output_cap, Some(engine(16_384)));
        assert_eq!(
            openrouter_limits(&serde_json::json!({ "data": { "endpoints": [] } })),
            None
        );
    }

    #[test]
    fn openrouter_endpoints_path_names_author_and_slug() {
        assert_eq!(
            openrouter_endpoints_path("openai/gpt-4").as_deref(),
            Some("v1/models/openai/gpt-4/endpoints")
        );
        assert_eq!(
            openrouter_endpoints_path("meta-llama/llama-4:free").as_deref(),
            Some("v1/models/meta-llama/llama-4:free/endpoints")
        );
        assert_eq!(openrouter_endpoints_path("gpt-4"), None);
    }

    /// Only `OpenRouter`'s catalog is a gateway's: every other engine's
    /// listed window is its own word.
    #[test]
    fn only_openrouters_listed_windows_are_advertised() {
        assert!(lists_advertised_windows(Engine::OpenRouter));
        for engine in Engine::ALL {
            assert_eq!(
                lists_advertised_windows(engine),
                engine == Engine::OpenRouter,
                "{engine:?}"
            );
        }
    }

    #[test]
    fn openrouter_requests_turn_compression_off_once() {
        let mut body = serde_json::json!({ "model": "openai/gpt-4" });
        openrouter_disable_compression(&mut body);
        openrouter_disable_compression(&mut body);
        assert_eq!(
            body["plugins"],
            serde_json::json!([{ "id": "context-compression", "enabled": false }])
        );
        // A request that names the plugin keeps its own choice.
        let mut chosen = serde_json::json!({
            "plugins": [{ "id": "web" }, { "id": "context-compression", "enabled": true }]
        });
        openrouter_disable_compression(&mut chosen);
        assert_eq!(chosen["plugins"].as_array().map(Vec::len), Some(2));
    }
}
