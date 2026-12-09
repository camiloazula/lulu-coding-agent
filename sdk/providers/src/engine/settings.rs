//! What a person sets on each engine (`docs/design/engines.md`): the
//! address it listens on by default, and the setting that sizes its window.
//! `/model` offers the first when an engine is picked with no `base_url`,
//! and names the second beside a window the engine reports, so the person
//! knows where to change it; lulu never changes an engine's settings.

use model::{BackendProtocol, Engine};

/// The `base_url` an engine listens on by default for `provider`'s protocol,
/// if it serves that protocol and has a usual address. The official clouds
/// have none: their endpoint is the provider's own, with `base_url` unset.
#[must_use]
pub fn preset_base_url(engine: Engine, provider: BackendProtocol) -> Option<&'static str> {
    let (openai, anthropic) = match engine {
        Engine::Omlx => ("http://localhost:8000/v1", Some("http://localhost:8000")),
        Engine::Ollama => ("http://localhost:11434/v1", Some("http://localhost:11434")),
        Engine::LmStudio => ("http://localhost:1234/v1", Some("http://localhost:1234")),
        Engine::LlamaCpp => ("http://localhost:9931/v1", Some("http://localhost:9931")),
        Engine::MlxLm => ("http://localhost:8080/v1", None),
        Engine::Vllm => ("http://localhost:8000/v1", Some("http://localhost:8000")),
        Engine::Sglang => ("http://localhost:30000/v1", Some("http://localhost:30000")),
        Engine::Splash => ("http://localhost:8000/v1", Some("http://localhost:8000")),
        Engine::OpenRouter => (
            "https://openrouter.ai/api/v1",
            Some("https://openrouter.ai/api"),
        ),
        Engine::Generic | Engine::Anthropic | Engine::OpenAi => return None,
    };
    match provider {
        BackendProtocol::OpenAi => Some(openai),
        BackendProtocol::Anthropic => anthropic,
    }
}

/// Whether `engine` serves `provider`'s protocol: each cloud speaks its
/// own, and `mlx_lm.server` serves no Anthropic Messages.
#[must_use]
pub fn serves(engine: Engine, provider: BackendProtocol) -> bool {
    match engine {
        Engine::Anthropic => provider == BackendProtocol::Anthropic,
        Engine::OpenAi => provider == BackendProtocol::OpenAi,
        Engine::MlxLm => provider == BackendProtocol::OpenAi,
        _ => true,
    }
}

/// The engine's own setting that sizes the window it enforces, in the words
/// its docs use. `None` for an engine with no such setting lulu knows of
/// (the clouds, `mlx_lm.server`, which enforces none, and the generic one).
#[must_use]
pub fn window_knob(engine: Engine) -> Option<&'static str> {
    match engine {
        Engine::Omlx => Some("the model's max context window in oMLX's settings"),
        Engine::Ollama => Some("num_ctx (the model's parameter, or OLLAMA_CONTEXT_LENGTH)"),
        Engine::LmStudio => Some("the context length the model is loaded with"),
        Engine::LlamaCpp => Some("--ctx-size when llama-server starts"),
        Engine::Vllm => Some("--max-model-len when vLLM starts"),
        Engine::Sglang => Some("--context-length when SGLang starts"),
        Engine::Splash => Some("--max-context when Splash starts"),
        Engine::OpenRouter
        | Engine::Generic
        | Engine::Anthropic
        | Engine::OpenAi
        | Engine::MlxLm => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_follow_the_protocols_an_engine_serves() {
        assert_eq!(
            preset_base_url(Engine::Ollama, BackendProtocol::OpenAi),
            Some("http://localhost:11434/v1")
        );
        assert_eq!(
            preset_base_url(Engine::Omlx, BackendProtocol::Anthropic),
            Some("http://localhost:8000")
        );
        assert_eq!(
            preset_base_url(Engine::MlxLm, BackendProtocol::Anthropic),
            None,
            "mlx_lm.server serves no Anthropic Messages"
        );
        for engine in [Engine::Anthropic, Engine::OpenAi, Engine::Generic] {
            for provider in BackendProtocol::ALL {
                assert_eq!(preset_base_url(engine, provider), None, "{engine:?}");
            }
        }
        // Every OpenAI-protocol preset ends in `/v1`; no Anthropic one does.
        for engine in Engine::ALL {
            if let Some(url) = preset_base_url(engine, BackendProtocol::OpenAi) {
                assert!(url.ends_with("/v1"), "{url}");
            }
            if let Some(url) = preset_base_url(engine, BackendProtocol::Anthropic) {
                assert!(!url.ends_with("/v1"), "{url}");
            }
        }
    }

    #[test]
    fn each_cloud_speaks_its_own_protocol() {
        assert!(serves(Engine::Anthropic, BackendProtocol::Anthropic));
        assert!(!serves(Engine::Anthropic, BackendProtocol::OpenAi));
        assert!(!serves(Engine::OpenAi, BackendProtocol::Anthropic));
        assert!(!serves(Engine::MlxLm, BackendProtocol::Anthropic));
        assert!(serves(Engine::Ollama, BackendProtocol::Anthropic));
        // A preset is offered only where the engine serves the protocol.
        for engine in Engine::ALL {
            for provider in BackendProtocol::ALL {
                if preset_base_url(engine, provider).is_some() {
                    assert!(serves(engine, provider), "{engine:?} {provider:?}");
                }
            }
        }
    }

    #[test]
    fn every_local_engine_with_a_window_names_its_knob() {
        for engine in [
            Engine::Omlx,
            Engine::Ollama,
            Engine::LmStudio,
            Engine::LlamaCpp,
            Engine::Vllm,
            Engine::Sglang,
            Engine::Splash,
        ] {
            assert!(window_knob(engine).is_some(), "{engine:?}");
        }
        assert_eq!(window_knob(Engine::MlxLm), None);
        assert_eq!(window_knob(Engine::Anthropic), None);
    }
}
