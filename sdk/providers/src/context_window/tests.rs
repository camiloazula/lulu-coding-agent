//! A model's window: the order its limits resolve in, rediscovery, scope, a learned cap.

use super::*;

fn cloud_facts(window: usize) -> ModelLimits {
    ModelLimits::with_window(window, LimitSource::CloudFacts)
}

/// A model's limits by precedence: configured, then what the endpoint
/// reported, then the official cloud's facts; a configured `max_tokens`
/// is the output cap.
#[test]
fn limits_resolve_configured_then_engine_then_cloud_facts() {
    let endpoint = "http://precedence/v1";
    let unset = model::ModelSettings::default();
    // Nothing known: the cloud facts, if any.
    assert_eq!(
        resolve_limits(
            BackendProtocol::OpenAi,
            endpoint,
            "m",
            &unset,
            cloud_facts(128_000)
        )
        .window,
        Some(Limit::new(128_000, LimitSource::CloudFacts))
    );
    assert_eq!(
        resolve_limits(
            BackendProtocol::OpenAi,
            endpoint,
            "m",
            &unset,
            ModelLimits::UNKNOWN
        ),
        ModelLimits::UNKNOWN
    );
    // The endpoint's own window beats the cloud facts.
    remember_context_window(BackendProtocol::OpenAi, endpoint, "m", 32_768);
    assert_eq!(
        resolve_limits(
            BackendProtocol::OpenAi,
            endpoint,
            "m",
            &unset,
            cloud_facts(128_000)
        )
        .window,
        Some(Limit::new(32_768, LimitSource::Engine))
    );
    // What the person configured beats both, an implausible value does not.
    let configured = model::ModelSettings {
        context_window: Some(16_384),
        max_tokens: Some(4_096),
        ..model::ModelSettings::default()
    };
    let limits = resolve_limits(
        BackendProtocol::OpenAi,
        endpoint,
        "m",
        &configured,
        cloud_facts(128_000),
    );
    assert_eq!(
        limits.window,
        Some(Limit::new(16_384, LimitSource::Configured))
    );
    assert_eq!(
        limits.output_cap,
        Some(Limit::new(4_096, LimitSource::Configured))
    );
    let implausible = model::ModelSettings {
        context_window: Some(0),
        max_tokens: Some(0),
        ..model::ModelSettings::default()
    };
    assert_eq!(
        resolve_limits(
            BackendProtocol::OpenAi,
            endpoint,
            "m",
            &implausible,
            ModelLimits::UNKNOWN
        )
        .output_cap,
        None,
        "a max_tokens of 0 caps nothing"
    );
    assert_eq!(
        resolve_limits(
            BackendProtocol::OpenAi,
            endpoint,
            "m",
            &implausible,
            ModelLimits::UNKNOWN
        )
        .window,
        Some(Limit::new(32_768, LimitSource::Engine))
    );
}

/// A server restarted with another window is learned again: a newer
/// value from the same source replaces the older one.
#[test]
fn rediscovery_replaces_a_window_from_the_same_source() {
    remember_context_window(BackendProtocol::OpenAi, "http://restart/v1", "m", 4_096);
    remember_context_window(BackendProtocol::OpenAi, "http://restart/v1", "m", 8_192);
    assert_eq!(
        cached_context_window(BackendProtocol::OpenAi, "http://restart/v1", "m"),
        Some(8_192)
    );
}

#[test]
fn cached_window_is_scoped_by_endpoint() {
    remember_context_window(BackendProtocol::OpenAi, "http://one/v1", "m", 4096);
    remember_context_window(BackendProtocol::OpenAi, "http://two/v1", "m", 8192);

    assert_eq!(
        cached_context_window(BackendProtocol::OpenAi, "http://one/v1/", "m"),
        Some(4096)
    );
    assert_eq!(
        cached_context_window(BackendProtocol::OpenAi, "http://two/v1", "m"),
        Some(8192)
    );
}

/// A CONFIGURED window gets the same sanity check as a discovered one. A
/// stray value like `1000000000000000` used to be trusted verbatim and made
/// every budget threshold unreachable, turning off auto-compaction and the
/// pre-flight limit check with no visible signal.
#[test]
fn implausible_configured_windows_are_rejected() {
    assert_eq!(plausible_context_window(28_672), Some(28_672));
    assert_eq!(plausible_context_window(1), Some(1));
    assert_eq!(
        plausible_context_window(usize::try_from(MAX_REASONABLE_CONTEXT_WINDOW).unwrap()),
        Some(100_000_000)
    );

    assert_eq!(plausible_context_window(0), None);
    assert_eq!(plausible_context_window(100_000_001), None);
    assert_eq!(plausible_context_window(100_000_000_000), None);
    assert_eq!(plausible_context_window(1_000_000_000_000_000), None);
}

/// A limit learned from a refusal for memory caps the input whatever the
/// window's source, a configured one included; a smaller input limit
/// the server named stays; forgetting it restores what was known.
#[test]
fn a_learned_memory_limit_caps_the_input_until_forgotten() {
    let endpoint = "http://memory-limit/v1";
    let configured = model::ModelSettings {
        context_window: Some(24_576),
        ..model::ModelSettings::default()
    };
    let resolve = || {
        resolve_limits(
            BackendProtocol::OpenAi,
            endpoint,
            "m",
            &configured,
            ModelLimits::UNKNOWN,
        )
    };
    assert_eq!(resolve().input, None);

    remember_memory_limit(BackendProtocol::OpenAi, endpoint, "m", Some(13_000));
    let limits = resolve();
    assert_eq!(limits.input, Some(Limit::new(13_000, LimitSource::Memory)));
    assert_eq!(
        limits.window,
        Some(Limit::new(24_576, LimitSource::Configured)),
        "the window stays what config says"
    );
    assert_eq!(
        with_memory_limit(
            ModelLimits {
                input: Some(Limit::new(8_000, LimitSource::Engine)),
                ..ModelLimits::UNKNOWN
            },
            Some(13_000)
        )
        .input,
        Some(Limit::new(8_000, LimitSource::Engine)),
        "a smaller limit the server named stays"
    );

    remember_memory_limit(BackendProtocol::OpenAi, endpoint, "m", None);
    assert_eq!(resolve().input, None, "forgotten");
}
