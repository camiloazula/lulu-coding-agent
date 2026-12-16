//! The engine table: each engine's measured facts, thinking rows, and enforcement.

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

/// `mlx_lm`'s whole profile is measured (#226, 2026-10-10): no window is
/// enforced, nothing is cut, no request is counted, the cache is reported over
/// a whole-prompt count, and effort and a cap are ignored. `sources()` names
/// every field, so a field added later cannot escape this check.
#[test]
fn mlx_lm_is_measured_in_every_field() {
    let profile = engine_profile(Engine::MlxLm);
    assert_eq!(profile.sources(), [FactSource::Measured; 10], "{profile:?}");
    assert_eq!(profile.enforcement.value(), Some(Enforcement::NoLimit));
    assert_eq!(profile.stops_at_window.value(), Some(false));
    assert_eq!(profile.silent_cut.value(), Some(SilentCut::Never));
    assert_eq!(profile.counts_requests.value(), Some(false));
}

/// llama.cpp's whole profile is measured (#221, 2026-10-29), over both APIs
/// and two chat templates: it refuses the prompt alone, stops at the window,
/// never cuts, counts a whole request, and reports the cached prefix over a
/// whole-prompt count. `sources()` names every field.
#[test]
fn llamacpp_is_measured_in_every_field() {
    let profile = engine_profile(Engine::LlamaCpp);
    assert_eq!(profile.sources(), [FactSource::Measured; 10], "{profile:?}");
    assert_eq!(
        profile.enforcement.value(),
        Some(Enforcement::RejectsPrompt)
    );
    assert_eq!(profile.stops_at_window.value(), Some(true));
    assert_eq!(profile.silent_cut.value(), Some(SilentCut::Never));
    assert_eq!(profile.counts_requests.value(), Some(true));
    assert_eq!(profile.cost.reports_cached_tokens.value(), Some(true));
    assert_eq!(profile.cost.prompt_count_includes_cache.value(), Some(true));
}

/// oMLX's whole profile is measured (#225): the window rows on 2026-10-10,
/// the rest on 2026-10-02, -03 and -05. `sources()` names every field, so
/// a field added later cannot escape this check.
#[test]
fn omlx_is_measured_in_every_field() {
    let profile = engine_profile(Engine::Omlx);
    assert_eq!(profile.sources(), [FactSource::Measured; 10], "{profile:?}");
    assert_eq!(profile.stops_at_window.value(), Some(false));
    assert_eq!(profile.silent_cut.value(), Some(SilentCut::Never));
}

/// The cost facts are known only for oMLX (cached tokens confirmed live on
/// 2026-10-03, over Chat Completions: `thinking::profile_on` reads false
/// over Messages, #366) and vLLM (2026-10-08: no `cached_tokens` unless the server
/// is launched with `--enable-prompt-tokens-details`, and a prompt count
/// that includes the cached prefix) and `mlx_lm` (2026-10-10: `cached_tokens`
/// over a whole-prompt count) and llama.cpp (2026-10-29: the same, over both
/// APIs); on the rest they are unknown.
#[test]
fn cost_is_known_only_for_the_checked_engines() {
    for engine in Engine::ALL {
        let cost = engine_profile(engine).cost;
        let expected = if matches!(
            engine,
            Engine::Omlx | Engine::Vllm | Engine::MlxLm | Engine::LlamaCpp
        ) {
            FactSource::Measured
        } else {
            FactSource::Unknown
        };
        assert_eq!(cost.reports_cached_tokens.source(), expected, "{engine}");
        assert_eq!(
            cost.prompt_count_includes_cache.source(),
            expected,
            "{engine}"
        );
    }
    let vllm = engine_profile(Engine::Vllm).cost;
    assert_eq!(vllm.reports_cached_tokens.value(), Some(false));
    assert_eq!(vllm.prompt_count_includes_cache.value(), Some(true));
    let mlx_lm = engine_profile(Engine::MlxLm).cost;
    assert_eq!(mlx_lm.reports_cached_tokens.value(), Some(true));
    assert_eq!(mlx_lm.prompt_count_includes_cache.value(), Some(true));
}

/// Each engine's thinking row, as its spec states it (`docs/design/engines/`)
/// or as it was measured: oMLX measured on 2026-10-05 and vLLM on
/// 2026-10-08 and `mlx_lm` on 2026-10-10 and llama.cpp on 2026-10-29; `SGLang`
/// documented (an off switch, no cap); Ollama only the effort hint; LM Studio and the three clouds
/// nothing a profile per engine can hold (their controls differ per
/// model). Everything else unknown.
#[test]
fn each_engines_thinking_row_is_what_its_spec_states() {
    use model::Fact::{Documented, Measured, Unknown};
    // (off, cap, effort, toggle)
    let row = |engine: Engine| match engine {
        Engine::Omlx => (
            Measured(true),
            Measured(true),
            Measured(false),
            Measured(true),
        ),
        Engine::LlamaCpp => (
            Measured(true),
            Measured(true),
            Measured(true),
            Measured(true),
        ),
        Engine::MlxLm => (
            Measured(true),
            Measured(false),
            Measured(false),
            Measured(true),
        ),
        Engine::Sglang => (
            Documented(true),
            Documented(false),
            Documented(true),
            Documented(true),
        ),
        Engine::Splash => (
            Documented(true),
            Documented(true),
            Documented(true),
            Documented(true),
        ),
        Engine::Vllm => (
            Measured(true),
            Measured(true),
            Measured(true),
            Measured(true),
        ),
        Engine::Ollama => (Unknown, Unknown, Documented(true), Unknown),
        _ => (Unknown, Unknown, Unknown, Unknown),
    };
    for engine in Engine::ALL {
        let thinking = engine_profile(engine).thinking;
        assert_eq!(
            (
                thinking.off,
                thinking.token_limit,
                thinking.effort,
                thinking.toggle
            ),
            row(engine),
            "{engine}"
        );
    }
    // An off switch needs the toggle too: oMLX, vLLM, `mlx_lm`, llama.cpp
    // and `SGLang` have one, Ollama (effort only) does not.
    for engine in Engine::ALL {
        let expected = matches!(
            engine,
            Engine::Omlx
                | Engine::Vllm
                | Engine::LlamaCpp
                | Engine::MlxLm
                | Engine::Sglang
                | Engine::Splash
        );
        assert_eq!(
            engine_profile(engine).thinking.has_off_switch(),
            expected,
            "{engine}"
        );
    }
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
    crate::engine::remember_engine(BackendProtocol::Anthropic, messages, Engine::Sglang);
    // Over Messages `SGLang`'s thinking control is not stated: the model
    // reports the profile with no off switch, whatever the engine has on
    // Chat Completions.
    assert_eq!(
        claude.engine_profile(),
        crate::engine::profile_on(BackendProtocol::Anthropic, Engine::Sglang)
    );
    assert!(!claude.engine_profile().thinking.has_off_switch());
    assert_eq!(
        claude.engine_profile().enforcement,
        engine_profile(Engine::Sglang).enforcement
    );
}

/// A profile claims an off switch over an API only where the adapter writes
/// the off instruction on it: oMLX, vLLM, Splash and llama.cpp on both, `mlx_lm` and
/// `SGLang` on Chat Completions only, nobody else.
#[test]
fn an_off_switch_is_claimed_only_where_the_adapter_writes_it() {
    for engine in Engine::ALL {
        for protocol in [BackendProtocol::OpenAi, BackendProtocol::Anthropic] {
            let expected = matches!(
                (engine, protocol),
                (
                    Engine::Omlx | Engine::Vllm | Engine::LlamaCpp | Engine::Splash,
                    _
                ) | (Engine::MlxLm | Engine::Sglang, BackendProtocol::OpenAi)
            );
            assert_eq!(
                crate::engine::profile_on(protocol, engine)
                    .thinking
                    .has_off_switch(),
                expected,
                "{engine} over {protocol:?}"
            );
        }
    }
}

/// Only oMLX, vLLM, `mlx_lm`, `SGLang` and llama.cpp have a measured fact: the
/// engines checked live. Ollama's run (#220) is recorded in its
/// doc only: its facts were checked over Chat Completions alone, so the profile row stays documented (the promotion rule in docs/design/engines.md, "Engine profiles").
#[test]
fn only_the_checked_engines_have_measured_facts() {
    for engine in Engine::ALL {
        let measured = engine_profile(engine)
            .sources()
            .contains(&FactSource::Measured);
        assert_eq!(
            measured,
            matches!(
                engine,
                Engine::Omlx | Engine::Vllm | Engine::MlxLm | Engine::Sglang | Engine::LlamaCpp
            ),
            "{engine}"
        );
    }
}

/// The facts the window handling rests on agree with the design doc's
/// table of how engines enforce a window.
#[test]
fn enforcement_matches_the_design_table() {
    let kind = |engine| engine_profile(engine).enforcement.value();
    for engine in [
        Engine::Omlx,
        Engine::LlamaCpp,
        Engine::Splash,
        Engine::Anthropic,
    ] {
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
