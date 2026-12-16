//! The effort and cost rows a profile keeps by API, and a rejected setting retried once.

use super::*;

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
    use model::Fact::Measured;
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
                Measured(reports),
                "{protocol:?}"
            );
            assert_eq!(
                profile.cost.prompt_count_includes_cache,
                Measured(true),
                "{protocol:?}"
            );
        }
    }
    // The engine's own row is the Chat Completions one.
    assert_eq!(
        engine_profile(Engine::Omlx).cost.reports_cached_tokens,
        Measured(true)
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
