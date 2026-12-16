//! The engine's own way to write a reasoning instruction
//! (`docs/design/engines.md`, "The engine writes the thinking setting").
//!
//! A request says what it means ([`model::Reasoning`]); the engine's adapter
//! writes it the way that engine honours, **only from a fact the engine's
//! profile holds** (measured or documented): an engine with no recorded fact
//! keeps today's request. An adapter *fails soft*: when the engine answers
//! HTTP 400 or 422 naming a field the adapter wrote, the request is sent once
//! more without the adapter's fields and a line is logged, so a wrong adapter
//! costs one extra request, not a failed turn.

use std::future::Future;

use model::{BackendProtocol, Engine, EngineProfile, ModelError, Reasoning, TokenCost};
use serde_json::{json, Value};

use super::{engine_profile, known_engine};

/// What an adapter wrote into a request body: the words an engine's error
/// uses to name those fields. Empty when nothing was written.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Written {
    names: &'static [&'static str],
}

impl Written {
    /// Whether nothing was written.
    pub(crate) fn is_empty(&self) -> bool {
        self.names.is_empty()
    }

    /// Whether `error` is the engine rejecting a field this adapter wrote:
    /// HTTP 400 or 422 whose words name one.
    pub(crate) fn rejected_by(&self, error: &ModelError) -> bool {
        let (ModelError::InvalidRequest { status, body } | ModelError::Http { status, body }) =
            error
        else {
            return false;
        };
        if !matches!(status, 400 | 422) {
            return false;
        }
        let body = body.to_ascii_lowercase();
        self.names.iter().any(|name| body.contains(name))
    }
}

/// The body `plain` with `reasoning` written the way the endpoint's engine
/// honours it, from the facts its profile holds, and what was written (so a
/// rejection of it can be told from any other 400). `None` when nothing is
/// written: no instruction, no known engine, no fact for it, or a body that
/// already says what the adapter would (a person's own `extra_body`): the
/// request then is `plain`, byte for byte.
pub(crate) fn write_reasoning(
    protocol: BackendProtocol,
    base_url: &str,
    model: &str,
    reasoning: Option<&Reasoning>,
    plain: &Value,
) -> Option<(Value, Written)> {
    let reasoning = reasoning?;
    let engine = known_engine(protocol, base_url)?;
    let mut with = plain.clone();
    let written = write_for(
        engine,
        &profile_of_model(protocol, base_url, engine, model),
        protocol,
        reasoning,
        &mut with,
    );
    (!written.is_empty() && with != *plain).then_some((with, written))
}

/// The profile of `engine` with the thinking control the endpoint's model
/// list published for `model`, for the engines whose control is per model
/// (Anthropic, `OpenRouter` and Ollama, `listed_thinking`). A model whose entry
/// listed nothing, or a list not read yet, keeps the engine's own row, which
/// is unknown for them.
fn profile_of_model(
    protocol: BackendProtocol,
    base_url: &str,
    engine: Engine,
    model: &str,
) -> EngineProfile {
    let mut profile = engine_profile(engine);
    if matches!(
        engine,
        Engine::Anthropic | Engine::OpenRouter | Engine::Ollama
    ) {
        if let Some(listed) = super::listed_thinking::listed(protocol, base_url, model) {
            profile.thinking = listed;
        }
    }
    profile
}

/// `profile` as seen over `protocol`: a thinking switch is claimed only where
/// the engine's adapter writes the off instruction on that API, the effort
/// hint is honoured as that API passes it on ([`effort_on`]), and the cost
/// facts are the ones that API reports ([`cost_on`]).
fn seen_on(protocol: BackendProtocol, engine: Engine, mut profile: EngineProfile) -> EngineProfile {
    let mut probe = json!({});
    if write_for(engine, &profile, protocol, &Reasoning::Off, &mut probe).is_empty() {
        profile.thinking.off = model::Fact::Unknown;
        profile.thinking.toggle = model::Fact::Unknown;
    }
    profile.thinking.effort = effort_on(protocol, engine, profile.thinking.effort);
    profile.cost = cost_on(protocol, engine, profile.cost);
    profile
}

/// Whether the engine honours the effort hint over `protocol`: its own fact,
/// except where one API drops the hint the other passes on. llama.cpp's
/// Messages converter maps `thinking` only and never `output_config.effort`
/// (measured 2026-10-29, #221: neither model's reasoning followed the level,
/// and ornith's `none` thought), so a Messages provider to it is offered and
/// sent no level.
const fn effort_on(
    protocol: BackendProtocol,
    engine: Engine,
    effort: model::Fact<bool>,
) -> model::Fact<bool> {
    if matches!(
        (engine, protocol),
        (Engine::LlamaCpp, BackendProtocol::Anthropic)
    ) {
        return model::Fact::Measured(false);
    }
    effort
}

/// The engine's cost facts as they hold over `protocol`. They are the engine's
/// own except where one API reports less than the other: oMLX 0.7.0 reports
/// the cached prefix over Chat Completions
/// (`usage.prompt_tokens_details.cached_tokens`) and never over Messages,
/// where `usage.cache_read_input_tokens` is 0 on every reply even though the
/// cache is hit (measured 2026-10-10, #366; `messages-effort-*.json` against
/// `chat-cached.json`). Its prompt count includes the cache on both. Nothing
/// here changes what a request carries.
const fn cost_on(protocol: BackendProtocol, engine: Engine, mut cost: TokenCost) -> TokenCost {
    if matches!(
        (engine, protocol),
        (Engine::Omlx, BackendProtocol::Anthropic)
    ) {
        cost.reports_cached_tokens = model::Fact::Measured(false);
    }
    cost
}

/// The profile of `engine` as seen over `protocol`: a thinking switch is
/// claimed only where the engine's adapter writes the off instruction on that
/// API (a person's own setting in `extra_body` still wins at the wire), so a
/// request that asks for `Off` is never reported as switchable when the body
/// would be today's. (`SGLang` serves Messages too, but its spec states the
/// off control for Chat Completions only; llama.cpp's budget of 0 was
/// measured on both.) The switch, the `effort` fact ([`effort_on`]) and the
/// cost facts ([`cost_on`]) are per API; the rest is the engine's.
pub fn profile_on(protocol: BackendProtocol, engine: Engine) -> EngineProfile {
    seen_on(protocol, engine, engine_profile(engine))
}

/// [`profile_on`] for one model of the endpoint `base_url`: the same profile
/// with the thinking control that endpoint's model list published for
/// `model`, where the engine's control is per model (Anthropic and
/// `OpenRouter` from their model lists, Ollama from `/api/show`). The answer
/// is read in the background when the model is loaded; until then, and for a model whose entry lists nothing, the model
/// is unknown and sends today's request.
pub fn profile_for(
    protocol: BackendProtocol,
    base_url: &str,
    engine: Engine,
    model: &str,
) -> EngineProfile {
    seen_on(
        protocol,
        engine,
        profile_of_model(protocol, base_url, engine, model),
    )
}

fn write_for(
    engine: Engine,
    profile: &EngineProfile,
    protocol: BackendProtocol,
    reasoning: &Reasoning,
    body: &mut Value,
) -> Written {
    match engine {
        Engine::Omlx => omlx(profile, protocol, reasoning, body),
        // Measured (#226 and #221).
        Engine::MlxLm => template_flag(profile, protocol, reasoning, body),
        Engine::LlamaCpp => llama_cpp(profile, protocol, reasoning, body),
        // Documented, run on one model (#224).
        Engine::Sglang => effort_none(profile, protocol, reasoning, body),
        Engine::Vllm => vllm(profile, protocol, reasoning, body),
        // Documented, not run row by row (`docs/design/engines/splash.md`): the
        // fields vLLM takes, and over Messages `adaptive` where no cap can be
        // written.
        Engine::Splash => splash(profile, protocol, reasoning, body),
        // The two clouds whose model lists publish the control per model: the
        // profile carries what the list said for this model (#323), and
        // nothing for a model that is not listed.
        Engine::Anthropic => anthropic_model(profile, protocol, reasoning, body),
        Engine::OpenRouter => openrouter_model(profile, protocol, reasoning, body),
        // Ollama's `/api/show` publishes the control per model too.
        Engine::Ollama => ollama_model(profile, protocol, reasoning, body),
        // Every other engine keeps today's request: its spec states no
        // control that holds for every model it serves (LM Studio's is on
        // its native API; `OpenAI`'s model list publishes no capability and
        // its `reasoning_effort` values differ by model, and a profile is per
        // engine), so no fact is recorded. See
        // `docs/design/engines.md`, "The other engines' thinking rows".
        _ => Written::default(),
    }
}

/// The smallest `budget_tokens` Anthropic accepts, and vLLM's Messages route
/// (`budget_tokens: int = Field(ge=1024)`).
const ANTHROPIC_MIN_BUDGET: usize = 1_024;

/// The smallest reasoning budget written to llama.cpp: on gpt-oss's template a
/// budget of 64 answered HTTP 500 in 4 of 16 requests (the reply after the
/// forced end of the reasoning did not parse), 256 in none of 20 (#221). The
/// plan's allowance shrinks this small near the window's end.
const LLAMA_CPP_MIN_BUDGET: usize = 256;

/// Whether a Messages body carries something Anthropic rejects beside
/// `thinking: {type: enabled}`: a forced tool (`tool_choice` `any` or
/// `tool`), a `temperature` other than 1, a `top_k`, or a `top_p` under 0.95.
fn rejects_enabled_thinking(body: &Value) -> bool {
    let forced_tool = body
        .get("tool_choice")
        .and_then(|choice| choice.get("type"))
        .and_then(Value::as_str)
        .is_some_and(|kind| matches!(kind, "any" | "tool"));
    let number = |key: &str| body.get(key).and_then(Value::as_f64);
    forced_tool
        || number("temperature").is_some_and(|temperature| (temperature - 1.0).abs() > f64::EPSILON)
        || body.get("top_k").is_some()
        || number("top_p").is_some_and(|top_p| top_p < 0.95)
}

/// Anthropic, Messages, for a model whose list entry says it takes the
/// `enabled` thinking type (`capabilities.thinking.types.enabled`): `Off` is
/// `thinking: {type: disabled}` and `Capped(n)` is `{type: enabled,
/// budget_tokens: n}` (when n is at least the API's minimum and below
/// `max_tokens`, and the body has nothing the API rejects beside it:
/// otherwise nothing is written). A model
/// that does not list it (Opus 5.5 answers 400 to both) gets today's request,
/// and so does a person's own `thinking` field.
fn anthropic_model(
    profile: &EngineProfile,
    protocol: BackendProtocol,
    reasoning: &Reasoning,
    body: &mut Value,
) -> Written {
    if protocol != BackendProtocol::Anthropic || body.get("thinking").is_some() {
        return Written::default();
    }
    match reasoning {
        Reasoning::Off if profile.thinking.off.value() == Some(true) => {
            body["thinking"] = json!({ "type": "disabled" });
            Written {
                names: &["thinking"],
            }
        }
        Reasoning::Capped { tokens, .. } if profile.thinking.token_limit.value() == Some(true) => {
            // The API takes no budget under its minimum or at `max_tokens`,
            // nor with a setting it rejects beside `enabled` thinking: the
            // request is then today's, rather than a 400 and a retry on
            // every step.
            let fits = body
                .get("max_tokens")
                .and_then(Value::as_u64)
                .is_none_or(|max| usize::try_from(max).is_ok_and(|max| *tokens < max));
            if *tokens < ANTHROPIC_MIN_BUDGET || !fits || rejects_enabled_thinking(body) {
                return Written::default();
            }
            body["thinking"] = json!({ "type": "enabled", "budget_tokens": tokens });
            Written {
                names: &["thinking", "budget_tokens"],
            }
        }
        _ => Written::default(),
    }
}

/// `OpenRouter`, Chat Completions, for a model whose list entry says its
/// reasoning is not mandatory (`data[].reasoning.mandatory`): `Off` is
/// `reasoning: {enabled: false}`. The entry lists no cap, so `Capped` and an
/// effort level are left as today's request, and so is a person's own
/// `reasoning` or `reasoning_effort`.
fn openrouter_model(
    profile: &EngineProfile,
    protocol: BackendProtocol,
    reasoning: &Reasoning,
    body: &mut Value,
) -> Written {
    match (protocol, reasoning) {
        (BackendProtocol::OpenAi, Reasoning::Off)
            if profile.thinking.off.value() == Some(true)
                && body.get("reasoning").is_none()
                && body.get("reasoning_effort").is_none() =>
        {
            body["reasoning"] = json!({ "enabled": false });
            Written {
                names: &["reasoning"],
            }
        }
        _ => Written::default(),
    }
}

/// Ollama, Chat Completions, for a model whose `/api/show` lists `false`
/// beside another value (`thinking.values`), or lists the `thinking`
/// capability with no `thinking` object on a server that publishes the object
/// (v0.34.3 or later): `Off` is `reasoning_effort: "none"`, which its
/// OpenAI-compatible route maps to `think: false` for such a model
/// (`docs.ollama.com/api/openai-compatibility`). A model that lists
/// no `false` (gpt-oss cannot be disabled: `none` becomes `low`), one that
/// lists nothing, a person's own `reasoning_effort` or `reasoning` object,
/// and everything over Messages are left as today's request. An effort level
/// goes out as it always did (`effort_for_wire`, from the levels the model
/// lists).
fn ollama_model(
    profile: &EngineProfile,
    protocol: BackendProtocol,
    reasoning: &Reasoning,
    body: &mut Value,
) -> Written {
    if body.get("reasoning").is_some() {
        return Written::default();
    }
    effort_none(profile, protocol, reasoning, body)
}

/// Whether the body already says whether the model thinks: a top-level
/// `enable_thinking`, or a `chat_template_kwargs` that is not an object we can
/// join or already carries the flag. A person's own setting is left as they
/// set it.
fn says_thinking(body: &Value) -> bool {
    body.get("enable_thinking").is_some()
        || body
            .get("chat_template_kwargs")
            .is_some_and(|kwargs| !kwargs.is_object() || kwargs.get("enable_thinking").is_some())
}

/// Whether the body itself switches thinking off: a top-level or a
/// `chat_template_kwargs` `enable_thinking` that is `false`.
fn says_thinking_off(body: &Value) -> bool {
    body.get("enable_thinking") == Some(&json!(false))
        || body
            .get("chat_template_kwargs")
            .and_then(|kwargs| kwargs.get("enable_thinking"))
            == Some(&json!(false))
}

/// Turn thinking off with `chat_template_kwargs.enable_thinking: false`,
/// joining a person's own kwargs. Nothing when the body already says.
fn write_template_flag(body: &mut Value) -> Written {
    if says_thinking(body) {
        return Written::default();
    }
    let mut kwargs = body
        .get("chat_template_kwargs")
        .cloned()
        .unwrap_or_else(|| json!({}));
    kwargs["enable_thinking"] = json!(false);
    body["chat_template_kwargs"] = kwargs;
    Written {
        names: &["enable_thinking", "chat_template_kwargs"],
    }
}

/// `mlx_lm.server`, Chat Completions (measured, #226): thinking is turned off with
/// the chat-template flag `chat_template_kwargs.enable_thinking: false`, the
/// only control (`server.py` 550-557; it ignores `reasoning_effort`). No cap exists
/// (measured), and nothing is written on Messages.
fn template_flag(
    profile: &EngineProfile,
    protocol: BackendProtocol,
    reasoning: &Reasoning,
    body: &mut Value,
) -> Written {
    match (protocol, reasoning) {
        (BackendProtocol::OpenAi, Reasoning::Off) if profile.thinking.off.value() == Some(true) => {
            write_template_flag(body)
        }
        _ => Written::default(),
    }
}

/// `SGLang`, Chat Completions (documented): `reasoning_effort: "none"` turns
/// thinking off (it sets `enable_thinking=false`, `protocol.py` 899-911; it
/// did on one model, #224). vLLM's `Off` writes it too. A person's own
/// `reasoning_effort` or thinking flag is left as they set it. The specs state
/// no cap, and nothing is written on Messages.
fn effort_none(
    profile: &EngineProfile,
    protocol: BackendProtocol,
    reasoning: &Reasoning,
    body: &mut Value,
) -> Written {
    match (protocol, reasoning) {
        (BackendProtocol::OpenAi, Reasoning::Off)
            if profile.thinking.off.value() == Some(true)
                && body.get("reasoning_effort").is_none()
                && !says_thinking(body) =>
        {
            body["reasoning_effort"] = json!("none");
            Written {
                names: &["reasoning_effort"],
            }
        }
        _ => Written::default(),
    }
}

/// llama.cpp b11960, measured 2026-10-29 (#221, two chat templates,
/// `docs/design/engines/llamacpp.md` "Measured"). `reasoning_effort: "none"`
/// turns thinking off only where the template reads `enable_thinking` (a
/// Qwen-style one); gpt-oss's harmony template ignores it and thinks. The
/// server's own reasoning budget is what works on both: a budget of 0 gave no
/// reasoning in all 66 replies probed, so Chat Completions `Off` writes
/// it beside `"none"` (the template's own switch where it has one), and
/// `Capped(n)` writes `thinking_budget_tokens: n`. Messages maps only `thinking:
/// {type: enabled, budget_tokens}` to that budget (`{type: disabled}` is
/// dropped), so `Off` there is a budget of 0. A cap under
/// [`LLAMA_CPP_MIN_BUDGET`] is not written (today's request, bounded by
/// `max_tokens`). The effort level a `Capped` carries is the backend's
/// `reasoning_effort`, beside the budget: the two are separate fields, and
/// gpt-oss's template follows the level within it. A person's own effort,
/// thinking flag, budget or `thinking` is left as they set it.
fn llama_cpp(
    profile: &EngineProfile,
    protocol: BackendProtocol,
    reasoning: &Reasoning,
    body: &mut Value,
) -> Written {
    let can_turn_off = profile.thinking.off.value() == Some(true);
    let can_cap = profile.thinking.token_limit.value() == Some(true);
    let own_budget = body.get("thinking_budget_tokens").is_some()
        || body.get("reasoning_budget_tokens").is_some();
    match (protocol, reasoning) {
        (BackendProtocol::OpenAi, Reasoning::Off)
            if can_turn_off
                && !own_budget
                && body.get("reasoning_effort").is_none()
                && !says_thinking(body) =>
        {
            body["reasoning_effort"] = json!("none");
            body["thinking_budget_tokens"] = json!(0);
            Written {
                names: &["reasoning_effort", "thinking_budget_tokens"],
            }
        }
        (BackendProtocol::OpenAi, Reasoning::Capped { tokens, .. })
            if can_cap
                && *tokens >= LLAMA_CPP_MIN_BUDGET
                && !own_budget
                && !says_thinking_off(body) =>
        {
            body["thinking_budget_tokens"] = json!(tokens);
            Written {
                names: &["thinking_budget_tokens"],
            }
        }
        (BackendProtocol::Anthropic, Reasoning::Off)
            if can_turn_off && body.get("thinking").is_none() =>
        {
            body["thinking"] = json!({ "type": "enabled", "budget_tokens": 0 });
            Written {
                names: &["thinking", "budget_tokens"],
            }
        }
        (BackendProtocol::Anthropic, Reasoning::Capped { tokens, .. })
            if can_cap && *tokens >= LLAMA_CPP_MIN_BUDGET && body.get("thinking").is_none() =>
        {
            body["thinking"] = json!({ "type": "enabled", "budget_tokens": tokens });
            Written {
                names: &["thinking", "budget_tokens"],
            }
        }
        _ => Written::default(),
    }
}

/// oMLX, measured 2026-10-05: Chat Completions turns thinking off with
/// `chat_template_kwargs.enable_thinking: false` (sent alone: with the
/// top-level `enable_thinking` too it answers 422); Messages takes
/// `thinking: {type: disabled}` and `{type: enabled, budget_tokens}`.
/// `reasoning_effort` and `output_config.effort` are ignored, so an effort
/// level is left as it is.
///
/// A cap is written on both APIs. Messages takes `thinking: {type: enabled,
/// budget_tokens}`; Chat Completions takes `thinking_budget: n`, measured
/// live on 2026-10-10 (#375): the server stops the thinking at the budget and
/// the model closes its own think block, on Nemotron 3.5 Lightning, both
/// Ornith sizes and Qwen3.8-27B. It is the clean way to bound thinking on a
/// Nemotron-class template, whose `enable_thinking: false` sometimes writes a
/// draft answer ahead of the real one (`docs/design/engines/omlx.md`,
/// "Thinking off"). `Off` stays the template flag: it is right on the other
/// models, and the draft cannot be cut from a stream without guessing.
/// A person's own flag, in either form, is left as they set it (a
/// `thinking_budget` of theirs too), and the template flag joins their
/// `chat_template_kwargs` rather than replacing it. No budget is written
/// beside a person's own `enable_thinking: false`: on a model whose output
/// parser defines a think-end text, oMLX's budget processor starts in
/// thinking whatever the prompt says and would force the close sequence into
/// the answer after n tokens.
fn omlx(
    profile: &EngineProfile,
    protocol: BackendProtocol,
    reasoning: &Reasoning,
    body: &mut Value,
) -> Written {
    let can_turn_off = profile.thinking.off.value() == Some(true);
    let can_cap = profile.thinking.token_limit.value() == Some(true);
    match (protocol, reasoning) {
        (BackendProtocol::OpenAi, Reasoning::Off) if can_turn_off => write_template_flag(body),
        (BackendProtocol::OpenAi, Reasoning::Capped { tokens, .. })
            if can_cap && body.get("thinking_budget").is_none() && !says_thinking_off(body) =>
        {
            body["thinking_budget"] = json!(tokens);
            Written {
                names: &["thinking_budget"],
            }
        }
        (BackendProtocol::Anthropic, Reasoning::Off) if can_turn_off => {
            body["thinking"] = json!({ "type": "disabled" });
            Written {
                names: &["thinking"],
            }
        }
        (BackendProtocol::Anthropic, Reasoning::Capped { tokens, .. }) if can_cap => {
            body["thinking"] = json!({ "type": "enabled", "budget_tokens": tokens });
            Written {
                names: &["thinking", "budget_tokens"],
            }
        }
        _ => Written::default(),
    }
}

/// vLLM 0.31.0, measured 2026-10-08 on `RedHatAI/Qwen3.8-27B-INT4`
/// (`docs/design/engines/vllm.md`, "Measured"):
///
/// - Chat Completions `Off` is `reasoning_effort: "none"` (no reasoning
///   tokens; vLLM sets `enable_thinking` false for it, so a person's own
///   `chat_template_kwargs.enable_thinking` is left as they set it).
///   `Capped(n)` is `thinking_token_budget: n`, which stopped the reasoning at
///   exactly n tokens (99 for 100, 399 for 400, none for 0). It needs a server
///   launched with `--reasoning-parser`; one without answers 400 naming the
///   field, which the fail-soft retry takes. `thinking_budget` is ignored.
/// - Messages `Off` is `thinking: {type: disabled}` and `Capped(n)` is
///   `{type: enabled, budget_tokens: n}`, which vLLM turns into the same
///   `thinking_token_budget`. It takes a budget from 1,024 up and below
///   `max_tokens` (otherwise 400, so nothing is written).
///
/// An effort level, alone or beside a cap, is left to the backend's own
/// field: which levels a model takes is its chat template's (this one lists
/// `none`, `low`, `medium` and `xhigh`, and answers 400 to `high` and `max`).
///
/// Splash 1.8.0 takes the same fields, from its source and not run row by
/// row (`docs/design/engines/splash.md`, "Request quirks"): Chat Completions
/// `reasoning_effort: "none"` and `thinking_token_budget`, Messages
/// `thinking: {type: disabled}` and `{type: enabled, budget_tokens}` (from
/// 1,024 up, and a budget at or over `max_tokens` sets no cap, so nothing is
/// written then either). It answers an unsupported effort level as the
/// nearest one it has rather than 400, and reasons at `output_config.effort`
/// only under `thinking: enabled` or `adaptive` (an omitted `thinking` is
/// off, unlike on vLLM): [`splash`] adds `adaptive` where this writes no cap.
fn vllm(
    profile: &EngineProfile,
    protocol: BackendProtocol,
    reasoning: &Reasoning,
    body: &mut Value,
) -> Written {
    let can_turn_off = profile.thinking.off.value() == Some(true);
    let can_cap = profile.thinking.token_limit.value() == Some(true);
    match (protocol, reasoning) {
        (BackendProtocol::OpenAi, Reasoning::Off) if can_turn_off => {
            effort_none(profile, protocol, reasoning, body)
        }
        (BackendProtocol::OpenAi, Reasoning::Capped { tokens, .. })
            if can_cap && body.get("thinking_token_budget").is_none() =>
        {
            body["thinking_token_budget"] = json!(tokens);
            Written {
                names: &["thinking_token_budget"],
            }
        }
        (BackendProtocol::Anthropic, Reasoning::Off)
            if can_turn_off && body.get("thinking").is_none() =>
        {
            body["thinking"] = json!({ "type": "disabled" });
            Written {
                names: &["thinking"],
            }
        }
        (BackendProtocol::Anthropic, Reasoning::Capped { tokens, .. })
            if can_cap && body.get("thinking").is_none() =>
        {
            let fits = body
                .get("max_tokens")
                .and_then(Value::as_u64)
                .is_none_or(|max| usize::try_from(max).is_ok_and(|max| *tokens < max));
            if *tokens < ANTHROPIC_MIN_BUDGET || !fits {
                return Written::default();
            }
            body["thinking"] = json!({ "type": "enabled", "budget_tokens": tokens });
            Written {
                names: &["thinking", "budget_tokens"],
            }
        }
        _ => Written::default(),
    }
}

/// Splash 1.8.0, documented from its source (`docs/design/engines/splash.md`,
/// "Request quirks"): the fields vLLM takes ([`vllm`]), and one more over
/// Messages. Splash treats an omitted `thinking` as `disabled` and reasons at
/// `output_config.effort` only under `{type: enabled, budget_tokens >= 1024}`
/// or `{type: adaptive}` (`server/dialects/anthropic.py`, `_thinking`), so a
/// request that means to think but has no cap to write (the plan's allowance
/// is 0, the cap is under 1,024 or not below `max_tokens`, or the request
/// carries only a level) is `thinking: {type: adaptive}`: Splash then reasons
/// at the level beside it (`high` when none), bounded by `max_tokens`, which
/// it clamps to what the prompt leaves. Chat Completions needs nothing: a
/// request that omits the fields still reasons there. A person's own
/// `thinking` is left as they set it.
fn splash(
    profile: &EngineProfile,
    protocol: BackendProtocol,
    reasoning: &Reasoning,
    body: &mut Value,
) -> Written {
    let written = vllm(profile, protocol, reasoning, body);
    if protocol == BackendProtocol::Anthropic
        && written.is_empty()
        && reasoning.is_on()
        && profile.thinking.toggle.value() == Some(true)
        && body.get("thinking").is_none()
    {
        body["thinking"] = json!({ "type": "adaptive" });
        return Written {
            names: &["thinking"],
        };
    }
    written
}

/// Send a request, and when the engine rejects a field `written` names, send
/// it once more as `without` builds it and log one line saying which
/// endpoint's adapter was wrong. `attempt` makes one full send (with the
/// transport's own retries) of the body it is given. The words are matched
/// against the engine's message, so an unrelated 400 that happens to say
/// `thinking` costs one wasted request and a misleading line, which the
/// fail-soft rule accepts.
pub(crate) async fn send_failing_soft<T, F, Fut>(
    protocol: BackendProtocol,
    endpoint: &str,
    body: Value,
    written: &Written,
    without: impl FnOnce() -> Value,
    mut attempt: F,
) -> Result<T, ModelError>
where
    F: FnMut(Value) -> Fut,
    Fut: Future<Output = Result<T, ModelError>>,
{
    if written.is_empty() {
        return attempt(body).await;
    }
    match attempt(body).await {
        Err(error) if written.rejected_by(&error) => {
            tracing::warn!(
                %protocol,
                endpoint,
                %error,
                "the engine rejected the thinking setting lulu wrote; sending the request without it"
            );
            attempt(without()).await
        }
        other => other,
    }
}

#[cfg(test)]
mod tests;
