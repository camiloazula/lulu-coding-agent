#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
use super::*;
use model::{BackendProtocol, ProviderName};
use secrecy::ExposeSecret;

/// A rename moves every reference to the provider: its section with its
/// models, the model in use, its saved effort and the key held for it.
#[test]
fn renaming_a_provider_moves_everything_that_names_it() {
    let old = ProviderName::new("Groq").unwrap();
    let new = ProviderName::new("Fast Groq").unwrap();
    let other = ProviderName::new("Other").unwrap();
    let mut cfg = Config {
        model: Some("Groq:llama".parse().unwrap()),
        ..Config::default()
    };
    for name in [&old, &other] {
        cfg.providers.insert(
            name.clone(),
            ProviderConfig {
                protocol: Some(model::BackendProtocol::OpenAi),
                base_url: Some("https://x.example/v1".to_string()),
                ..ProviderConfig::default()
            },
        );
    }
    cfg.providers
        .get_mut(&old)
        .unwrap()
        .models
        .insert("llama".to_string(), model::ModelSettings::default());
    cfg.set_effort(&old, "high");
    cfg.set_effort(&other, "low");
    cfg.set_thinking(&old, "off");
    cfg.set_resolved_key(&old, Some("sk-old".to_string().into()));

    assert!(cfg.rename_provider(&old, &new));
    assert!(!cfg.providers.contains_key(&old));
    assert!(
        cfg.providers[&new].models.contains_key("llama"),
        "its models"
    );
    assert_eq!(cfg.model.as_ref().unwrap().to_string(), "Fast Groq:llama");
    assert_eq!(cfg.effort(&new), "high");
    assert_eq!(cfg.effort(&old), DEFAULT_EFFORT, "the old name's is gone");
    assert_eq!(cfg.effort(&other), "low", "another provider's stays");
    assert_eq!(
        cfg.thinking(&new),
        "off",
        "the thinking default follows the name"
    );
    assert_eq!(
        cfg.thinking(&old),
        DEFAULT_THINKING,
        "the old name's is gone"
    );
    assert!(cfg.resolved_keys.contains_key(&new) && !cfg.resolved_keys.contains_key(&old));

    // A legacy section (no protocol of its own) takes it along, so it still
    // loads under the new name.
    let mut legacy = Config::default();
    legacy
        .providers
        .insert(ProviderName::anthropic(), ProviderConfig::default());
    let moved = ProviderName::new("Claude Proxy").unwrap();
    assert!(legacy.rename_provider(&ProviderName::anthropic(), &moved));
    assert_eq!(
        legacy.protocol_of(&moved),
        Some(model::BackendProtocol::Anthropic)
    );
    assert_eq!(legacy.unresolved_protocol(), None);

    // Nothing changes for a name taken, or one not configured.
    let before = cfg.provider_names();
    assert!(!cfg.rename_provider(&new, &other));
    assert!(!cfg.rename_provider(&old, &ProviderName::new("Nothing").unwrap()));
    assert_eq!(cfg.provider_names(), before);

    // A model of another provider is left alone.
    let mut elsewhere = Config {
        model: Some("Other:m".parse().unwrap()),
        providers: cfg.providers.clone(),
        ..Config::default()
    };
    assert!(elsewhere.rename_provider(&new, &old));
    assert_eq!(elsewhere.model.unwrap().to_string(), "Other:m");
}

/// A fresh config lists no provider: `anthropic` and `openai` are names the
/// user adds like any other, never entries lulu writes on its own.
#[test]
fn a_fresh_config_lists_no_provider() {
    let cfg = Config::default();
    assert!(
        cfg.provider_names().is_empty(),
        "nothing is listed by default"
    );
}

#[test]
fn model_settings_lookup_hit_and_default() {
    // Nested under providers.<p>.models.<name> — no top-level model_settings.
    let yaml = "model:\n  provider: openai\n  id: llama3\n\
                    providers:\n  \
                      openai:\n    \
                        models:\n      \
                          llama3:\n        \
                            temperature: 0.1\n        \
                            max_tokens: 2048\n        \
                            context_window: 8192\n";
    let cfg: Config = serde_yaml::from_str(yaml).expect("nested model config parses");
    let s = cfg.model_settings(&"openai:llama3".parse().unwrap());
    assert_eq!(s.temperature, Some(0.1));
    assert_eq!(s.max_tokens, Some(2048));
    assert_eq!(s.context_window, Some(8192));
    // Miss: an unconfigured model id returns an empty bag (no hidden defaults).
    assert!(cfg
        .model_settings(&"anthropic:claude".parse().unwrap())
        .is_empty());
}

#[test]
fn set_model_settings_round_trips_and_clears() {
    let mut cfg = Config::default();
    cfg.set_model_settings(
        &"openai:m".parse().unwrap(),
        model::ModelSettings {
            max_tokens: Some(2048),
            ..model::ModelSettings::default()
        },
    );
    assert_eq!(
        cfg.model_settings(&"openai:m".parse().unwrap()).max_tokens,
        Some(2048)
    );
    assert!(cfg.providers[&ProviderName::openai()]
        .models
        .contains_key("m"));
    // Empty settings remove the model entry.
    cfg.set_model_settings(
        &"openai:m".parse().unwrap(),
        model::ModelSettings::default(),
    );
    assert!(!cfg.providers[&ProviderName::openai()]
        .models
        .contains_key("m"));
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
fn capability_config_strings_are_isolated_by_key_with_a_caller_owned_default() {
    let mut cfg = Config::default();
    assert_eq!(
        cfg.capability_config_str("example", "first", "fallback"),
        "fallback"
    );
    cfg.set_capability_config_str("example", "second", "configured");
    assert_eq!(
        cfg.capability_config_str("example", "second", "fallback"),
        "configured"
    );
    assert_eq!(
        cfg.capability_config_str("example", "first", "fallback"),
        "fallback"
    );
}

/// The thinking default is one per provider name, `on` until saved, kept
/// beside the effort without touching it, and forgotten with the provider.
#[test]
fn thinking_defaults_are_per_provider_and_independent_of_the_effort() {
    let mut cfg = Config::default();
    assert_eq!(cfg.thinking(&ProviderName::anthropic()), DEFAULT_THINKING);
    cfg.set_effort(&ProviderName::openai(), "high");
    cfg.set_thinking(&ProviderName::openai(), "off");
    assert_eq!(cfg.thinking(&ProviderName::openai()), "off");
    assert_eq!(
        cfg.effort(&ProviderName::openai()),
        "high",
        "the toggle never touches the saved level"
    );
    assert_eq!(cfg.thinking(&ProviderName::anthropic()), DEFAULT_THINKING);

    let yaml = serde_yaml::to_string(&cfg).unwrap();
    let again: Config = serde_yaml::from_str(&yaml).unwrap();
    assert_eq!(again.thinking(&ProviderName::openai()), "off");
    assert_eq!(again.effort(&ProviderName::openai()), "high");

    cfg.clear_thinking(&ProviderName::openai());
    assert_eq!(cfg.thinking(&ProviderName::openai()), DEFAULT_THINKING);
    assert_eq!(cfg.effort(&ProviderName::openai()), "high");
}

/// The default effort is one per provider, falls back to `low`, and stays
/// where earlier configs saved it.
#[test]
fn effort_defaults_are_per_provider_and_read_existing_configs() {
    let mut cfg = Config::default();
    assert_eq!(cfg.effort(&ProviderName::anthropic()), DEFAULT_EFFORT);
    cfg.set_effort(&ProviderName::openai(), "xhigh");
    assert_eq!(cfg.effort(&ProviderName::openai()), "xhigh");
    assert_eq!(cfg.effort(&ProviderName::anthropic()), DEFAULT_EFFORT);

    let existing: Config = serde_yaml::from_str(
        "capabilities:\n  thinking:\n    configurations:\n      anthropic: max\n",
    )
    .unwrap();
    assert_eq!(existing.effort(&ProviderName::anthropic()), "max");
}

#[test]
fn capability_config_values_can_be_typed_and_reset() {
    let mut cfg = Config::default();
    cfg.set_capability_config_value("example", "limit", serde_json::json!(12));
    assert_eq!(
        cfg.capability_config_value("example", "limit"),
        Some(&serde_json::json!(12))
    );

    cfg.remove_capability_config("example", "limit");
    assert_eq!(cfg.capability_config_value("example", "limit"), None);
}

/// Regression: an older config with `telemetry: <bool>` must still
/// deserialize. If it doesn't, `load_config` silently drops the whole
/// file and a later save overwrites the user's providers/model/keys.
#[test]
fn legacy_telemetry_bool_still_parses() {
    let yaml = "model:\n  provider: anthropic\n  id: some-model\n\
                    telemetry: false\n\
                    providers:\n  \
                      anthropic:\n    \
                        api_key: secret\n";
    let cfg: Config = serde_yaml::from_str(yaml).expect("legacy config must parse");
    assert_eq!(cfg.model, Some("anthropic:some-model".parse().unwrap()));
    assert!(!cfg.telemetry.enabled(), "bool should map onto .enabled");
    // The rest of TelemetrySettings falls back to defaults — and the
    // endpoint has no default, so it stays empty.
    assert!(cfg.telemetry.endpoint().is_empty());
    // Crucially, the providers section survives.
    assert!(cfg.providers.contains_key(&ProviderName::anthropic()));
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
fn log_retention_defaults_to_fourteen_days_and_round_trips() {
    let cfg: Config = serde_yaml::from_str("model: null\n").expect("must parse");
    assert_eq!(cfg.logger.retention_days, None);
    assert_eq!(cfg.logger.retention_days(), 14);
    assert!(!serde_yaml::to_string(&cfg)
        .unwrap()
        .contains("retention_days"));

    let cfg: Config = serde_yaml::from_str("logger:\n  retention_days: 0\n").expect("must parse");
    assert_eq!(cfg.logger.retention_days(), 0, "0 keeps logs forever");
    let back: Config = serde_yaml::from_str(&serde_yaml::to_string(&cfg).unwrap()).unwrap();
    assert_eq!(back.logger.retention_days, Some(0));
}

#[test]
fn ui_defaults_to_auto_theme_and_standard_diffs_and_round_trips() {
    let cfg: Config = serde_yaml::from_str("model: null\n").expect("must parse");
    assert_eq!(cfg.ui.theme(), ThemeChoice::Auto);
    assert_eq!(cfg.ui.diff_palette(), DiffPalette::Standard);
    let written = serde_yaml::to_string(&cfg).unwrap();
    assert!(!written.contains("theme") && !written.contains("diff_palette"));

    for (yaml, theme, palette) in [
        (
            "ui:\n  theme: dark\n",
            ThemeChoice::Dark,
            DiffPalette::Standard,
        ),
        (
            "ui:\n  theme: light\n  diff_palette: colour-blind-safe\n",
            ThemeChoice::Light,
            DiffPalette::ColourBlindSafe,
        ),
        (
            "ui:\n  theme: auto\n  diff_palette: standard\n",
            ThemeChoice::Auto,
            DiffPalette::Standard,
        ),
    ] {
        let cfg: Config = serde_yaml::from_str(yaml).expect("must parse");
        assert_eq!(cfg.ui.theme(), theme, "{yaml}");
        assert_eq!(cfg.ui.diff_palette(), palette, "{yaml}");
        let written = serde_yaml::to_string(&cfg).unwrap();
        assert!(written.contains(yaml.trim_end()), "{written}");
    }
}

#[test]
fn an_unknown_theme_is_a_load_error() {
    assert!(serde_yaml::from_str::<Config>("ui:\n  theme: solarized\n").is_err());
    assert!(serde_yaml::from_str::<Config>("ui:\n  diff_palette: red-green\n").is_err());
}

#[test]
fn raw_stream_capture_is_off_by_default_and_round_trips() {
    let cfg: Config = serde_yaml::from_str("model: null\n").expect("must parse");
    assert!(!cfg.logger.capture_raw_streams(), "off unless set");
    assert!(!serde_yaml::to_string(&cfg)
        .unwrap()
        .contains("capture_raw_streams"));

    let cfg: Config =
        serde_yaml::from_str("logger:\n  capture_raw_streams: true\n").expect("must parse");
    assert!(cfg.logger.capture_raw_streams());
    let back: Config = serde_yaml::from_str(&serde_yaml::to_string(&cfg).unwrap()).unwrap();
    assert_eq!(back.logger.capture_raw_streams, Some(true));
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
    assert_eq!(cfg.constrain_tools(&ProviderName::openai()), Some(true));
    // Absent flag → None (caller applies its own default).
    assert_eq!(cfg.constrain_tools(&ProviderName::anthropic()), None);
}

/// No code path can serialize a key the process holds: `resolved_keys` is
/// `serde(skip)`, and `Debug` names whose keys are held and nothing more.
#[test]
fn a_held_key_is_never_serialized_and_debug_names_only_whose() {
    const KEY: &str = "sk-held-CANARY-0123456789";
    let mut cfg = Config::default();
    let groq = ProviderName::new("Groq").unwrap();
    cfg.providers.insert(
        groq.clone(),
        ProviderConfig {
            protocol: Some(BackendProtocol::OpenAi),
            ..Default::default()
        },
    );
    cfg.set_resolved_key(&groq, Some(KEY.into()));
    cfg.set_resolved_key(&ProviderName::openai(), Some(KEY.into()));
    assert_eq!(cfg.api_key(&groq).unwrap().expose_secret(), KEY);

    let yaml = serde_yaml::to_string(&cfg).expect("serializes");
    assert!(!yaml.contains(KEY) && !yaml.contains("api_key"), "{yaml}");
    let json = serde_json::to_string(&cfg).expect("serializes");
    assert!(!json.contains(KEY), "{json}");
    let debug = format!("{cfg:?}");
    assert!(!debug.contains(KEY), "{debug}");
    assert!(
        debug.contains("resolved_keys") && debug.contains("Groq"),
        "{debug}"
    );
    assert!(!format!("{:?}", cfg.providers[&groq]).contains(KEY));

    // `apply_key_change` keeps the mark in step and nothing else.
    let mut global = Config::default();
    global.apply_key_change(&groq, Some(KEY.into()));
    assert!(global.providers[&groq].has_keyring_secret);
    let yaml = serde_yaml::to_string(&global).unwrap();
    assert!(yaml.contains("has_keyring_secret: true"), "{yaml}");
    assert!(!yaml.contains(KEY), "{yaml}");
    global.apply_key_change(&groq, None);
    assert!(!global.providers[&groq].has_keyring_secret);
    assert!(global.api_key(&groq).is_none());
    assert!(!serde_yaml::to_string(&global)
        .unwrap()
        .contains("has_keyring_secret"));
}

#[test]
fn extra_body_reads_per_provider() {
    let yaml = "providers:\n  \
                      openai:\n    \
                        base_url: http://localhost:8000/v1\n    \
                        extra_body:\n      \
                          guided_decoding_backend: outlines\n";
    let cfg: Config = serde_yaml::from_str(yaml).expect("must parse");
    let extra = cfg
        .provider_extra_body(&ProviderName::openai())
        .expect("extra_body set");
    assert_eq!(
        extra.get("guided_decoding_backend"),
        Some(&serde_json::json!("outlines"))
    );
    // Absent → None.
    assert_eq!(cfg.provider_extra_body(&ProviderName::anthropic()), None);
}

#[test]
fn stream_watchdog_reads_at_the_provider_and_the_model() {
    let yaml = "providers:\n  \
                      openai:\n    \
                        stream_watchdog: {silence_secs: 90, hard_limit_secs: 300}\n    \
                        models:\n      \
                          m: {stream_watchdog: {silence_secs: 0}}\n";
    let cfg: Config = serde_yaml::from_str(yaml).expect("must parse");
    assert_eq!(
        cfg.provider_stream_watchdog(&ProviderName::openai()),
        Some(model::StreamWatchdog {
            silence_secs: Some(90),
            hard_limit_secs: Some(300),
        })
    );
    assert_eq!(
        cfg.model_settings(&"openai:m".parse().unwrap())
            .stream_watchdog,
        Some(model::StreamWatchdog {
            silence_secs: Some(0),
            hard_limit_secs: None,
        })
    );
    // Absent → None, and an unset watchdog is not written back.
    assert_eq!(
        cfg.provider_stream_watchdog(&ProviderName::anthropic()),
        None
    );
    assert!(!serde_yaml::to_string(&Config::default())
        .unwrap()
        .contains("stream_watchdog"));
}

#[test]
fn every_provider_key_variable_is_scrubbed_from_child_environments() {
    // `SECRET_ENV_VARS` is what the shell tool removes from a child's
    // environment; a provider whose fallback variable is missing from it would
    // leak its key to every `bash` call.
    for provider in [ProviderName::anthropic(), ProviderName::openai()] {
        let var = api_key_env_var(&provider).expect("a legacy name has a key variable");
        assert!(
            SECRET_ENV_VARS.contains(&var),
            "{provider} key variable is not scrubbed"
        );
    }
    for search in ["EXA_API_KEY", "TAVILY_API_KEY", "BRAVE_API_KEY"] {
        assert!(
            SECRET_ENV_VARS.contains(&search),
            "{search} is not scrubbed"
        );
    }
}

#[test]
fn allow_insecure_http_is_off_unless_set_and_survives_a_round_trip() {
    assert!(!Config::default().allow_insecure_http(&ProviderName::openai()));
    let yaml = "providers:\n  \
                      openai:\n    \
                        base_url: http://proxy.example.com/v1\n    \
                        allow_insecure_http: true\n";
    let cfg: Config = serde_yaml::from_str(yaml).expect("opt-in parses");
    assert!(cfg.allow_insecure_http(&ProviderName::openai()));
    assert!(!cfg.allow_insecure_http(&ProviderName::anthropic()));
    let written = serde_yaml::to_string(&cfg).expect("serializes");
    assert!(written.contains("allow_insecure_http: true"), "{written}");
    // Unset stays absent on disk rather than written as `null`.
    let bare = serde_yaml::to_string(&Config::default()).expect("serializes");
    assert!(!bare.contains("allow_insecure_http"), "{bare}");
}

/// A provider section names its engine (`auto` when unset); an unknown name
/// is refused with the engines it could have been.
#[test]
fn a_provider_names_its_engine_or_detects_it() {
    let yaml = "providers:\n  openai:\n    base_url: http://localhost:8000/v1\n    engine: vllm\n  anthropic:\n    engine: auto\n";
    let cfg: Config = serde_yaml::from_str(yaml).expect("engine config parses");
    assert_eq!(
        cfg.provider_engine(&ProviderName::openai()),
        model::EngineChoice::Named(model::Engine::Vllm)
    );
    assert_eq!(
        cfg.provider_engine(&ProviderName::anthropic()),
        model::EngineChoice::Auto
    );
    assert_eq!(
        Config::default().provider_engine(&ProviderName::openai()),
        model::EngineChoice::Auto,
        "unset is auto"
    );
    let Err(error) = serde_yaml::from_str::<Config>("providers:\n  openai:\n    engine: vllm2\n")
    else {
        panic!("an unknown engine is refused");
    };
    let error = error.to_string();
    assert!(error.contains("unknown engine `vllm2`"), "{error}");
    assert!(error.contains("lmstudio"), "{error}");
}

/// An engine that was removed no longer parses: the error names the valid
/// engines, and there is no migration.
#[test]
fn a_removed_engine_name_fails_with_the_valid_ones() {
    for removed in ["litellm", "tgi", "koboldcpp", "localai", "jan"] {
        let yaml = format!("providers:\n  openai:\n    engine: {removed}\n");
        let Err(error) = serde_yaml::from_str::<Config>(&yaml) else {
            panic!("{removed} is no longer an engine");
        };
        let error = error.to_string();
        assert!(
            error.contains(&format!("unknown engine `{removed}`")),
            "{error}"
        );
        for engine in model::Engine::ALL {
            assert!(error.contains(engine.as_str()), "{error}");
        }
    }
}

/// A key from the environment must never reach another provider's endpoint, so
/// the variables apply to the names `anthropic` / `openai` only.
#[test]
fn the_env_fallback_applies_only_to_the_two_legacy_names() {
    assert_eq!(
        api_key_env_var(&ProviderName::anthropic()),
        Some("ANTHROPIC_API_KEY")
    );
    assert_eq!(
        api_key_env_var(&ProviderName::openai()),
        Some("OPENAI_API_KEY")
    );
    for other in ["Groq", "OpenAI", "Work OpenAI", "openai2"] {
        let name = ProviderName::new(other).unwrap();
        assert_eq!(api_key_env_var(&name), None, "{other}");
    }
}

#[test]
fn protocol_of_prefers_the_entry_then_the_legacy_name() {
    let mut cfg = Config::default();
    cfg.providers.insert(
        ProviderName::openai(),
        ProviderConfig {
            protocol: Some(BackendProtocol::Anthropic),
            ..Default::default()
        },
    );
    cfg.providers.insert(
        ProviderName::new("Groq").unwrap(),
        ProviderConfig::default(),
    );
    // An explicit protocol wins even over a legacy name.
    assert_eq!(
        cfg.protocol_of(&ProviderName::openai()),
        Some(BackendProtocol::Anthropic)
    );
    // No entry: only the legacy names resolve.
    assert_eq!(
        cfg.protocol_of(&ProviderName::anthropic()),
        Some(BackendProtocol::Anthropic)
    );
    assert_eq!(cfg.protocol_of(&ProviderName::new("Nope").unwrap()), None);
    // An entry with no protocol under a custom name is the unresolved case.
    assert_eq!(cfg.protocol_of(&ProviderName::new("Groq").unwrap()), None);
    assert_eq!(
        cfg.unresolved_protocol().map(ProviderName::as_str),
        Some("Groq")
    );
}

/// The effort a user chose is kept per provider NAME, so two providers on one
/// protocol can differ, and the legacy keys are the old ones.
#[test]
fn effort_is_stored_per_provider_name() {
    let mut cfg = Config::default();
    let groq = ProviderName::new("Groq").unwrap();
    let work = ProviderName::new("Work OpenAI").unwrap();
    cfg.set_effort(&groq, "high");
    cfg.set_effort(&work, "low");
    cfg.set_effort(&ProviderName::openai(), "medium");
    assert_eq!(cfg.effort(&groq), "high");
    assert_eq!(cfg.effort(&work), "low");
    assert_eq!(cfg.effort(&ProviderName::openai()), "medium");
    assert_eq!(cfg.effort(&ProviderName::anthropic()), DEFAULT_EFFORT);
    // The legacy key is exactly where older configs kept it.
    assert_eq!(
        cfg.capability_config_value("thinking", "openai")
            .and_then(|v| v.as_str()),
        Some("medium")
    );
}

/// A section written into the global doc for a provider only the project file
/// declares takes the project's protocol along; nothing else is touched.
#[test]
fn a_global_section_inherits_the_protocol_the_merged_view_resolves() {
    let groq = ProviderName::new("Groq").unwrap();
    let mut merged = Config::default();
    merged.providers.insert(
        groq.clone(),
        ProviderConfig {
            protocol: Some(BackendProtocol::OpenAi),
            ..Default::default()
        },
    );
    // The global doc gained a bare section by an edit.
    let mut global = Config::default();
    global
        .providers
        .insert(groq.clone(), ProviderConfig::default());
    global
        .providers
        .insert(ProviderName::openai(), ProviderConfig::default());
    assert!(global.unresolved_protocol().is_some());
    global.inherit_protocols(&merged);
    assert_eq!(global.unresolved_protocol(), None);
    assert_eq!(
        global.providers[&groq].protocol,
        Some(BackendProtocol::OpenAi)
    );
    assert_eq!(
        global.providers[&ProviderName::openai()].protocol,
        None,
        "a legacy name needs no protocol line"
    );
}

/// A provider named `openai` that was pointed at an Anthropic-compatible
/// endpoint must not send `OPENAI_API_KEY` there: the environment fallback is
/// the legacy name's AND its protocol's.
#[test]
fn the_env_key_never_follows_a_legacy_name_onto_the_other_protocol() {
    let mut cfg = Config::default();
    cfg.providers.insert(
        ProviderName::openai(),
        ProviderConfig {
            protocol: Some(BackendProtocol::Anthropic),
            ..Default::default()
        },
    );
    assert_eq!(cfg.env_key_var(&ProviderName::openai()), None);
    // Plain legacy names, and a name whose entry restates its own protocol,
    // keep their variables; custom names have none.
    assert_eq!(
        Config::default().env_key_var(&ProviderName::openai()),
        Some("OPENAI_API_KEY")
    );
    assert_eq!(
        Config::default().env_key_var(&ProviderName::anthropic()),
        Some("ANTHROPIC_API_KEY")
    );
    cfg.providers
        .get_mut(&ProviderName::openai())
        .unwrap()
        .protocol = Some(BackendProtocol::OpenAi);
    assert_eq!(
        cfg.env_key_var(&ProviderName::openai()),
        Some("OPENAI_API_KEY")
    );
    assert_eq!(cfg.env_key_var(&ProviderName::new("Groq").unwrap()), None);
}

#[test]
fn the_step_limit_is_unset_by_default_and_round_trips() {
    let cfg: Config = serde_yaml::from_str("model: null\n").expect("must parse");
    assert_eq!(cfg.agent.max_iterations(), None);
    assert!(!serde_yaml::to_string(&cfg)
        .unwrap()
        .contains("max_iterations"));

    let cfg: Config = serde_yaml::from_str("agent:\n  max_iterations: 150\n").expect("must parse");
    assert_eq!(cfg.agent.max_iterations(), Some(150));
    let back: Config = serde_yaml::from_str(&serde_yaml::to_string(&cfg).unwrap()).unwrap();
    assert_eq!(back.agent.max_iterations, Some(150));
}
