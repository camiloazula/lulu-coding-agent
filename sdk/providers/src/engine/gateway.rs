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
mod tests;
