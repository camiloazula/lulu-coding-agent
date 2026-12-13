//! Recognising an engine from its model list, headers and probes, and generic servers.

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
