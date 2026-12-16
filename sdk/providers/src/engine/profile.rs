//! The engine table: what lulu knows about each engine, each fact tagged with
//! where it came from (`docs/design/engines.md`, "Engine profiles").
//!
//! A fact is **measured** only where a `live` fixture or the design doc's
//! measurements record it (oMLX's, vLLM's, `mlx_lm`'s and `SGLang`'s rows); **documented**
//! where the engine's file in `docs/design/engines/` states it from docs or source; **unknown**
//! otherwise, and unknown means today's behaviour: nothing here changes a
//! request.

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
            token_limit: Fact::Measured(true),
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
            token_limit: Fact::Measured(true),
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
/// only: a model with rotating caches (Gemma, Mistral variants) is untested.
/// It has no count endpoint (404) and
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
            token_limit: Fact::Measured(false),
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
            token_limit: Fact::Measured(true),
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
            token_limit: Fact::Documented(false),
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
            token_limit: Fact::Documented(true),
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
mod tests;
