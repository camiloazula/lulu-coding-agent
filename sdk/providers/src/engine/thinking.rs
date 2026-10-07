//! The engine's own way to write a reasoning instruction (D4 and D13 of
//! epic #218; `docs/design/engines.md`, "The engine writes the thinking
//! setting").
//!
//! A request says what it means ([`model::Reasoning`]); the engine's adapter
//! writes it the way that engine honours, **only from a fact the engine's
//! profile holds** (measured or documented): an engine with no recorded fact
//! keeps today's request. An adapter *fails soft*: when the engine answers
//! HTTP 400 or 422 naming a field the adapter wrote, the request is sent once
//! more without the adapter's fields and a line is logged, so a wrong adapter
//! costs one extra request, not a failed turn.

use std::future::Future;

use model::{BackendProtocol, Engine, EngineProfile, ModelError, Reasoning};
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
    reasoning: Option<&Reasoning>,
    plain: &Value,
) -> Option<(Value, Written)> {
    let reasoning = reasoning?;
    let engine = known_engine(protocol, base_url)?;
    let mut with = plain.clone();
    let written = write_for(
        engine,
        &engine_profile(engine),
        protocol,
        reasoning,
        &mut with,
    );
    (!written.is_empty() && with != *plain).then_some((with, written))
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
        // Documented, not measured (epic #230 measures them).
        Engine::LlamaCpp | Engine::MlxLm => template_flag(profile, protocol, reasoning, body),
        Engine::Vllm | Engine::Sglang => effort_none(profile, protocol, reasoning, body),
        // Every other engine keeps today's request: its spec states no
        // control that holds for every model it serves (Ollama has the effort
        // hint only; LM Studio's is on its native API; the three clouds'
        // differ per model, and a profile is per engine), so no fact is
        // recorded. See `docs/design/engines.md`, "The other engines'
        // thinking rows".
        _ => Written::default(),
    }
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

/// llama.cpp and `mlx_lm.server`, Chat Completions (documented): thinking is
/// turned off with the chat-template flag `chat_template_kwargs.enable_thinking:
/// false` (llama.cpp `server-common.cpp` 1319-1357; `mlx_lm` `server.py`
/// 550-557, which ignores `reasoning_effort`). The engines' specs state no
/// cap, and nothing is written on Messages.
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

/// vLLM and `SGLang`, Chat Completions (documented): `reasoning_effort:
/// "none"` turns thinking off (vLLM `chat_completion/protocol.py` 245-259,
/// which sets `chat_template_kwargs.enable_thinking` from it; `SGLang`
/// `protocol.py` 899-911, where `"none"` sets `enable_thinking=false`). A
/// person's own `reasoning_effort` or thinking flag is left as they set it. The
/// specs state no cap, and nothing is written on Messages.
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

/// oMLX, measured 2026-10-05: Chat Completions turns thinking off with
/// `chat_template_kwargs.enable_thinking: false` (sent alone: with the
/// top-level `enable_thinking` too it answers 422); Messages takes
/// `thinking: {type: disabled}` and `{type: enabled, budget_tokens}`.
/// `reasoning_effort` and `output_config.effort` are ignored, so an effort
/// level is left as it is.
///
/// The cap fact covers the engine, but only Messages was measured with a
/// cap; Chat Completions' `thinking_budget` is documented, not measured, so
/// a cap there is left unwritten (the client-side cut-off of #206 bounds it).
/// A person's own flag, in either form, is left as they set it, and the
/// template flag joins their `chat_template_kwargs` rather than replacing it.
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
        (BackendProtocol::Anthropic, Reasoning::Off) if can_turn_off => {
            body["thinking"] = json!({ "type": "disabled" });
            Written {
                names: &["thinking"],
            }
        }
        (BackendProtocol::Anthropic, Reasoning::Capped(tokens)) if can_cap => {
            body["thinking"] = json!({ "type": "enabled", "budget_tokens": tokens });
            Written {
                names: &["thinking", "budget_tokens"],
            }
        }
        _ => Written::default(),
    }
}

/// Send a request, and when the engine rejects a field `written` names, send
/// it once more as `without` builds it and log one line saying which
/// endpoint's adapter was wrong. `attempt` makes one full send (with the
/// transport's own retries) of the body it is given. The words are matched
/// against the engine's message, so an unrelated 400 that happens to say
/// `thinking` costs one wasted request and a misleading line, which D13
/// accepts.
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
    /// false`, alone; an effort level and a cap leave the body as it is.
    #[test]
    fn omlx_chat_completions_turns_thinking_off_with_the_template_flag() {
        let (written, body) = write_one(Engine::Omlx, BackendProtocol::OpenAi, &Reasoning::Off);
        assert!(!written.is_empty());
        assert_eq!(
            body["chat_template_kwargs"],
            json!({"enable_thinking": false})
        );
        assert!(
            body.get("enable_thinking").is_none(),
            "never both forms: oMLX answers 422"
        );
        for other in [Reasoning::Effort("high".into()), Reasoning::Capped(512)] {
            let (written, body) = write_one(Engine::Omlx, BackendProtocol::OpenAi, &other);
            assert!(written.is_empty(), "{other:?}");
            assert_eq!(body, chat(), "{other:?}");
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
            &Reasoning::Capped(2_048),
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

    /// llama.cpp and `mlx_lm`, Chat Completions (documented): off is the
    /// template flag alone, joining a person's own kwargs; an effort level, a
    /// cap (no cap is documented) and Messages leave the body as it is.
    #[test]
    fn llamacpp_and_mlx_lm_turn_thinking_off_with_the_template_flag() {
        for engine in [Engine::LlamaCpp, Engine::MlxLm] {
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
                (BackendProtocol::OpenAi, Reasoning::Capped(512)),
                (BackendProtocol::Anthropic, Reasoning::Off),
                (BackendProtocol::Anthropic, Reasoning::Capped(512)),
            ] {
                let (written, body) = write_one(engine, protocol, &other);
                assert!(written.is_empty(), "{engine} {protocol:?} {other:?}");
                assert_eq!(body, chat(), "{engine} {protocol:?} {other:?}");
            }
        }
    }

    /// vLLM and `SGLang`, Chat Completions (documented): off is
    /// `reasoning_effort: "none"`, and only that; a person's own effort or
    /// thinking flag is left as they set it; a cap (none documented) and
    /// Messages leave the body as it is.
    #[test]
    fn vllm_and_sglang_turn_thinking_off_with_reasoning_effort_none() {
        for engine in [Engine::Vllm, Engine::Sglang] {
            let (written, body) = write_one(engine, BackendProtocol::OpenAi, &Reasoning::Off);
            assert!(!written.is_empty(), "{engine}");
            assert_eq!(body["reasoning_effort"], json!("none"), "{engine}");
            assert!(body.get("chat_template_kwargs").is_none(), "{engine}");
            for (protocol, other) in [
                (BackendProtocol::OpenAi, Reasoning::Effort("high".into())),
                (BackendProtocol::OpenAi, Reasoning::Capped(512)),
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

    /// An engine with no recorded thinking fact keeps today's request, and
    /// so does an adapter whose profile holds no fact for the instruction.
    #[test]
    fn an_engine_with_no_recorded_fact_keeps_todays_request() {
        for engine in Engine::ALL {
            if engine_profile(engine).thinking.has_off_switch() {
                continue;
            }
            for protocol in [BackendProtocol::OpenAi, BackendProtocol::Anthropic] {
                for reasoning in [Reasoning::Off, Reasoning::Capped(64)] {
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
