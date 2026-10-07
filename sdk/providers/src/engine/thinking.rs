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

/// Write `reasoning` into `body` the way the endpoint's engine honours it,
/// from the facts its profile holds. Returns what was written, so a
/// rejection of it can be told from any other 400.
pub(crate) fn write_reasoning(
    protocol: BackendProtocol,
    base_url: &str,
    reasoning: Option<&Reasoning>,
    body: &mut Value,
) -> Written {
    let Some(reasoning) = reasoning else {
        return Written::default();
    };
    let Some(engine) = known_engine(protocol, base_url) else {
        return Written::default();
    };
    write_for(engine, &engine_profile(engine), protocol, reasoning, body)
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
        // Every other engine keeps today's request until its thinking row is
        // documented (#208) or measured (epic #230).
        _ => Written::default(),
    }
}

/// oMLX, measured 2026-10-05: Chat Completions turns thinking off with
/// `chat_template_kwargs.enable_thinking: false` (sent alone: with the
/// top-level `enable_thinking` too it answers 422); Messages takes
/// `thinking: {type: disabled}` and `{type: enabled, budget_tokens}`.
/// `reasoning_effort` and `output_config.effort` are ignored, so an effort
/// level is left as it is.
fn omlx(
    profile: &EngineProfile,
    protocol: BackendProtocol,
    reasoning: &Reasoning,
    body: &mut Value,
) -> Written {
    let can_turn_off = profile.thinking.off.value() == Some(true);
    let can_cap = profile.thinking.cap.value() == Some(true);
    match (protocol, reasoning) {
        (BackendProtocol::OpenAi, Reasoning::Off) if can_turn_off => {
            body["chat_template_kwargs"] = json!({ "enable_thinking": false });
            Written {
                names: &["enable_thinking", "chat_template_kwargs"],
            }
        }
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
/// it once more as `without` builds it and log one line. `attempt` makes one
/// full send (with the transport's own retries) of the body it is given.
pub(crate) async fn send_failing_soft<T, F, Fut>(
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
    use crate::engine::engine_profile;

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

    /// An engine with no recorded thinking fact keeps today's request, and
    /// so does an adapter whose profile holds no fact for the instruction.
    #[test]
    fn an_engine_with_no_recorded_fact_keeps_todays_request() {
        for engine in Engine::ALL {
            if engine == Engine::Omlx {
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
        let answered = send_failing_soft(with.clone(), &written, chat, attempt)
            .await
            .expect("the retry succeeds");
        assert_eq!(answered, chat(), "the retry carries today's request");
        assert_eq!(*sent.lock().unwrap(), [with.clone(), chat()]);

        // Nothing written: a 422 is the caller's, with no second request.
        let calls = std::sync::atomic::AtomicUsize::new(0);
        let failed = send_failing_soft::<Value, _, _>(chat(), &Written::default(), chat, |_| {
            calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            async {
                Err(ModelError::InvalidRequest {
                    status: 422,
                    body: "enable_thinking".into(),
                })
            }
        })
        .await;
        assert!(failed.is_err());
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);

        // A second rejection is returned, not retried again.
        let calls = std::sync::atomic::AtomicUsize::new(0);
        let failed = send_failing_soft::<Value, _, _>(with, &written, chat, |_| {
            calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            async {
                Err(ModelError::InvalidRequest {
                    status: 422,
                    body: "enable_thinking".into(),
                })
            }
        })
        .await;
        assert!(failed.is_err());
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 2);
    }
}
