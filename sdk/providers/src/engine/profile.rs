//! The engine table: what lulu knows about each engine, each fact tagged with
//! where it came from (`docs/design/engines.md`, "Engine profiles").
//!
//! A fact is **measured** only where a `live` fixture or the design doc's
//! measurements record it (oMLX's, vLLM's, `mlx_lm`'s and `SGLang`'s rows); **documented**
//! where the engine's file in `docs/design/engines/` states it from docs or source; **unknown**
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
        Engine::Splash => splash(),
        Engine::Anthropic => anthropic(),
        Engine::OpenAi => openai(),
        Engine::OpenRouter => openrouter(),
    }
}

/// oMLX 0.7.0, every fact measured. The prompt refusal and the count endpoint
/// are recorded in `live` fixtures; `cached_tokens` was confirmed live on Chat
/// Completions on 2026-10-03 (the row is the Chat Completions one: over
/// Messages it reads false, `thinking::profile_on`, 2026-10-10); the
/// thinking row was measured on 2026-10-05: Chat Completions
/// `chat_template_kwargs.enable_thinking: false` turns it off, Messages
/// `thinking: {type: disabled}` and `{type: enabled, budget_tokens}` turn it
/// off and cap it, and `reasoning_effort` / `output_config.effort` are
/// ignored (re-checked on 2026-10-10 over both APIs and two chat templates).
/// The window rows were measured on 2026-10-10 (#225): a 252,929-token prompt
/// was counted whole, and a reply ran on to 262,542 tokens in all, 398 past the
/// 262,144 window, until `max_tokens` ended it.
const fn omlx() -> EngineProfile {
    EngineProfile {
        enforcement: Fact::Measured(Enforcement::RejectsPrompt),
        stops_at_window: Fact::Measured(false),
        silent_cut: Fact::Measured(SilentCut::Never),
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
/// Thinking: only the effort hint is documented (`reasoning_effort` becomes
/// `think`, `docs/design/engines/ollama.md`, `openai/openai.go` 766-776); how
/// to turn it off through the OpenAI-compatible API is not, so that stays
/// unknown in this row (one row serves every Ollama model). The off switch is
/// read per model from `/api/show` (`listed_thinking::ollama_thinking`).
const fn ollama() -> EngineProfile {
    EngineProfile {
        enforcement: Fact::Documented(Enforcement::CutsPrompt),
        stops_at_window: Fact::Documented(false),
        silent_cut: Fact::Documented(SilentCut::Always),
        counts_requests: Fact::Documented(false),
        cost: TokenCost::UNKNOWN,
        thinking: ThinkingControl {
            effort: Fact::Documented(true),
            ..ThinkingControl::UNKNOWN
        },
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

/// llama.cpp `llama-server` b11960 (0.8.0), every fact measured on 2026-10-29
/// (#221, `docs/design/engines/llamacpp.md`, "Measured";
/// `tests/fixtures/engines/llamacpp/`), over Chat Completions and Messages, on
/// a Qwen-style template (`ornith-1.5:35b`) and gpt-oss's harmony template.
/// It refuses a prompt that reaches a slot's window, and only the prompt: a
/// prompt that fits with `max_tokens` past the window is taken, and the reply
/// stops at the window (context shift is off by default). A history over the
/// window is refused, never cut. It counts a whole request at
/// `/v1/chat/completions/input_tokens` and `/v1/messages/count_tokens`, and
/// reports the cached prefix over a prompt count that includes it.
/// Thinking: a reasoning budget of 0 turns it off on both templates (the
/// documented `reasoning_effort: "none"` does only where the template reads
/// `enable_thinking`), a budget caps it, and the effort level reaches the
/// template, which decides (gpt-oss's reads it; the Qwen-style one does not).
const fn llamacpp() -> EngineProfile {
    EngineProfile {
        enforcement: Fact::Measured(Enforcement::RejectsPrompt),
        stops_at_window: Fact::Measured(true),
        silent_cut: Fact::Measured(SilentCut::Never),
        counts_requests: Fact::Measured(true),
        cost: TokenCost {
            reports_cached_tokens: Fact::Measured(true),
            prompt_count_includes_cache: Fact::Measured(true),
        },
        thinking: ThinkingControl {
            off: Fact::Measured(true),
            cap: Fact::Measured(true),
            effort: Fact::Measured(true),
            toggle: Fact::Measured(true),
        },
    }
}

/// `mlx_lm.server` 0.32.0, every fact measured on 2026-10-10 (#226,
/// `docs/design/engines/mlx-lm.md`, "Measured"; `tests/fixtures/engines/mlx-lm/`).
/// It enforces no window: a 279,715-token prompt, 17,571 over the model's
/// 262,144, was taken whole, recalled from its first line, and a reply ran on
/// past the window until `max_tokens`. "Never cuts" is measured on Nemotron-H
/// only: a model with rotating caches (Gemma, Mistral variants) is untested
/// (`engines/mlx-lm.md`, "Open for the live check"). It has no count endpoint (404) and
/// reports `cached_tokens` over a prompt count that includes the cached prefix.
/// Thinking: `chat_template_kwargs.enable_thinking: false` turns it off,
/// `reasoning_effort` (every level) and the budget fields tried are ignored.
const fn mlx_lm() -> EngineProfile {
    EngineProfile {
        enforcement: Fact::Measured(Enforcement::NoLimit),
        stops_at_window: Fact::Measured(false),
        silent_cut: Fact::Measured(SilentCut::Never),
        counts_requests: Fact::Measured(false),
        cost: TokenCost {
            reports_cached_tokens: Fact::Measured(true),
            prompt_count_includes_cache: Fact::Measured(true),
        },
        thinking: ThinkingControl {
            off: Fact::Measured(true),
            cap: Fact::Measured(false),
            effort: Fact::Measured(false),
            toggle: Fact::Measured(true),
        },
    }
}

/// vLLM 0.31.0, measured live on 2026-10-08 (`docs/design/engines/vllm.md`,
/// "Measured"; `tests/fixtures/engines/vllm/`). It rejects prompt plus
/// `max_tokens` over the window, ends a reply at the window, cuts a prompt
/// only when a request opts in with `truncate_prompt_tokens`, and counts a
/// whole request at `/tokenize`. Its reply carries no `cached_tokens` unless
/// the server is launched with `--enable-prompt-tokens-details`, and its
/// prompt count includes a cached prefix. Thinking: `reasoning_effort:
/// "none"` turns it off, `thinking_token_budget` caps it (needs a launch with
/// `--reasoning-parser`), and the effort levels the model's chat template
/// lists shorten it.
const fn vllm() -> EngineProfile {
    EngineProfile {
        enforcement: Fact::Measured(Enforcement::RejectsPromptAndReply),
        stops_at_window: Fact::Measured(true),
        silent_cut: Fact::Measured(SilentCut::Never),
        counts_requests: Fact::Measured(true),
        cost: TokenCost {
            reports_cached_tokens: Fact::Measured(false),
            prompt_count_includes_cache: Fact::Measured(true),
        },
        thinking: ThinkingControl {
            off: Fact::Measured(true),
            cap: Fact::Measured(true),
            effort: Fact::Measured(true),
            toggle: Fact::Measured(true),
        },
    }
}

/// `SGLang`, measured live on 2026-10-14 (#224, a Metal-fork dev build with
/// one model, `docs/design/engines/sglang.md` "Measured"): a prompt plus
/// `max_tokens` over the window is refused up front on both routes, and a
/// prompt alone over it too; with no `max_tokens` a reply stops at the window
/// (`finish_reason: length` at 32,766 of 32,768); `/tokenize` and
/// `/v1/messages/count_tokens` both count a request. Those are the server's
/// own checks, the same for every model this build serves (the spec was
/// read from v0.5.21; the run was a Metal-fork dev build). The stop at the
/// window was checked on Chat Completions only, so it stays unknown here.
/// `--allow-auto-truncate` (off by default) makes it cut instead: documented,
/// the flag was not toggled. No cap: Chat Completions has no field, and Messages accepts
/// `budget_tokens` without enforcing it (`anthropic/serving.py`, logged as
/// unenforced). The thinking rows stay documented (`protocol.py` 899-911):
/// `none` did turn thinking off on the one model run, but a profile row is
/// per engine and the template decides, so a second model confirms it.
const fn sglang() -> EngineProfile {
    EngineProfile {
        enforcement: Fact::Measured(Enforcement::RejectsPromptAndReply),
        stops_at_window: Fact::Unknown,
        silent_cut: Fact::Documented(SilentCut::Configurable),
        counts_requests: Fact::Measured(true),
        cost: TokenCost::UNKNOWN,
        thinking: ThinkingControl {
            off: Fact::Documented(true),
            cap: Fact::Documented(false),
            effort: Fact::Documented(true),
            toggle: Fact::Documented(true),
        },
    }
}

/// Splash 1.8.0, every fact documented from its source
/// (`docs/design/engines/splash.md`; a live check on 2026-12-09 recorded its
/// model list, counts and window, and `tests/fixtures/engines/splash/` are
/// `live` for those and `source` for the rest): a prompt at or over the window is refused with HTTP 400
/// and only the prompt, generation stops at the window, nothing is cut, and
/// both APIs have a count endpoint. Thinking: Chat Completions takes
/// `reasoning_effort` (`none` turns it off) and `thinking_token_budget`;
/// Messages takes `thinking` (`disabled`, or `enabled` with `budget_tokens`)
/// and `output_config.effort`. Cost: not read.
const fn splash() -> EngineProfile {
    EngineProfile {
        enforcement: Fact::Documented(Enforcement::RejectsPrompt),
        stops_at_window: Fact::Documented(true),
        silent_cut: Fact::Documented(SilentCut::Never),
        counts_requests: Fact::Documented(true),
        cost: TokenCost::UNKNOWN,
        thinking: ThinkingControl {
            off: Fact::Documented(true),
            cap: Fact::Documented(true),
            effort: Fact::Documented(true),
            toggle: Fact::Documented(true),
        },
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
    /// APIs); the rest wait for epic #230.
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
        use model::Fact::{Documented as D, Measured as M, Unknown as U};
        // (off, cap, effort, toggle)
        let row = |engine: Engine| match engine {
            Engine::Omlx => (M(true), M(true), M(false), M(true)),
            Engine::LlamaCpp => (M(true), M(true), M(true), M(true)),
            Engine::MlxLm => (M(true), M(false), M(false), M(true)),
            Engine::Sglang => (D(true), D(false), D(true), D(true)),
            Engine::Splash => (D(true), D(true), D(true), D(true)),
            Engine::Vllm => (M(true), M(true), M(true), M(true)),
            Engine::Ollama => (U, U, D(true), U),
            _ => (U, U, U, U),
        };
        for engine in Engine::ALL {
            let thinking = engine_profile(engine).thinking;
            assert_eq!(
                (thinking.off, thinking.cap, thinking.effort, thinking.toggle),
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

    /// Only oMLX, vLLM, `mlx_lm`, `SGLang` and llama.cpp have a measured fact: the live
    /// checks done so far (epic #230). Ollama's run (#220) is recorded in its
    /// doc only: its facts were checked over Chat Completions alone, so the profile row stays documented (the promotion rule in docs/design/engines.md, "Engine profiles (#199)").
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
}
