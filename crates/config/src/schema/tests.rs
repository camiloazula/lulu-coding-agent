use super::*;
use secrecy::ExposeSecret;

#[test]
fn model_settings_lookup_hit_and_default() {
    // Nested under providers.<p>.models.<name> — no top-level model_settings.
    let yaml = "model: openai:llama3\n\
                    providers:\n  \
                      openai:\n    \
                        models:\n      \
                          llama3:\n        \
                            temperature: 0.1\n        \
                            max_tokens: 2048\n        \
                            context_window: 8192\n";
    let cfg: Config = serde_yaml::from_str(yaml).expect("nested model config parses");
    let s = cfg.model_settings("openai:llama3");
    assert_eq!(s.temperature, Some(0.1));
    assert_eq!(s.max_tokens, Some(2048));
    assert_eq!(s.context_window, Some(8192));
    // Miss: an unconfigured model id returns an empty bag (no hidden defaults).
    assert!(cfg.model_settings("anthropic:claude").is_empty());
}

#[test]
fn set_model_settings_round_trips_and_clears() {
    let mut cfg = Config::default();
    cfg.set_model_settings(
        "openai:m",
        model::ModelSettings {
            max_tokens: Some(2048),
            ..model::ModelSettings::default()
        },
    );
    assert_eq!(cfg.model_settings("openai:m").max_tokens, Some(2048));
    assert!(cfg.providers["openai"].models.contains_key("m"));
    // Empty settings remove the model entry.
    cfg.set_model_settings("openai:m", model::ModelSettings::default());
    assert!(!cfg.providers["openai"].models.contains_key("m"));
}

#[test]
fn skill_trust_pins_round_trip() {
    let mut cfg = Config::default();
    cfg.set_capability_config_str("skills", "trust_project_skills", "never");
    cfg.set_skill_trust_pin("/work:commit-messages", "abc123");

    assert_eq!(cfg.skills_trust_mode().as_deref(), Some("never"));
    assert_eq!(
        cfg.skills_trusted_pins()
            .get("/work:commit-messages")
            .map(String::as_str),
        Some("abc123")
    );

    let yaml = serde_yaml::to_string(&cfg).unwrap();
    let reparsed: Config = serde_yaml::from_str(&yaml).unwrap();
    assert_eq!(
        reparsed
            .skills_trusted_pins()
            .get("/work:commit-messages")
            .map(String::as_str),
        Some("abc123")
    );

    cfg.remove_skill_trust_pin("/work:commit-messages");
    assert!(!cfg
        .skills_trusted_pins()
        .contains_key("/work:commit-messages"));
}

#[test]
fn capability_debug_redacts_nested_secret_keys() {
    let cfg: Config = serde_yaml::from_str(
        r"
capabilities:
  mcp:
    configurations:
      servers:
        docs:
          transport: http
          url: https://example.test/mcp
          bearer_token: plain-secret
          headers:
            Authorization: Bearer also-secret
            X-Safe-Header: ok
",
    )
    .unwrap();

    let debug = format!("{cfg:?}");
    assert!(!debug.contains("plain-secret"));
    assert!(!debug.contains("also-secret"));
    assert!(debug.contains("X-Safe-Header"));
    assert!(debug.contains("ok"));
}

#[test]
fn thinking_effort_is_per_provider_with_default() {
    let mut cfg = Config::default();
    assert_eq!(cfg.thinking_effort("anthropic"), "low"); // default
    assert_eq!(cfg.thinking_effort("openai"), "low");
    cfg.set_thinking_effort("openai", "high");
    assert_eq!(cfg.thinking_effort("openai"), "high");
    // The two providers are independent slots.
    assert_eq!(cfg.thinking_effort("anthropic"), "low");
}

/// Regression: an older config with `telemetry: <bool>` must still
/// deserialize. If it doesn't, `load_config` silently drops the whole
/// file and a later save overwrites the user's providers/model/keys.
#[test]
fn legacy_telemetry_bool_still_parses() {
    let yaml = "model: anthropic:some-model\n\
                    telemetry: false\n\
                    providers:\n  \
                      anthropic:\n    \
                        api_key: secret\n";
    let cfg: Config = serde_yaml::from_str(yaml).expect("legacy config must parse");
    assert_eq!(cfg.model.as_deref(), Some("anthropic:some-model"));
    assert!(!cfg.telemetry.enabled(), "bool should map onto .enabled");
    // The rest of TelemetrySettings falls back to defaults — and the
    // endpoint has no default, so it stays empty.
    assert!(cfg.telemetry.endpoint().is_empty());
    // Crucially, the providers section survives.
    assert!(cfg.providers.contains_key("anthropic"));
}

#[test]
fn modern_telemetry_table_parses() {
    let yaml = "telemetry:\n  \
                      enabled: true\n  \
                      endpoint: http://example/otel\n  \
                      capture_payloads: false\n";
    let cfg: Config = serde_yaml::from_str(yaml).expect("modern config must parse");
    assert!(cfg.telemetry.enabled());
    assert_eq!(cfg.telemetry.endpoint(), "http://example/otel");
    assert!(!cfg.telemetry.capture_payloads());
}

#[test]
fn absent_telemetry_uses_defaults() {
    let cfg: Config = serde_yaml::from_str("model: null\n").expect("must parse");
    assert!(cfg.telemetry.enabled());
    assert!(cfg.logger.enabled());
}

#[test]
fn unset_sub_fields_omitted_from_serialized_config() {
    // A None sub-field must serialize to *omitted* (not `null`), so the
    // round-trip stays minimal and the file stays valid.
    let cfg = Config::default();
    let yaml = serde_yaml::to_string(&cfg).expect("serializes");
    assert!(
        !yaml.contains("enabled"),
        "unset logger/telemetry enabled must be omitted, got:\n{yaml}"
    );
    assert!(
        !yaml.contains("capabilities_active"),
        "unset capabilities_active must be omitted, got:\n{yaml}"
    );
    // And it re-parses to the same effective defaults.
    let back: Config = serde_yaml::from_str(&yaml).expect("re-parses");
    assert!(back.telemetry.enabled());
    assert!(back.logger.enabled());
    assert_eq!(back.logger.level(), "info");
    assert!(back.capabilities_active());
}

#[test]
fn constrain_tools_reads_per_provider_override() {
    let yaml = "providers:\n  \
                      openai:\n    \
                        constrain_tools: true\n  \
                      anthropic:\n    \
                        api_key: secret\n";
    let cfg: Config = serde_yaml::from_str(yaml).expect("must parse");
    assert_eq!(cfg.constrain_tools("openai"), Some(true));
    // Absent flag → None (caller applies its own default).
    assert_eq!(cfg.constrain_tools("anthropic"), None);
    // Unknown provider → None.
    assert_eq!(cfg.constrain_tools("nope"), None);
}

#[test]
fn provider_api_key_round_trips_but_debug_is_redacted() {
    let yaml = "providers:\n  \
                      anthropic:\n    \
                        api_key: fixture-provider-key\n";
    let cfg: Config = serde_yaml::from_str(yaml).expect("must parse");
    let key = cfg.api_key("anthropic").expect("api key parsed");
    assert_eq!(key.expose_secret(), "fixture-provider-key");

    let serialized = serde_yaml::to_string(&cfg).expect("serializes");
    assert!(
        serialized.contains("api_key: fixture-provider-key"),
        "config persistence must write the actual key to the owner-only file"
    );

    let debug = format!("{cfg:?}");
    assert!(
        debug.contains("***"),
        "debug should show a redaction marker"
    );
    assert!(
        !debug.contains("fixture-provider-key"),
        "debug must not print provider credentials"
    );
}

#[test]
fn extra_body_reads_per_provider() {
    let yaml = "providers:\n  \
                      openai:\n    \
                        base_url: http://localhost:8000/v1\n    \
                        extra_body:\n      \
                          guided_decoding_backend: outlines\n";
    let cfg: Config = serde_yaml::from_str(yaml).expect("must parse");
    let extra = cfg.provider_extra_body("openai").expect("extra_body set");
    assert_eq!(
        extra.get("guided_decoding_backend"),
        Some(&serde_json::json!("outlines"))
    );
    // Absent → None.
    assert_eq!(cfg.provider_extra_body("anthropic"), None);
    assert_eq!(cfg.provider_extra_body("nope"), None);
}
