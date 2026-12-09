//! Recognising the engine behind an endpoint from what it answers
//! (`docs/design/engines.md`, "Detection").
//!
//! The rules the research forced:
//! - **shape, never status**: LM Studio answers `200` to unknown paths, and
//!   several servers emulate an engine's endpoints (`SGLang` answers Ollama's
//!   `/api/tags`; `TabbyAPI` answers llama.cpp's `/props`), so a probe counts
//!   only when its body has the engine's own shape;
//! - **the model list first**: its `owned_by` and the response headers settle
//!   most engines with no further request;
//! - **never a port or a model name**.
//!
//! Only the engines with an adapter are named; any other server is
//! [`Engine::Generic`].

use model::Engine;
use reqwest::header::HeaderMap;
use serde_json::Value;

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
    // front llama.cpp; vllm-mlx is its own MLX server; a proxy that names its
    // backend `llama.cpp` (with a dot, as Jan's does; llama.cpp's own is
    // `llamacpp`) must not be taken for llama.cpp by a `Server` header it relays.
    if ["tabbyAPI", "docker", "lemonade", "vllm-mlx", "llama.cpp"]
        .into_iter()
        .any(owned_by)
    {
        return Some(Engine::Generic);
    }
    for (owner, engine) in [
        ("omlx", Engine::Omlx),
        ("vllm", Engine::Vllm),
        ("sglang", Engine::Sglang),
        ("splash", Engine::Splash),
        ("library", Engine::Ollama),
    ] {
        if owned_by(owner) {
            return Some(engine);
        }
    }
    if owned_by("llamacpp") || header("server").starts_with("llama.cpp") {
        return Some(Engine::LlamaCpp);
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

/// The shape of answer a probe looks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Shape {
    /// `LocalAI`'s well-known document. It is no engine lulu names, but it can
    /// answer Ollama's root text too, so it is recognised to keep it from being
    /// taken for Ollama: the server stays generic.
    LocalAi,
    LmStudio,
    Ollama,
}

impl Shape {
    /// The engine a matching answer settles.
    pub(crate) const fn engine(self) -> Engine {
        match self {
            Self::LocalAi => Engine::Generic,
            Self::LmStudio => Engine::LmStudio,
            Self::Ollama => Engine::Ollama,
        }
    }
}

/// A probe for an engine the model list did not settle: the path, relative
/// to the server's root, and the shape the answer must have. `LocalAI`'s goes
/// first, for the reason on [`Shape::LocalAi`].
pub(crate) const PROBES: [(&str, Shape); 3] = [
    (".well-known/localai.json", Shape::LocalAi),
    ("api/v1/models", Shape::LmStudio),
    ("", Shape::Ollama),
];

/// Whether a probe's answer has `shape`.
pub(crate) fn probe_matches(shape: Shape, status: u16, body: &str) -> bool {
    if status != 200 {
        return false;
    }
    let json = || serde_json::from_str::<Value>(body).ok();
    match shape {
        Shape::LocalAi => json().is_some_and(|value| {
            value.get("version").is_some()
                && (value.get("endpoints").is_some() || value.get("capabilities").is_some())
        }),
        Shape::LmStudio => json().is_some_and(|value| {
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
        Shape::Ollama => body.trim() == "Ollama is running",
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
            ("splash/models.json", none.clone(), Some(Engine::Splash)),
            // The headers a live 1.8.0 sent (2026-12-09), and whatever other
            // `Server` header it sends: its list names it.
            (
                "splash/models.json",
                headers(&[
                    ("server", "Splash"),
                    ("connection", "close"),
                    ("x-typesafe-request-id", "0"),
                ]),
                Some(Engine::Splash),
            ),
            (
                "splash/models.json",
                headers(&[("server", "uvicorn")]),
                Some(Engine::Splash),
            ),
            (
                "splash/models.json",
                headers(&[("server", "BaseHTTP/0.6")]),
                Some(Engine::Splash),
            ),
            ("ollama/models.json", none.clone(), Some(Engine::Ollama)),
            (
                "llamacpp/models.json",
                headers(&[("server", "llama.cpp")]),
                Some(Engine::LlamaCpp),
            ),
            (
                "openrouter/models.json",
                none.clone(),
                Some(Engine::OpenRouter),
            ),
            // The live list (a local directory's absolute path) and the one the
            // source builds from the Hugging Face cache.
            (
                "mlx-lm/models.json",
                headers(&[("server", "BaseHTTP/0.6 Python/3.14.8")]),
                Some(Engine::MlxLm),
            ),
            (
                "mlx-lm/models-hf-cache.json",
                headers(&[("server", "BaseHTTP/0.6 Python/3.12.7")]),
                Some(Engine::MlxLm),
            ),
            // These need a probe: their lists name nothing distinctive.
            ("lmstudio/models.json", none, None),
        ] {
            assert_eq!(from_models(&json(path), &extra), engine, "{path}");
        }
    }

    /// Servers that once had a name here settle to no engine: whatever their
    /// list or headers say, they are generic. (`LiteLLM`'s list says
    /// `owned_by: "openai"`, like the cloud, and is not claimed as one either.)
    #[test]
    fn servers_without_an_adapter_name_no_engine() {
        for (path, extra) in [
            (
                "generic/litellm-models.json",
                headers(&[("x-litellm-version", "1.103.2")]),
            ),
            ("generic/litellm-models.json", HeaderMap::new()),
            ("generic/koboldcpp-models.json", HeaderMap::new()),
            ("generic/localai-models.json", HeaderMap::new()),
            ("generic/tgi-models.json", HeaderMap::new()),
            ("openai/models.json", HeaderMap::new()),
        ] {
            assert_eq!(from_models(&json(path), &extra), None, "{path}");
        }
    }

    /// A proxy that names its backend `llama.cpp` (Jan's) is generic even when
    /// it relays llama.cpp's `Server` header; llama.cpp's own `owned_by` is
    /// `llamacpp`.
    #[test]
    fn a_proxy_relaying_llama_cpps_header_is_not_llama_cpp() {
        assert_eq!(
            from_models(&json("generic/jan-models.json"), &HeaderMap::new()),
            Some(Engine::Generic)
        );
        assert_eq!(
            from_models(
                &json("generic/jan-models.json"),
                &headers(&[("server", "llama.cpp")])
            ),
            Some(Engine::Generic)
        );
        assert_eq!(
            from_models(
                &json("llamacpp/models.json"),
                &headers(&[("server", "llama.cpp")])
            ),
            Some(Engine::LlamaCpp)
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
            Shape::LocalAi,
            200,
            &fixture("generic/localai-well-known.json")
        ));
        assert!(probe_matches(
            Shape::LmStudio,
            200,
            &fixture("lmstudio/api-v1-models.json")
        ));
        assert!(probe_matches(
            Shape::Ollama,
            200,
            &fixture("ollama/root.txt")
        ));
        // Wrong shapes, wrong statuses.
        assert!(!probe_matches(
            Shape::LocalAi,
            404,
            &fixture("generic/localai-well-known.json")
        ));
        assert!(!probe_matches(
            Shape::LocalAi,
            200,
            &fixture("generic/localai-version.json")
        ));
        assert!(!probe_matches(
            Shape::LmStudio,
            200,
            &fixture("omlx/models.json")
        ));
        assert!(!probe_matches(Shape::Ollama, 200, "<html>LM Studio</html>"));
        // KoboldCpp's Ollama emulation is no LM Studio list.
        assert!(!probe_matches(
            Shape::LmStudio,
            200,
            &fixture("generic/koboldcpp-api-tags.json")
        ));
    }

    /// The probes' answers settle to an engine, or keep a server generic that
    /// would otherwise be taken for one.
    #[test]
    fn a_probe_settles_to_its_engine_or_to_generic() {
        assert_eq!(Shape::LocalAi.engine(), Engine::Generic);
        assert_eq!(Shape::LmStudio.engine(), Engine::LmStudio);
        assert_eq!(Shape::Ollama.engine(), Engine::Ollama);
        assert_eq!(PROBES[0].1, Shape::LocalAi, "before Ollama's root");
    }
}
