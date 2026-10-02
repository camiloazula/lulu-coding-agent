//! Recognising the engine behind an endpoint from what it answers
//! (`docs/design/engines.md`, "Detection").
//!
//! The rules the research forced:
//! - **shape, never status**: LM Studio answers `200` to unknown paths, and
//!   several engines emulate each other's endpoints (`KoboldCpp`, `LocalAI` and
//!   `SGLang` answer Ollama's `/api/tags`; `KoboldCpp` and `TabbyAPI` answer
//!   llama.cpp's `/props`), so a probe counts only when its body has the
//!   engine's own shape;
//! - **the model list first**: its `owned_by` and the response headers settle
//!   most engines with no further request;
//! - **never a port or a model name**.

use model::Engine;
use reqwest::header::HeaderMap;
use serde_json::Value;

/// The creation time `LiteLLM` stamps on every listed model
/// (`DEFAULT_MODEL_CREATED_AT_TIME`, `docs/design/engines/litellm.md`).
const LITELLM_CREATED: u64 = 1_677_610_602;

/// The engine a model list and its response headers name, if they settle it.
pub(crate) fn from_models(models: &Value, headers: &HeaderMap) -> Option<Engine> {
    let items: &[Value] = models
        .get("data")
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice);
    let owned_by = |name: &str| {
        items
            .iter()
            .any(|item| item.get("owned_by").and_then(Value::as_str) == Some(name))
    };
    let header = |name: &str| {
        headers
            .get(name)
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default()
            .to_ascii_lowercase()
    };

    // Servers lulu knows but handles generically (`docs/design/engines/others.md`),
    // settled here so no rule below claims them and no probe is sent:
    // TabbyAPI copies llama.cpp's `/props`; Docker Model Runner and Lemonade
    // front llama.cpp; vllm-mlx is its own MLX server.
    if ["tabbyAPI", "docker", "lemonade", "vllm-mlx"]
        .into_iter()
        .any(owned_by)
    {
        return Some(Engine::Generic);
    }
    for (owner, engine) in [
        ("omlx", Engine::Omlx),
        ("koboldcpp", Engine::KoboldCpp),
        ("vllm", Engine::Vllm),
        ("sglang", Engine::Sglang),
        ("library", Engine::Ollama),
    ] {
        if owned_by(owner) {
            return Some(engine);
        }
    }
    // Jan's proxy names the backend with a dot, and stamps `created: 1`.
    let jan_stamp = items.iter().any(|item| {
        item.get("created").and_then(Value::as_u64) == Some(1)
            && matches!(
                item.get("owned_by").and_then(Value::as_str),
                Some("mlx" | "remote")
            )
    });
    if owned_by("llama.cpp") || jan_stamp {
        return Some(Engine::Jan);
    }
    if owned_by("llamacpp") || header("server").starts_with("llama.cpp") {
        return Some(Engine::LlamaCpp);
    }
    if headers
        .keys()
        .any(|name| name.as_str().starts_with("x-litellm"))
    {
        return Some(Engine::LiteLlm);
    }
    // LiteLLM's list without its headers: every item stamped with LiteLLM's
    // default creation time, with its own limit fields.
    let litellm_stamp = !items.is_empty()
        && items.iter().all(|item| {
            item.get("created").and_then(Value::as_u64) == Some(LITELLM_CREATED)
                && item.get("max_input_tokens").is_some()
        });
    if litellm_stamp {
        return Some(Engine::LiteLlm);
    }
    let catalog = items
        .iter()
        .any(|item| item.get("canonical_slug").is_some() && item.get("top_provider").is_some());
    if catalog {
        return Some(Engine::OpenRouter);
    }
    // mlx_lm.server: Python's `BaseHTTP` server and bare items.
    let bare = !items.is_empty() && items.iter().all(|item| item.get("owned_by").is_none());
    if bare && header("server").starts_with("basehttp") {
        return Some(Engine::MlxLm);
    }
    None
}

/// A probe for an engine the model list did not settle: the path, relative
/// to the server's root, and the engine whose shape the answer must have.
/// `LocalAI` goes first: it can answer Ollama's root text too.
pub(crate) const PROBES: [(&str, Engine); 4] = [
    (".well-known/localai.json", Engine::LocalAi),
    ("info", Engine::Tgi),
    ("api/v1/models", Engine::LmStudio),
    ("", Engine::Ollama),
];

/// Whether a probe's answer has `engine`'s own shape.
pub(crate) fn probe_matches(engine: Engine, status: u16, body: &str) -> bool {
    if status != 200 {
        return false;
    }
    let json = || serde_json::from_str::<Value>(body).ok();
    match engine {
        Engine::LocalAi => json().is_some_and(|value| {
            value.get("version").is_some()
                && (value.get("endpoints").is_some() || value.get("capabilities").is_some())
        }),
        Engine::Tgi => json().is_some_and(|value| {
            value.get("router").and_then(Value::as_str) == Some("text-generation-router")
        }),
        Engine::LmStudio => json().is_some_and(|value| {
            value
                .get("models")
                .and_then(Value::as_array)
                .is_some_and(|models| {
                    !models.is_empty()
                        && models
                            .iter()
                            .all(|model| model.get("loaded_instances").is_some_and(Value::is_array))
                })
        }),
        Engine::Ollama => body.trim() == "Ollama is running",
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use reqwest::header::{HeaderName, HeaderValue};

    fn fixture(path: &str) -> String {
        std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/engines")
                .join(path),
        )
        .unwrap_or_else(|error| panic!("{path}: {error}"))
    }

    fn json(path: &str) -> Value {
        serde_json::from_str(&fixture(path)).unwrap_or_else(|error| panic!("{path}: {error}"))
    }

    fn headers(pairs: &[(&'static str, &'static str)]) -> HeaderMap {
        let mut map = HeaderMap::new();
        for (name, value) in pairs {
            map.insert(
                HeaderName::from_static(name),
                HeaderValue::from_static(value),
            );
        }
        map
    }

    /// Every engine's recorded model list (and the headers its research
    /// names) settles to that engine, or to nothing when it needs a probe.
    #[test]
    fn each_engines_model_list_names_it() {
        let none = HeaderMap::new();
        for (path, extra, engine) in [
            ("omlx/models.json", none.clone(), Some(Engine::Omlx)),
            ("vllm/models.json", none.clone(), Some(Engine::Vllm)),
            ("sglang/models.json", none.clone(), Some(Engine::Sglang)),
            (
                "koboldcpp/models.json",
                none.clone(),
                Some(Engine::KoboldCpp),
            ),
            ("ollama/models.json", none.clone(), Some(Engine::Ollama)),
            ("jan/models.json", none.clone(), Some(Engine::Jan)),
            (
                "llamacpp/models.json",
                headers(&[("server", "llama.cpp")]),
                Some(Engine::LlamaCpp),
            ),
            (
                "litellm/models.json",
                headers(&[("x-litellm-version", "1.103.2")]),
                Some(Engine::LiteLlm),
            ),
            (
                "openrouter/models.json",
                none.clone(),
                Some(Engine::OpenRouter),
            ),
            (
                "mlx-lm/models.json",
                headers(&[("server", "BaseHTTP/0.6 Python/3.12.7")]),
                Some(Engine::MlxLm),
            ),
            // These need a probe: their lists name nothing distinctive.
            ("localai/models.json", none.clone(), None),
            ("tgi/models.json", none.clone(), None),
            ("lmstudio/models.json", none, None),
        ] {
            assert_eq!(from_models(&json(path), &extra), engine, "{path}");
        }
    }

    /// `LiteLLM`'s list says `owned_by: "openai"`, like the cloud: its headers
    /// or its creation stamp tell it apart; a cloud-like list is not claimed.
    #[test]
    fn litellm_is_told_apart_from_the_cloud() {
        assert_eq!(
            from_models(&json("litellm/models.json"), &HeaderMap::new()),
            Some(Engine::LiteLlm)
        );
        assert_eq!(
            from_models(&json("openai/models.json"), &HeaderMap::new()),
            None
        );
    }

    /// Servers lulu handles generically settle at once, with no probe.
    #[test]
    fn known_generic_servers_settle_without_probes() {
        for owner in ["docker", "lemonade", "vllm-mlx", "tabbyAPI"] {
            let list = serde_json::json!({ "data": [{ "id": "m", "owned_by": owner }] });
            assert_eq!(
                from_models(&list, &HeaderMap::new()),
                Some(Engine::Generic),
                "{owner}"
            );
        }
    }

    #[test]
    fn tabby_is_not_mistaken_for_llama_cpp() {
        let tabby = serde_json::json!({
            "data": [{ "id": "m", "owned_by": "tabbyAPI", "meta": { "n_ctx_train": 131_072 } }]
        });
        assert_eq!(
            from_models(&tabby, &headers(&[("server", "llama.cpp")])),
            Some(Engine::Generic)
        );
    }

    /// A probe counts only when its answer has the engine's shape: LM Studio
    /// answers 200 to anything, and engines emulate each other's paths.
    #[test]
    fn a_probe_counts_only_with_the_engines_shape() {
        assert!(probe_matches(
            Engine::LocalAi,
            200,
            &fixture("localai/well-known.json")
        ));
        assert!(probe_matches(Engine::Tgi, 200, &fixture("tgi/info.json")));
        assert!(probe_matches(
            Engine::LmStudio,
            200,
            &fixture("lmstudio/api-v1-models.json")
        ));
        assert!(probe_matches(
            Engine::Ollama,
            200,
            &fixture("ollama/root.txt")
        ));
        // Wrong shapes, wrong statuses.
        assert!(!probe_matches(Engine::Tgi, 404, &fixture("tgi/info.json")));
        assert!(!probe_matches(
            Engine::LmStudio,
            200,
            &fixture("omlx/models.json")
        ));
        assert!(!probe_matches(
            Engine::LocalAi,
            200,
            &fixture("localai/version.json")
        ));
        assert!(!probe_matches(
            Engine::Ollama,
            200,
            "<html>LM Studio</html>"
        ));
        // KoboldCpp's Ollama emulation is no Ollama root.
        assert!(!probe_matches(
            Engine::LmStudio,
            200,
            &fixture("koboldcpp/api-tags.json")
        ));
    }
}
