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
        Reasoning::Capped { tokens, .. } if profile.thinking.cap.value() == Some(true) => {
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
    let can_cap = profile.thinking.cap.value() == Some(true);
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
    let can_cap = profile.thinking.cap.value() == Some(true);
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
    let can_cap = profile.thinking.cap.value() == Some(true);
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
mod tests {
    #![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    use super::*;

    fn chat() -> Value {
        json!({"model": "m", "messages": [], "stream": true})
    }

    fn write_one(
        engine: Engine,
        protocol: BackendProtocol,
        reasoning: &Reasoning,
    ) -> (Written, Value) {
        let mut body = chat();
        let written = write_for(
            engine,
            &engine_profile(engine),
            protocol,
            reasoning,
            &mut body,
        );
        (written, body)
    }

    /// oMLX, Chat Completions: off is `chat_template_kwargs.enable_thinking:
    /// false`, alone, and nothing else (#375: it is kept on every model, a
    /// Nemotron draft cannot be cut from a stream safely); an effort level
    /// leaves the body as it is.
    #[test]
    fn omlx_chat_completions_turns_thinking_off_with_the_template_flag() {
        let (written, body) = write_one(Engine::Omlx, BackendProtocol::OpenAi, &Reasoning::Off);
        assert!(!written.is_empty());
        let mut expected = chat();
        expected["chat_template_kwargs"] = json!({"enable_thinking": false});
        assert_eq!(body, expected, "the template flag and nothing else");
        assert!(
            body.get("enable_thinking").is_none(),
            "never both forms: oMLX answers 422"
        );
        assert!(body.get("thinking_budget").is_none());
        let (written, body) = write_one(
            Engine::Omlx,
            BackendProtocol::OpenAi,
            &Reasoning::Effort("high".into()),
        );
        assert!(written.is_empty());
        assert_eq!(body, chat());
    }

    /// oMLX, Chat Completions, measured 2026-10-10 (#375): a cap is
    /// `thinking_budget: n` and nothing else (thinking stays on, so no
    /// template flag), and the fail-soft retry takes it if a server refuses
    /// the field.
    #[test]
    fn omlx_chat_completions_caps_thinking_with_thinking_budget() {
        let (written, body) = write_one(
            Engine::Omlx,
            BackendProtocol::OpenAi,
            &Reasoning::capped(256),
        );
        assert!(!written.is_empty());
        let mut expected = chat();
        expected["thinking_budget"] = json!(256);
        assert_eq!(body, expected, "the budget and nothing else");
        assert!(body.get("chat_template_kwargs").is_none());
        assert!(written.rejected_by(&ModelError::InvalidRequest {
            status: 422,
            body: "Extra inputs are not permitted: thinking_budget".into(),
        }));
        assert!(!written.rejected_by(&ModelError::InvalidRequest {
            status: 400,
            body: "max_tokens is too large".into(),
        }));
    }

    /// A person's own `thinking_budget` (an `extra_body` field) is kept: the
    /// adapter writes nothing over it, so the request is theirs byte for byte.
    #[test]
    fn omlx_keeps_a_persons_own_thinking_budget() {
        let mut body = chat();
        body["thinking_budget"] = json!(99);
        let before = body.clone();
        let written = write_for(
            Engine::Omlx,
            &engine_profile(Engine::Omlx),
            BackendProtocol::OpenAi,
            &Reasoning::capped(256),
            &mut body,
        );
        assert!(written.is_empty());
        assert_eq!(body, before);
        assert!(write_reasoning(
            BackendProtocol::OpenAi,
            "http://omlx-own-budget.test/v1",
            "m",
            Some(&Reasoning::capped(256)),
            &before,
        )
        .is_none());
    }

    /// No budget is written beside a person's own switch-off: on a model whose
    /// output parser defines a think-end text, oMLX's budget processor starts
    /// in thinking whatever the prompt says and would force the close sequence
    /// into the answer. A person's `enable_thinking: true` is no such switch.
    #[test]
    fn omlx_writes_no_budget_beside_a_persons_own_thinking_off() {
        for own in [
            json!({"enable_thinking": false}),
            json!({"chat_template_kwargs": {"enable_thinking": false}}),
        ] {
            let mut body = chat();
            for (key, value) in own.as_object().unwrap() {
                body[key] = value.clone();
            }
            let before = body.clone();
            let written = write_for(
                Engine::Omlx,
                &engine_profile(Engine::Omlx),
                BackendProtocol::OpenAi,
                &Reasoning::capped(256),
                &mut body,
            );
            assert!(written.is_empty(), "{own}");
            assert_eq!(body, before, "{own}");
        }
        let mut body = chat();
        body["chat_template_kwargs"] = json!({"enable_thinking": true});
        let written = write_for(
            Engine::Omlx,
            &engine_profile(Engine::Omlx),
            BackendProtocol::OpenAi,
            &Reasoning::capped(256),
            &mut body,
        );
        assert!(!written.is_empty());
        assert_eq!(body["thinking_budget"], json!(256));
    }

    /// A cap is written exactly where the profile claims one: an engine whose
    /// cap fact is true writes it on both APIs and any other keeps today's
    /// request (`Capped` writes nothing without the fact).
    #[test]
    fn a_cap_is_written_where_the_profile_claims_it() {
        for engine in Engine::ALL {
            let claimed = engine_profile(engine).thinking.cap.value() == Some(true);
            for protocol in [BackendProtocol::OpenAi, BackendProtocol::Anthropic] {
                let mut body = chat();
                body["max_tokens"] = json!(8_192);
                let written = write_for(
                    engine,
                    &engine_profile(engine),
                    protocol,
                    &Reasoning::capped(2_048),
                    &mut body,
                );
                assert_eq!(claimed, !written.is_empty(), "{engine} over {protocol:?}");
            }
        }
    }

    /// oMLX, Messages: off is `thinking: {type: disabled}`, a cap is
    /// `{type: enabled, budget_tokens}`, an effort level is left alone.
    #[test]
    fn omlx_messages_turns_thinking_off_and_caps_it() {
        let (_, body) = write_one(Engine::Omlx, BackendProtocol::Anthropic, &Reasoning::Off);
        assert_eq!(body["thinking"], json!({"type": "disabled"}));
        let (_, body) = write_one(
            Engine::Omlx,
            BackendProtocol::Anthropic,
            &Reasoning::capped(2_048),
        );
        assert_eq!(
            body["thinking"],
            json!({"type": "enabled", "budget_tokens": 2_048})
        );
        let (written, body) = write_one(
            Engine::Omlx,
            BackendProtocol::Anthropic,
            &Reasoning::Effort("high".into()),
        );
        assert!(written.is_empty());
        assert_eq!(body, chat());
    }

    /// `mlx_lm`, Chat Completions (measured, #226): off is the template flag
    /// alone, joining a person's own kwargs; an effort level, a cap (no cap is
    /// measured) and Messages leave the body as it is.
    #[test]
    fn mlx_lm_turns_thinking_off_with_the_template_flag() {
        for engine in [Engine::MlxLm] {
            let (written, body) = write_one(engine, BackendProtocol::OpenAi, &Reasoning::Off);
            assert!(!written.is_empty(), "{engine}");
            assert_eq!(
                body["chat_template_kwargs"],
                json!({"enable_thinking": false}),
                "{engine}"
            );
            assert!(body.get("reasoning_effort").is_none(), "{engine}");
            for (protocol, other) in [
                (BackendProtocol::OpenAi, Reasoning::Effort("high".into())),
                (BackendProtocol::OpenAi, Reasoning::capped(512)),
                (BackendProtocol::Anthropic, Reasoning::Off),
                (BackendProtocol::Anthropic, Reasoning::capped(512)),
            ] {
                let (written, body) = write_one(engine, protocol, &other);
                assert!(written.is_empty(), "{engine} {protocol:?} {other:?}");
                assert_eq!(body, chat(), "{engine} {protocol:?} {other:?}");
            }
        }
    }

    /// llama.cpp (measured, #221): Chat Completions `Off` is `reasoning_effort:
    /// "none"` with a reasoning budget of 0, and a cap is that budget; Messages
    /// turns thinking off and caps it through `thinking: {type: enabled,
    /// budget_tokens}`, the only form its converter maps. An effort level is
    /// left alone, and so is a person's own effort, thinking flag, budget or
    /// `thinking`.
    #[test]
    fn llamacpp_turns_thinking_off_and_caps_it_with_its_budget() {
        let engine = Engine::LlamaCpp;
        let (written, body) = write_one(engine, BackendProtocol::OpenAi, &Reasoning::Off);
        assert_eq!(
            written.names,
            ["reasoning_effort", "thinking_budget_tokens"]
        );
        assert_eq!(body["reasoning_effort"], json!("none"));
        assert_eq!(body["thinking_budget_tokens"], json!(0));
        assert!(body.get("chat_template_kwargs").is_none());

        let (written, body) = write_one(engine, BackendProtocol::OpenAi, &Reasoning::capped(256));
        assert_eq!(written.names, ["thinking_budget_tokens"]);
        assert_eq!(body["thinking_budget_tokens"], json!(256));
        assert!(body.get("reasoning_effort").is_none());

        // Under the floor (a small allowance near the window's end), no cap.
        for protocol in [BackendProtocol::OpenAi, BackendProtocol::Anthropic] {
            let (written, body) = write_one(engine, protocol, &Reasoning::capped(255));
            assert!(written.is_empty(), "{protocol:?}");
            assert_eq!(body, chat(), "{protocol:?}");
        }

        let (_, body) = write_one(engine, BackendProtocol::Anthropic, &Reasoning::Off);
        assert_eq!(
            body["thinking"],
            json!({"type": "enabled", "budget_tokens": 0})
        );
        let (_, body) = write_one(engine, BackendProtocol::Anthropic, &Reasoning::capped(256));
        assert_eq!(
            body["thinking"],
            json!({"type": "enabled", "budget_tokens": 256})
        );

        for protocol in [BackendProtocol::OpenAi, BackendProtocol::Anthropic] {
            let (written, body) = write_one(engine, protocol, &Reasoning::Effort("high".into()));
            assert!(written.is_empty(), "{protocol:?}");
            assert_eq!(body, chat(), "{protocol:?}");
        }

        let unchanged = |protocol, reasoning: &Reasoning, own: Value| {
            let mut body = chat();
            for (key, value) in own.as_object().unwrap() {
                body[key] = value.clone();
            }
            let before = body.clone();
            let written = write_for(
                engine,
                &engine_profile(engine),
                protocol,
                reasoning,
                &mut body,
            );
            assert!(written.is_empty(), "{protocol:?} {reasoning:?} {own}");
            assert_eq!(body, before, "{protocol:?} {reasoning:?} {own}");
        };
        for own in [
            json!({"reasoning_effort": "high"}),
            json!({"enable_thinking": true}),
            json!({"chat_template_kwargs": {"enable_thinking": true}}),
            json!({"thinking_budget_tokens": 1000}),
            json!({"reasoning_budget_tokens": 1000}),
        ] {
            unchanged(BackendProtocol::OpenAi, &Reasoning::Off, own);
        }
        for own in [
            json!({"thinking_budget_tokens": 1000}),
            json!({"reasoning_budget_tokens": 1000}),
            json!({"chat_template_kwargs": {"enable_thinking": false}}),
        ] {
            unchanged(BackendProtocol::OpenAi, &Reasoning::capped(256), own);
        }
        for reasoning in [Reasoning::Off, Reasoning::capped(256)] {
            unchanged(
                BackendProtocol::Anthropic,
                &reasoning,
                json!({"thinking": {"type": "enabled", "budget_tokens": 4000}}),
            );
        }
    }

    /// `SGLang`, Chat Completions (documented): off is
    /// `reasoning_effort: "none"`, and only that; a person's own effort or
    /// thinking flag is left as they set it; a cap (none documented) and
    /// Messages leave the body as it is.
    #[test]
    fn sglang_turns_thinking_off_with_reasoning_effort_none() {
        for engine in [Engine::Sglang] {
            let (written, body) = write_one(engine, BackendProtocol::OpenAi, &Reasoning::Off);
            assert!(!written.is_empty(), "{engine}");
            assert_eq!(body["reasoning_effort"], json!("none"), "{engine}");
            assert!(body.get("chat_template_kwargs").is_none(), "{engine}");
            for (protocol, other) in [
                (BackendProtocol::OpenAi, Reasoning::Effort("high".into())),
                (BackendProtocol::OpenAi, Reasoning::capped(512)),
                (BackendProtocol::Anthropic, Reasoning::Off),
            ] {
                let (written, body) = write_one(engine, protocol, &other);
                assert!(written.is_empty(), "{engine} {protocol:?} {other:?}");
                assert_eq!(body, chat(), "{engine} {protocol:?} {other:?}");
            }
            for own in [
                json!({"reasoning_effort": "high"}),
                json!({"enable_thinking": true}),
                json!({"chat_template_kwargs": {"enable_thinking": true}}),
            ] {
                let mut body = chat();
                for (key, value) in own.as_object().unwrap() {
                    body[key] = value.clone();
                }
                let before = body.clone();
                let written = write_for(
                    engine,
                    &engine_profile(engine),
                    BackendProtocol::OpenAi,
                    &Reasoning::Off,
                    &mut body,
                );
                assert!(written.is_empty(), "{engine} {own}");
                assert_eq!(body, before, "{engine} {own}");
            }
        }
    }

    /// vLLM (measured 2026-10-08): Chat Completions turns thinking off with
    /// `reasoning_effort: "none"` and caps it with `thinking_token_budget`;
    /// Messages takes `thinking` with a budget from 1,024 up and below
    /// `max_tokens`. An effort level and a person's own settings are left alone.
    #[test]
    fn vllm_turns_thinking_off_and_caps_it() {
        let (written, body) = write_one(Engine::Vllm, BackendProtocol::OpenAi, &Reasoning::Off);
        assert!(!written.is_empty());
        assert_eq!(body["reasoning_effort"], json!("none"));
        assert!(body.get("chat_template_kwargs").is_none());

        let (written, body) = write_one(
            Engine::Vllm,
            BackendProtocol::OpenAi,
            &Reasoning::capped(300),
        );
        assert!(!written.is_empty());
        assert_eq!(body["thinking_token_budget"], json!(300));
        assert!(body.get("reasoning_effort").is_none());

        let (_, body) = write_one(Engine::Vllm, BackendProtocol::Anthropic, &Reasoning::Off);
        assert_eq!(body["thinking"], json!({"type": "disabled"}));

        let messages = |reasoning: &Reasoning, max_tokens: Option<u64>| {
            let mut body = chat();
            if let Some(max) = max_tokens {
                body["max_tokens"] = json!(max);
            }
            let written = write_for(
                Engine::Vllm,
                &engine_profile(Engine::Vllm),
                BackendProtocol::Anthropic,
                reasoning,
                &mut body,
            );
            (written, body)
        };
        let (written, body) = messages(&Reasoning::capped(2_048), Some(4_096));
        assert!(!written.is_empty());
        assert_eq!(
            body["thinking"],
            json!({"type": "enabled", "budget_tokens": 2_048})
        );
        assert!(messages(&Reasoning::capped(2_048), None).0.rejected_by(
            &ModelError::InvalidRequest {
                status: 400,
                body: "thinking.budget_tokens must be less than max_tokens".into(),
            }
        ));
        // Under the minimum, or not below `max_tokens`: vLLM answers 400, so
        // nothing is written.
        for (tokens, max) in [
            (512, Some(4_096)),
            (4_096, Some(4_096)),
            (2_048, Some(1_024)),
        ] {
            let (written, body) = messages(&Reasoning::capped(tokens), max);
            assert!(written.is_empty(), "{tokens} {max:?}");
            assert!(body.get("thinking").is_none(), "{tokens} {max:?}");
        }

        let (written, body) = write_one(
            Engine::Vllm,
            BackendProtocol::OpenAi,
            &Reasoning::Effort("low".into()),
        );
        assert!(written.is_empty());
        assert_eq!(body, chat());
    }

    /// Splash (documented from its source): the same fields as
    /// vLLM on both APIs, `Off` and a cap, with Messages' budget from 1,024 up
    /// and below `max_tokens`. An effort level is left to the backend.
    #[test]
    fn splash_writes_the_fields_vllm_takes() {
        let (written, body) = write_one(Engine::Splash, BackendProtocol::OpenAi, &Reasoning::Off);
        assert!(!written.is_empty());
        assert_eq!(body["reasoning_effort"], json!("none"));
        let (written, body) = write_one(
            Engine::Splash,
            BackendProtocol::OpenAi,
            &Reasoning::capped(2_048),
        );
        assert!(!written.is_empty());
        assert_eq!(body["thinking_token_budget"], json!(2_048));
        assert!(body.get("reasoning_effort").is_none());

        let (written, body) =
            write_one(Engine::Splash, BackendProtocol::Anthropic, &Reasoning::Off);
        assert!(!written.is_empty());
        assert_eq!(body["thinking"], json!({"type": "disabled"}));

        let messages = |tokens: usize, max_tokens: u64| {
            let mut body = chat();
            body["max_tokens"] = json!(max_tokens);
            let written = write_for(
                Engine::Splash,
                &engine_profile(Engine::Splash),
                BackendProtocol::Anthropic,
                &Reasoning::capped(tokens),
                &mut body,
            );
            (written, body)
        };
        let (written, body) = messages(2_048, 4_096);
        assert!(!written.is_empty());
        assert_eq!(
            body["thinking"],
            json!({"type": "enabled", "budget_tokens": 2_048})
        );
        let (written, body) = write_one(
            Engine::Splash,
            BackendProtocol::OpenAi,
            &Reasoning::Effort("low".into()),
        );
        assert!(written.is_empty());
        assert_eq!(body, chat());
    }

    /// Splash over Messages treats an omitted `thinking` as disabled, so a
    /// request that thinks but has no valid cap to write is `thinking:
    /// {type: adaptive}` (it then reasons at `output_config.effort`, bounded
    /// by `max_tokens`): an allowance of 0 (a level alone), a cap under 1,024,
    /// a cap at or over `max_tokens`. A valid cap is `enabled` with its budget
    /// and `Off` is `disabled`, as on vLLM.
    #[test]
    fn splash_over_messages_thinks_adaptively_where_no_cap_can_be_written() {
        let on = |reasoning: &Reasoning, max_tokens: Option<u64>| {
            let mut body = chat();
            if let Some(max) = max_tokens {
                body["max_tokens"] = json!(max);
            }
            body["output_config"] = json!({"effort": "high"});
            let written = write_for(
                Engine::Splash,
                &engine_profile(Engine::Splash),
                BackendProtocol::Anthropic,
                reasoning,
                &mut body,
            );
            (written, body)
        };
        let capped = |tokens: usize| Reasoning::Capped {
            tokens,
            effort: Some("high".into()),
        };

        // No cap: the level alone (the plan's allowance is 0), a cap under
        // the 1,024 minimum, a cap at or over `max_tokens`.
        for (reasoning, max) in [
            (Reasoning::Effort("high".into()), Some(4_096)),
            (Reasoning::Effort("high".into()), None),
            (capped(512), Some(4_096)),
            (capped(1_023), Some(4_096)),
            (capped(4_096), Some(4_096)),
            (capped(2_048), Some(1_024)),
            (Reasoning::capped(0), Some(4_096)),
        ] {
            let (written, body) = on(&reasoning, max);
            assert!(!written.is_empty(), "{reasoning:?} {max:?}");
            assert_eq!(
                body["thinking"],
                json!({"type": "adaptive"}),
                "{reasoning:?} {max:?}"
            );
            assert_eq!(
                body["output_config"],
                json!({"effort": "high"}),
                "the level stays beside it: {reasoning:?} {max:?}"
            );
            assert!(body.get("budget_tokens").is_none());
        }

        // A valid cap is still `enabled` with its budget, at the minimum too.
        for tokens in [1_024, 2_048] {
            let (written, body) = on(&capped(tokens), Some(4_096));
            assert!(!written.is_empty());
            assert_eq!(
                body["thinking"],
                json!({"type": "enabled", "budget_tokens": tokens})
            );
        }

        // Off is disabled, whatever the room.
        let (written, body) = on(&Reasoning::Off, Some(4_096));
        assert!(!written.is_empty());
        assert_eq!(body["thinking"], json!({"type": "disabled"}));

        // A person's own `thinking` is kept, whichever way it goes.
        for reasoning in [Reasoning::Effort("high".into()), capped(512), capped(2_048)] {
            let mut body = chat();
            body["max_tokens"] = json!(4_096);
            body["thinking"] = json!({"type": "enabled", "budget_tokens": 3_000});
            let own = body.clone();
            let written = write_for(
                Engine::Splash,
                &engine_profile(Engine::Splash),
                BackendProtocol::Anthropic,
                &reasoning,
                &mut body,
            );
            assert!(written.is_empty(), "{reasoning:?}");
            assert_eq!(body, own, "{reasoning:?}");
        }

        // The refusal of the field it wrote is told from any other 400, so the
        // fail-soft retry (which sends the body without it) takes it.
        let (written, _) = on(&Reasoning::Effort("high".into()), Some(4_096));
        assert!(written.rejected_by(&ModelError::InvalidRequest {
            status: 400,
            body: "thinking.type must be enabled or disabled".into(),
        }));
        assert!(!written.rejected_by(&ModelError::InvalidRequest {
            status: 400,
            body: "max_tokens is too large".into(),
        }));
    }

    /// Chat Completions needs no `adaptive`: omitting the fields does not
    /// disable reasoning there, so a level alone leaves the body as it is, as
    /// on vLLM, and `Off` and a cap are written as vLLM writes them.
    #[test]
    fn splash_over_chat_completions_is_unchanged() {
        let (written, body) = write_one(
            Engine::Splash,
            BackendProtocol::OpenAi,
            &Reasoning::Effort("high".into()),
        );
        assert!(written.is_empty());
        assert_eq!(body, chat());
        for reasoning in [Reasoning::Off, Reasoning::capped(2_048)] {
            let (splash_written, splash_body) =
                write_one(Engine::Splash, BackendProtocol::OpenAi, &reasoning);
            let (vllm_written, vllm_body) =
                write_one(Engine::Vllm, BackendProtocol::OpenAi, &reasoning);
            assert_eq!(splash_written, vllm_written, "{reasoning:?}");
            assert_eq!(splash_body, vllm_body, "{reasoning:?}");
            assert!(splash_body.get("thinking").is_none(), "{reasoning:?}");
        }
    }

    /// An engine with no recorded thinking fact keeps today's request, and
    /// so does an adapter whose profile holds no fact for the instruction.
    #[test]
    fn an_engine_with_no_recorded_fact_keeps_todays_request() {
        for engine in Engine::ALL {
            if engine_profile(engine).thinking.has_off_switch() {
                continue;
            }
            for protocol in [BackendProtocol::OpenAi, BackendProtocol::Anthropic] {
                for reasoning in [Reasoning::Off, Reasoning::capped(64)] {
                    let (written, body) = write_one(engine, protocol, &reasoning);
                    assert!(written.is_empty(), "{engine} {protocol:?} {reasoning:?}");
                    assert_eq!(body, chat(), "{engine} {protocol:?} {reasoning:?}");
                }
            }
        }
        // oMLX with the facts removed writes nothing either.
        let mut body = chat();
        let written = write_for(
            Engine::Omlx,
            &EngineProfile::UNKNOWN,
            BackendProtocol::OpenAi,
            &Reasoning::Off,
            &mut body,
        );
        assert!(written.is_empty());
        assert_eq!(body, chat());
    }

    fn listed(off: bool, cap: bool) -> EngineProfile {
        use model::Fact::Documented as D;
        let mut profile = EngineProfile::UNKNOWN;
        profile.thinking = model::ThinkingControl {
            off: D(off),
            cap: D(cap),
            effort: D(true),
            toggle: D(off),
        };
        profile
    }

    /// Anthropic, Messages, for a model whose list entry takes the `enabled`
    /// type: `disabled` for off, a budget for a cap (at least the API's
    /// minimum, under `max_tokens`); an effort level, Chat Completions, a
    /// model that lists neither, and a person's own `thinking` leave the body
    /// as it is.
    #[test]
    fn anthropic_writes_what_the_model_list_says_the_model_takes() {
        let takes = listed(true, true);
        let write = |profile: &EngineProfile, protocol, reasoning: &Reasoning| {
            let mut body = json!({"model": "m", "max_tokens": 8_192});
            let written = write_for(Engine::Anthropic, profile, protocol, reasoning, &mut body);
            (written, body)
        };
        let (written, body) = write(&takes, BackendProtocol::Anthropic, &Reasoning::Off);
        assert!(!written.is_empty());
        assert_eq!(body["thinking"], json!({"type": "disabled"}));
        let (_, body) = write(
            &takes,
            BackendProtocol::Anthropic,
            &Reasoning::capped(5_000),
        );
        assert_eq!(
            body["thinking"],
            json!({"type": "enabled", "budget_tokens": 5_000})
        );
        let plain = json!({"model": "m", "max_tokens": 8_192});
        for (profile, protocol, reasoning) in [
            (&takes, BackendProtocol::Anthropic, Reasoning::capped(8_192)),
            // Under the API's minimum budget.
            (&takes, BackendProtocol::Anthropic, Reasoning::capped(1_023)),
            (
                &takes,
                BackendProtocol::Anthropic,
                Reasoning::Effort("low".into()),
            ),
            (&takes, BackendProtocol::OpenAi, Reasoning::Off),
            (
                &listed(false, false),
                BackendProtocol::Anthropic,
                Reasoning::Off,
            ),
            (
                &listed(false, false),
                BackendProtocol::Anthropic,
                Reasoning::capped(2_048),
            ),
            (
                &EngineProfile::UNKNOWN,
                BackendProtocol::Anthropic,
                Reasoning::Off,
            ),
        ] {
            let (written, body) = write(profile, protocol, &reasoning);
            assert!(written.is_empty(), "{protocol:?} {reasoning:?}");
            assert_eq!(body, plain, "{protocol:?} {reasoning:?}");
        }
        // Settings Anthropic rejects beside `enabled` thinking: today's
        // request, not a 400 and a retry; `disabled` has no such limits.
        for rejected in [
            json!({"tool_choice": {"type": "any"}}),
            json!({"tool_choice": {"type": "tool", "name": "x"}}),
            json!({"temperature": 0.2}),
            json!({"top_k": 20}),
            json!({"top_p": 0.5}),
        ] {
            let mut body = json!({"max_tokens": 8_192});
            body.as_object_mut()
                .unwrap()
                .extend(rejected.as_object().unwrap().clone());
            let before = body.clone();
            let written = write_for(
                Engine::Anthropic,
                &takes,
                BackendProtocol::Anthropic,
                &Reasoning::capped(5_000),
                &mut body,
            );
            assert!(written.is_empty(), "{rejected}");
            assert_eq!(body, before, "{rejected}");
            let written = write_for(
                Engine::Anthropic,
                &takes,
                BackendProtocol::Anthropic,
                &Reasoning::Off,
                &mut body,
            );
            assert!(!written.is_empty(), "{rejected}: off is not limited");
        }
        for allowed in [
            json!({"tool_choice": {"type": "auto"}}),
            json!({"temperature": 1.0, "top_p": 0.95}),
        ] {
            let mut body = json!({"max_tokens": 8_192});
            body.as_object_mut()
                .unwrap()
                .extend(allowed.as_object().unwrap().clone());
            let written = write_for(
                Engine::Anthropic,
                &takes,
                BackendProtocol::Anthropic,
                &Reasoning::capped(5_000),
                &mut body,
            );
            assert!(!written.is_empty(), "{allowed}");
        }
        // A person's own `thinking` is left as they set it.
        let mut own = json!({"max_tokens": 8_192, "thinking": {"type": "adaptive"}});
        let before = own.clone();
        let written = write_for(
            Engine::Anthropic,
            &takes,
            BackendProtocol::Anthropic,
            &Reasoning::Off,
            &mut own,
        );
        assert!(written.is_empty());
        assert_eq!(own, before);
    }

    /// `OpenRouter`, Chat Completions, for a model whose reasoning is not
    /// mandatory: `reasoning: {enabled: false}`, and only for `Off`; a
    /// person's own `reasoning` or `reasoning_effort` is left as it is.
    #[test]
    fn openrouter_writes_what_the_catalog_says_the_model_takes() {
        let takes = listed(true, false);
        let write = |profile: &EngineProfile, reasoning: &Reasoning, mut body: Value| {
            let written = write_for(
                Engine::OpenRouter,
                profile,
                BackendProtocol::OpenAi,
                reasoning,
                &mut body,
            );
            (written, body)
        };
        let (written, body) = write(&takes, &Reasoning::Off, chat());
        assert!(!written.is_empty());
        assert_eq!(body["reasoning"], json!({"enabled": false}));
        for (profile, reasoning, body) in [
            (&takes, Reasoning::capped(512), chat()),
            (&takes, Reasoning::Effort("high".into()), chat()),
            (&listed(false, false), Reasoning::Off, chat()),
            (
                &takes,
                Reasoning::Off,
                json!({"reasoning": {"effort": "low"}}),
            ),
            (&takes, Reasoning::Off, json!({"reasoning_effort": "low"})),
        ] {
            let (written, after) = write(profile, &reasoning, body.clone());
            assert!(written.is_empty(), "{reasoning:?} {body}");
            assert_eq!(after, body, "{reasoning:?}");
        }
    }

    /// Ollama reads each model's control from its `/api/show`
    /// (`listed_thinking::remember_ollama`): a model that lists `false` beside
    /// another value has an off switch and `Off` is `reasoning_effort:
    /// "none"`; one that lists only levels (gpt-oss) cannot be disabled, so
    /// nothing is written; a model nothing is known about, a person's own
    /// `reasoning_effort` or `reasoning`, and everything over Messages are
    /// today's request.
    #[test]
    fn ollama_writes_what_the_models_show_says_it_takes() {
        use super::super::listed_thinking::remember_ollama;
        let endpoint = "http://127.0.0.1:9/ollama-thinking";
        let show = |name: &str| -> Value {
            serde_json::from_str(&super::super::tier1_tests::fixture(&format!(
                "ollama/{name}.json"
            )))
            .expect("a recorded /api/show body")
        };
        for (model, name) in [
            ("boolean", "api-show-thinking-boolean"),
            ("levels", "api-show-thinking-levels"),
            ("none", "api-show-thinking-unsupported"),
            ("capable", "api-show-thinking-capability-only"),
            ("bare", "api-show"),
        ] {
            remember_ollama(
                BackendProtocol::OpenAi,
                endpoint,
                model,
                &show(name),
                Some("0.40.18"),
            );
        }
        super::super::remember_engine(BackendProtocol::OpenAi, endpoint, Engine::Ollama);
        super::super::remember_engine(BackendProtocol::Anthropic, endpoint, Engine::Ollama);
        let write = |protocol, model: &str, reasoning: &Reasoning, body: Value| {
            write_reasoning(protocol, endpoint, model, Some(reasoning), &body)
        };
        let off = Reasoning::Off;
        // A boolean model has the switch, and `Off` is `"none"`.
        assert!(
            profile_for(BackendProtocol::OpenAi, endpoint, Engine::Ollama, "boolean")
                .thinking
                .has_off_switch()
        );
        let (body, written) =
            write(BackendProtocol::OpenAi, "boolean", &off, chat()).expect("none");
        assert_eq!(body["reasoning_effort"], "none");
        assert!(!written.is_empty());
        // Nothing to write for a cap, or for a level (levels go out through
        // `effort_for_wire`).
        for reasoning in [Reasoning::capped(512), Reasoning::Effort("high".into())] {
            assert!(write(BackendProtocol::OpenAi, "boolean", &reasoning, chat()).is_none());
        }
        // A model that lists the `thinking` capability and no `thinking`
        // object has the switch too (Ollama's route maps `"none"` to
        // `think: false` for every model): `Off` is `"none"`, a level is not
        // written by `Off`, and over Messages nothing is claimed.
        let capable = profile_for(BackendProtocol::OpenAi, endpoint, Engine::Ollama, "capable");
        assert!(capable.thinking.has_off_switch());
        assert_eq!(capable.thinking.cap, model::Fact::Unknown);
        let (body, written) =
            write(BackendProtocol::OpenAi, "capable", &off, chat()).expect("none");
        assert_eq!(body["reasoning_effort"], "none");
        assert!(!written.is_empty());
        for reasoning in [Reasoning::capped(512), Reasoning::Effort("high".into())] {
            assert!(write(BackendProtocol::OpenAi, "capable", &reasoning, chat()).is_none());
        }
        // A levels model cannot be turned off: no switch, nothing written.
        let levels = profile_for(BackendProtocol::OpenAi, endpoint, Engine::Ollama, "levels");
        assert!(!levels.thinking.has_off_switch());
        assert_eq!(levels.thinking.effort, model::Fact::Documented(true));
        assert!(write(BackendProtocol::OpenAi, "levels", &off, chat()).is_none());
        // Thinking is unsupported, or the model unlisted or unread: today's request.
        for model in ["none", "bare", "unread"] {
            assert!(
                write(BackendProtocol::OpenAi, model, &off, chat()).is_none(),
                "{model}"
            );
            assert!(
                !profile_for(BackendProtocol::OpenAi, endpoint, Engine::Ollama, model)
                    .thinking
                    .has_off_switch(),
                "{model}"
            );
        }
        assert_eq!(
            profile_for(BackendProtocol::OpenAi, endpoint, Engine::Ollama, "bare"),
            profile_on(BackendProtocol::OpenAi, Engine::Ollama)
        );
        // A person's own setting is left as set.
        for own in [
            json!({"reasoning_effort": "low"}),
            json!({"reasoning": {"effort": "low"}}),
            json!({"reasoning": {"enabled": false}}),
        ] {
            let mut body = chat();
            body.as_object_mut()
                .expect("an object")
                .extend(own.as_object().expect("an object").clone());
            for model in ["boolean", "capable"] {
                assert!(
                    write(BackendProtocol::OpenAi, model, &off, body.clone()).is_none(),
                    "{model} {own}"
                );
            }
        }
        // Over Messages: nothing is written and no switch is claimed, even if
        // a control were kept there.
        remember_ollama(
            BackendProtocol::Anthropic,
            endpoint,
            "boolean",
            &show("api-show-thinking-boolean"),
            Some("0.40.18"),
        );
        remember_ollama(
            BackendProtocol::Anthropic,
            endpoint,
            "capable",
            &show("api-show-thinking-capability-only"),
            Some("0.40.18"),
        );
        for model in ["boolean", "capable"] {
            assert!(write(BackendProtocol::Anthropic, model, &off, chat()).is_none());
            assert!(
                !profile_for(BackendProtocol::Anthropic, endpoint, Engine::Ollama, model)
                    .thinking
                    .has_off_switch(),
                "{model}"
            );
        }
    }

    /// A model sees its own list entry and nobody else's: the profile for an
    /// Anthropic model carries the control its list published, claimed as a
    /// switch only because the adapter writes it, and a model with no entry
    /// (or a list not read) is the engine's unknown row.
    #[test]
    fn a_models_profile_carries_its_own_list_entry() {
        use model::Fact::Documented as D;
        let endpoint = "http://profile-for.test/messages";
        let control = |off| model::ThinkingControl {
            off: D(off),
            cap: D(off),
            effort: D(true),
            toggle: D(off),
        };
        super::super::listed_thinking::remember(
            BackendProtocol::Anthropic,
            endpoint,
            "takes",
            control(true),
        );
        super::super::listed_thinking::remember(
            BackendProtocol::Anthropic,
            endpoint,
            "refuses",
            control(false),
        );
        let profile = |model| {
            profile_for(
                BackendProtocol::Anthropic,
                endpoint,
                Engine::Anthropic,
                model,
            )
        };
        assert!(profile("takes").thinking.has_off_switch());
        assert_eq!(profile("takes").thinking.cap, D(true));
        assert!(!profile("refuses").thinking.has_off_switch());
        assert_eq!(profile("refuses").thinking.cap, D(false));
        assert_eq!(
            profile("unlisted"),
            profile_on(BackendProtocol::Anthropic, Engine::Anthropic)
        );
        // Over the other API nothing is written, so nothing is claimed.
        assert!(!profile_for(
            BackendProtocol::OpenAi,
            endpoint,
            Engine::Anthropic,
            "takes"
        )
        .thinking
        .has_off_switch());
        // The list entry is read for the two clouds whose control is per
        // model only.
        super::super::listed_thinking::remember(
            BackendProtocol::OpenAi,
            endpoint,
            "takes",
            control(true),
        );
        assert_eq!(
            profile_for(BackendProtocol::OpenAi, endpoint, Engine::OpenAi, "takes"),
            profile_on(BackendProtocol::OpenAi, Engine::OpenAi)
        );
    }

    /// Splash reads the level over both APIs: Chat Completions as
    /// `reasoning_effort`, Messages as `output_config.effort`, which it reasons
    /// at once `thinking` is `enabled` (the cap lulu writes beside it). Its
    /// effort fact stays as the profile holds it on both.
    #[test]
    fn splash_keeps_its_effort_over_both_protocols() {
        for protocol in [BackendProtocol::OpenAi, BackendProtocol::Anthropic] {
            assert_eq!(
                profile_on(protocol, Engine::Splash).thinking.effort,
                model::Fact::Documented(true),
                "{protocol:?}"
            );
        }
    }

    /// oMLX reports the cached prefix over Chat Completions only (#366): its
    /// cost row is `Measured(true)` there and `Measured(false)` over Messages,
    /// where the prompt count still includes the cache. Every path that
    /// returns a profile for a protocol agrees.
    #[test]
    fn omlx_reports_the_cache_over_chat_completions_only() {
        use model::Fact::Measured as M;
        let endpoint = "http://omlx-cost.test/v1";
        for (protocol, reports) in [
            (BackendProtocol::OpenAi, true),
            (BackendProtocol::Anthropic, false),
        ] {
            for profile in [
                profile_on(protocol, Engine::Omlx),
                profile_for(protocol, endpoint, Engine::Omlx, "any"),
            ] {
                assert_eq!(
                    profile.cost.reports_cached_tokens,
                    M(reports),
                    "{protocol:?}"
                );
                assert_eq!(
                    profile.cost.prompt_count_includes_cache,
                    M(true),
                    "{protocol:?}"
                );
            }
        }
        // The engine's own row is the Chat Completions one.
        assert_eq!(
            engine_profile(Engine::Omlx).cost.reports_cached_tokens,
            M(true)
        );
    }

    /// No other engine's cost differs by API: over either protocol it is the
    /// engine's own row.
    #[test]
    fn every_other_engines_cost_is_the_same_over_both_apis() {
        for engine in Engine::ALL {
            if engine == Engine::Omlx {
                continue;
            }
            for protocol in [BackendProtocol::OpenAi, BackendProtocol::Anthropic] {
                assert_eq!(
                    profile_on(protocol, engine).cost,
                    engine_profile(engine).cost,
                    "{engine} {protocol:?}"
                );
                assert_eq!(
                    profile_for(protocol, "http://cost.test", engine, "any").cost,
                    engine_profile(engine).cost,
                    "{engine} {protocol:?}"
                );
            }
        }
    }

    /// The profile agrees with what the live oMLX replies carry (#366): the
    /// Messages fixture reports `cache_read_input_tokens: 0` although the
    /// cache is hit, and the Chat Completions one reports the cached prefix.
    #[test]
    fn the_cost_row_agrees_with_the_omlx_fixtures() {
        let fixture = |name: &str| -> Value {
            let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/engines/omlx")
                .join(name);
            serde_json::from_str(
                &std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("{name}: {error}")),
            )
            .unwrap_or_else(|error| panic!("{name}: {error}"))
        };
        let reported = |profile: EngineProfile| profile.cost.reports_cached_tokens.value();

        let messages = fixture("messages-effort-low.json");
        assert_eq!(
            messages.pointer("/usage/cache_read_input_tokens"),
            Some(&json!(0))
        );
        assert!(
            messages
                .pointer("/usage/input_tokens")
                .and_then(Value::as_u64)
                > Some(0)
        );
        assert_eq!(
            reported(profile_on(BackendProtocol::Anthropic, Engine::Omlx)),
            Some(false)
        );

        let chat = fixture("chat-cached.json");
        let cached = chat
            .pointer("/usage/prompt_tokens_details/cached_tokens")
            .and_then(Value::as_u64);
        assert!(cached > Some(0), "{chat}");
        assert!(cached < chat.pointer("/usage/prompt_tokens").and_then(Value::as_u64));
        assert_eq!(
            reported(profile_on(BackendProtocol::OpenAi, Engine::Omlx)),
            Some(true)
        );
    }

    /// Only a 400 or 422 that names a written field is the adapter's fault.
    #[test]
    fn a_rejection_is_told_from_any_other_error() {
        let written = Written {
            names: &["enable_thinking", "chat_template_kwargs"],
        };
        let invalid = |status, body: &str| ModelError::InvalidRequest {
            status,
            body: body.into(),
        };
        assert!(written.rejected_by(&invalid(422, "Conflicting Enable_Thinking values")));
        assert!(written.rejected_by(&ModelError::Http {
            status: 400,
            body: "unknown field chat_template_kwargs".into()
        }));
        assert!(!written.rejected_by(&invalid(400, "max_tokens is too large")));
        assert!(!written.rejected_by(&invalid(500, "enable_thinking exploded")));
        assert!(!written.rejected_by(&ModelError::RateLimited {
            retry_after_secs: None
        }));
        assert!(!Written::default().rejected_by(&invalid(400, "enable_thinking")));
    }

    /// A rejection of the written field sends the request once more without
    /// it; any other error, or a second rejection, is the caller's.
    #[tokio::test]
    async fn a_rejected_setting_is_retried_once_without_it() {
        let mut with = chat();
        let written = write_for(
            Engine::Omlx,
            &engine_profile(Engine::Omlx),
            BackendProtocol::OpenAi,
            &Reasoning::Off,
            &mut with,
        );
        let sent = std::sync::Mutex::new(Vec::new());
        let attempt = |body: Value| {
            let first = {
                let mut sent = sent.lock().unwrap();
                sent.push(body.clone());
                sent.len() == 1
            };
            async move {
                if first {
                    Err(ModelError::InvalidRequest {
                        status: 422,
                        body: "extra field enable_thinking not permitted".into(),
                    })
                } else {
                    Ok(body)
                }
            }
        };
        let answered = send_failing_soft(
            BackendProtocol::OpenAi,
            "http://test",
            with.clone(),
            &written,
            chat,
            attempt,
        )
        .await
        .expect("the retry succeeds");
        assert_eq!(answered, chat(), "the retry carries today's request");
        assert_eq!(*sent.lock().unwrap(), [with.clone(), chat()]);

        // Nothing written: a 422 is the caller's, with no second request.
        let calls = std::sync::atomic::AtomicUsize::new(0);
        let failed = send_failing_soft::<Value, _, _>(
            BackendProtocol::OpenAi,
            "http://test",
            chat(),
            &Written::default(),
            chat,
            |_| {
                calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                async {
                    Err(ModelError::InvalidRequest {
                        status: 422,
                        body: "enable_thinking".into(),
                    })
                }
            },
        )
        .await;
        assert!(failed.is_err());
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);

        // A second rejection is returned, not retried again.
        let calls = std::sync::atomic::AtomicUsize::new(0);
        let failed = send_failing_soft::<Value, _, _>(
            BackendProtocol::OpenAi,
            "http://test",
            with,
            &written,
            chat,
            |_| {
                calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                async {
                    Err(ModelError::InvalidRequest {
                        status: 422,
                        body: "enable_thinking".into(),
                    })
                }
            },
        )
        .await;
        assert!(failed.is_err());
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 2);
    }
}
