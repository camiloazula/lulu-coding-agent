//! The engine table: what lulu knows about each engine, each fact tagged with
//! where it came from (`docs/design/engines.md`, "Engine profiles").
//!
//! A fact is **measured** only where a `live` fixture or the design doc's
//! measurements record it (oMLX's rows); **documented** where the engine's
//! file in `docs/design/engines/` states it from docs or source; **unknown**
//! otherwise, and unknown means today's behaviour: nothing here changes a
//! request. Turning documented into measured is epic #230.

use model::{Enforcement, Engine, EngineProfile, Fact, SilentCut, ThinkingControl, TokenCost};

/// What lulu records about `engine`.
#[must_use]
pub const fn engine_profile(engine: Engine) -> EngineProfile {
    match engine {
        Engine::Generic => EngineProfile::UNKNOWN,
        Engine::Omlx => omlx(),
        Engine::Ollama => ollama(),
        Engine::LmStudio => lmstudio(),
        Engine::LlamaCpp => llamacpp(),
        Engine::MlxLm => mlx_lm(),
        Engine::Vllm => vllm(),
        Engine::Sglang => sglang(),
        Engine::Anthropic => anthropic(),
        Engine::OpenAi => openai(),
        Engine::OpenRouter => openrouter(),
    }
}

/// oMLX 0.7.0. The prompt refusal and the count endpoint are recorded in
/// `live` fixtures; `cached_tokens` was confirmed live on 2026-10-03; the
/// thinking row was measured on 2026-10-05: Chat Completions
/// `chat_template_kwargs.enable_thinking: false` turns it off, Messages
/// `thinking: {type: disabled}` and `{type: enabled, budget_tokens}` turn it
/// off and cap it, and `reasoning_effort` / `output_config.effort` are
/// ignored.
const fn omlx() -> EngineProfile {
    EngineProfile {
        enforcement: Fact::Measured(Enforcement::RejectsPrompt),
        stops_at_window: Fact::Documented(false),
        silent_cut: Fact::Documented(SilentCut::Never),
        counts_requests: Fact::Measured(true),
        cost: TokenCost {
            reports_cached_tokens: Fact::Measured(true),
            prompt_count_includes_cache: Fact::Measured(true),
        },
        thinking: ThinkingControl {
            off: Fact::Measured(true),
            cap: Fact::Measured(true),
            effort: Fact::Measured(false),
            toggle: Fact::Measured(true),
        },
    }
}

/// Ollama 0.35.0: trims the oldest messages by default; no count endpoint.
const fn ollama() -> EngineProfile {
    EngineProfile {
        enforcement: Fact::Documented(Enforcement::CutsPrompt),
        stops_at_window: Fact::Documented(false),
        silent_cut: Fact::Documented(SilentCut::Always),
        counts_requests: Fact::Documented(false),
        cost: TokenCost::UNKNOWN,
        thinking: ThinkingControl::UNKNOWN,
    }
}

/// LM Studio 0.4.25: each model has an overflow policy (stop, truncate the
/// middle, rolling window) and the default is not confirmed, so the
/// enforcement is unknown; two of the three policies cut silently.
const fn lmstudio() -> EngineProfile {
    EngineProfile {
        enforcement: Fact::Unknown,
        stops_at_window: Fact::Unknown,
        silent_cut: Fact::Documented(SilentCut::Configurable),
        counts_requests: Fact::Documented(false),
        cost: TokenCost::UNKNOWN,
        thinking: ThinkingControl::UNKNOWN,
    }
}

/// llama.cpp server v0.5.0: rejects a prompt over a slot's window and stops
/// generating at it (context shift is off by default).
const fn llamacpp() -> EngineProfile {
    EngineProfile {
        enforcement: Fact::Documented(Enforcement::RejectsPrompt),
        stops_at_window: Fact::Documented(true),
        silent_cut: Fact::Documented(SilentCut::Never),
        counts_requests: Fact::Documented(true),
        cost: TokenCost::UNKNOWN,
        thinking: ThinkingControl::UNKNOWN,
    }
}

/// `mlx_lm.server` 0.32.0: no window enforced, no truncation, no count endpoint.
const fn mlx_lm() -> EngineProfile {
    EngineProfile {
        enforcement: Fact::Documented(Enforcement::NoLimit),
        stops_at_window: Fact::Documented(false),
        silent_cut: Fact::Documented(SilentCut::Never),
        counts_requests: Fact::Documented(false),
        cost: TokenCost::UNKNOWN,
        thinking: ThinkingControl::UNKNOWN,
    }
}

/// vLLM v0.30.0: rejects prompt plus `max_tokens` over the window; it cuts
/// only when a request opts in with `truncate_prompt_tokens`.
const fn vllm() -> EngineProfile {
    EngineProfile {
        enforcement: Fact::Documented(Enforcement::RejectsPromptAndReply),
        stops_at_window: Fact::Unknown,
        silent_cut: Fact::Documented(SilentCut::Never),
        counts_requests: Fact::Documented(true),
        cost: TokenCost::UNKNOWN,
        thinking: ThinkingControl::UNKNOWN,
    }
}

/// `SGLang` v0.5.21: rejects prompt plus `max_new_tokens` over the window;
/// `--allow-auto-truncate` makes it cut instead.
const fn sglang() -> EngineProfile {
    EngineProfile {
        enforcement: Fact::Documented(Enforcement::RejectsPromptAndReply),
        stops_at_window: Fact::Unknown,
        silent_cut: Fact::Documented(SilentCut::Configurable),
        counts_requests: Fact::Documented(true),
        cost: TokenCost::UNKNOWN,
        thinking: ThinkingControl::UNKNOWN,
    }
}

/// The Anthropic API: rejects a prompt over the window, ends a reply at it
/// with `model_context_window_exceeded`, never truncates silently.
const fn anthropic() -> EngineProfile {
    EngineProfile {
        enforcement: Fact::Documented(Enforcement::RejectsPrompt),
        stops_at_window: Fact::Documented(true),
        silent_cut: Fact::Documented(SilentCut::Never),
        counts_requests: Fact::Documented(true),
        cost: TokenCost::UNKNOWN,
        thinking: ThinkingControl::UNKNOWN,
    }
}

/// The `OpenAI` API: rejects up front; whether `max_completion_tokens` counts
/// toward the window is a live-check question, so it is read as the strict
/// kind, as the design doc does. Its count endpoint takes the Responses
/// shape only, so none is offered.
const fn openai() -> EngineProfile {
    EngineProfile {
        enforcement: Fact::Documented(Enforcement::RejectsPromptAndReply),
        stops_at_window: Fact::Unknown,
        silent_cut: Fact::Documented(SilentCut::Never),
        counts_requests: Fact::Documented(false),
        cost: TokenCost::UNKNOWN,
        thinking: ThinkingControl::UNKNOWN,
    }
}

/// `OpenRouter`: rejects prompt plus `max_tokens` over a routed endpoint's
/// window, but compresses a prompt on an endpoint of 8,192 tokens or less
/// unless the request opts out (lulu does).
const fn openrouter() -> EngineProfile {
    EngineProfile {
        enforcement: Fact::Documented(Enforcement::RejectsPromptAndReply),
        stops_at_window: Fact::Unknown,
        silent_cut: Fact::Documented(SilentCut::Configurable),
        counts_requests: Fact::Documented(false),
        cost: TokenCost::UNKNOWN,
        thinking: ThinkingControl::UNKNOWN,
    }
}

#[cfg(test)]
mod tests {
    use model::{BackendProtocol, FactSource};

    use super::*;
    use crate::engine::adapter::count_endpoint;

    /// Every engine has a profile and the generic one knows nothing: an
    /// unknown server keeps today's behaviour.
    #[test]
    fn the_generic_engine_knows_nothing() {
        assert_eq!(engine_profile(Engine::Generic), EngineProfile::UNKNOWN);
        for engine in Engine::ALL {
            if engine != Engine::Generic {
                assert_ne!(engine_profile(engine), EngineProfile::UNKNOWN, "{engine}");
            }
        }
    }

    /// The count endpoint fact agrees with the adapter: an engine is
    /// documented as counting exactly when an adapter names an endpoint for it
    /// under some protocol.
    #[test]
    fn the_counting_fact_agrees_with_the_adapter() {
        for engine in Engine::ALL {
            let has_endpoint = [BackendProtocol::Anthropic, BackendProtocol::OpenAi]
                .into_iter()
                .any(|protocol| count_endpoint(engine, protocol).is_some());
            let fact = engine_profile(engine).counts_requests;
            if engine == Engine::Generic {
                assert_eq!(fact, Fact::Unknown);
            } else {
                assert_eq!(fact.value(), Some(has_endpoint), "{engine}");
            }
        }
    }

    /// An enforcement that cuts the prompt is a silent cut, and a silent cut
    /// that is `Always` is the cutting enforcement.
    #[test]
    fn a_cutting_engine_says_so_in_both_facts() {
        for engine in Engine::ALL {
            let profile = engine_profile(engine);
            assert_eq!(
                profile.enforcement.value() == Some(Enforcement::CutsPrompt),
                profile.silent_cut.value() == Some(SilentCut::Always),
                "{engine}"
            );
        }
    }

    /// Thinking and cost start unknown everywhere but oMLX, whose thinking
    /// row was measured on 2026-10-05 and whose cached tokens were confirmed
    /// live on 2026-10-03; the other engines' thinking rows are ticket #208.
    #[test]
    fn thinking_and_cost_are_known_only_for_omlx() {
        for engine in Engine::ALL {
            let profile = engine_profile(engine);
            let facts = [
                profile.cost.reports_cached_tokens.source(),
                profile.cost.prompt_count_includes_cache.source(),
                profile.thinking.off.source(),
                profile.thinking.cap.source(),
                profile.thinking.effort.source(),
                profile.thinking.toggle.source(),
            ];
            let expected = if engine == Engine::Omlx {
                FactSource::Measured
            } else {
                FactSource::Unknown
            };
            assert!(facts.iter().all(|source| *source == expected), "{engine}");
        }
        let thinking = engine_profile(Engine::Omlx).thinking;
        assert_eq!(thinking.off.value(), Some(true));
        assert_eq!(thinking.cap.value(), Some(true));
        assert_eq!(thinking.toggle.value(), Some(true));
        assert_eq!(thinking.effort.value(), Some(false));
    }

    /// A model reports the profile of the engine its endpoint runs, and
    /// nothing while the engine is not known.
    #[test]
    fn a_model_reports_its_engines_profile() {
        use crate::{AnthropicProvider, OpenAIProvider};
        use model::Model;

        let endpoint = "http://profile-model.test/v1";
        let local = OpenAIProvider::with_base_url(endpoint, "k").model("qwen");
        assert_eq!(local.engine_profile(), EngineProfile::UNKNOWN);
        crate::engine::remember_engine(BackendProtocol::OpenAi, endpoint, Engine::Omlx);
        assert_eq!(local.engine_profile(), engine_profile(Engine::Omlx));

        let messages = "http://profile-model-anthropic.test";
        let claude = AnthropicProvider::with_base_url(messages, "k").model("claude");
        assert_eq!(claude.engine_profile(), EngineProfile::UNKNOWN);
        crate::engine::remember_engine(BackendProtocol::Anthropic, messages, Engine::LlamaCpp);
        assert_eq!(claude.engine_profile(), engine_profile(Engine::LlamaCpp));
    }

    /// Only oMLX has a measured fact.
    #[test]
    fn only_omlx_has_measured_facts() {
        for engine in Engine::ALL {
            let measured = engine_profile(engine)
                .sources()
                .contains(&FactSource::Measured);
            assert_eq!(measured, engine == Engine::Omlx, "{engine}");
        }
    }

    /// The facts the window handling rests on agree with the design doc's
    /// table of how engines enforce a window.
    #[test]
    fn enforcement_matches_the_design_table() {
        let kind = |engine| engine_profile(engine).enforcement.value();
        for engine in [Engine::Omlx, Engine::LlamaCpp, Engine::Anthropic] {
            assert_eq!(kind(engine), Some(Enforcement::RejectsPrompt), "{engine}");
        }
        for engine in [
            Engine::Vllm,
            Engine::Sglang,
            Engine::OpenRouter,
            Engine::OpenAi,
        ] {
            assert_eq!(
                kind(engine),
                Some(Enforcement::RejectsPromptAndReply),
                "{engine}"
            );
        }
        assert_eq!(kind(Engine::MlxLm), Some(Enforcement::NoLimit));
        assert_eq!(kind(Engine::Ollama), Some(Enforcement::CutsPrompt));
        assert_eq!(kind(Engine::LmStudio), None);
        assert_eq!(
            engine_profile(Engine::Ollama).stops_at_window,
            Fact::Documented(false)
        );
        for engine in [Engine::LlamaCpp, Engine::Anthropic] {
            assert_eq!(
                engine_profile(engine).stops_at_window.value(),
                Some(true),
                "{engine}"
            );
        }
        for engine in [
            Engine::Ollama,
            Engine::LmStudio,
            Engine::Sglang,
            Engine::OpenRouter,
        ] {
            assert_ne!(
                engine_profile(engine).silent_cut.value(),
                Some(SilentCut::Never),
                "{engine}"
            );
        }
    }
}
