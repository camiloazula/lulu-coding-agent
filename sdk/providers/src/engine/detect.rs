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
mod tests;
