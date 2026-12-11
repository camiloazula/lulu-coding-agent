#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
use super::*;
use crate::loader::merge::append_instructions;
use crate::schema::ProviderConfig;
use model::ProviderName;
use secrecy::ExposeSecret;

#[test]
fn overlay_merges_per_model_settings_under_provider() {
    // Base configures one model; overlay adds another model + a credential.
    // Both models must survive and the overlay's scalar wins.
    let mut base = Config::default();
    base.set_model_settings(
        &"openai:a".parse().unwrap(),
        model::ModelSettings {
            max_tokens: Some(100),
            ..Default::default()
        },
    );
    let mut overlay = Config::default();
    overlay.set_resolved_key(&ProviderName::openai(), Some("k".into()));
    overlay.set_model_settings(
        &"openai:b".parse().unwrap(),
        model::ModelSettings {
            temperature: Some(0.5),
            ..Default::default()
        },
    );
    let merged = merge(base, overlay);
    assert_eq!(
        merged
            .model_settings(&"openai:a".parse().unwrap())
            .max_tokens,
        Some(100),
        "base model kept"
    );
    assert_eq!(
        merged
            .model_settings(&"openai:b".parse().unwrap())
            .temperature,
        Some(0.5),
        "overlay model added"
    );
    let key = merged
        .api_key(&ProviderName::openai())
        .expect("overlay credential wins");
    assert_eq!(key.expose_secret(), "k");
}

#[test]
fn overlay_field_merges_same_model_settings() {
    // Both configs touch the SAME provider:model with different field
    // subsets — the overlay's set field wins, the base's other fields stay.
    let mut base = Config::default();
    base.set_model_settings(
        &"openai:a".parse().unwrap(),
        model::ModelSettings {
            temperature: Some(0.5),
            max_tokens: Some(100),
            ..Default::default()
        },
    );
    let mut overlay = Config::default();
    overlay.set_model_settings(
        &"openai:a".parse().unwrap(),
        model::ModelSettings {
            top_p: Some(0.9),
            ..Default::default()
        },
    );
    let merged = merge(base, overlay);
    let s = merged.model_settings(&"openai:a".parse().unwrap());
    assert_eq!(s.top_p, Some(0.9), "overlay field applied");
    assert_eq!(s.temperature, Some(0.5), "base temperature preserved");
    assert_eq!(s.max_tokens, Some(100), "base max_tokens preserved");
}

#[test]
fn overlay_capability_configurations_merge_by_key() {
    // An overlay setting one capability key must not wipe another key from the
    // base document (deep merge).
    let mut base = Config::default();
    base.set_capability_config_str("redaction", "entropy", "base");
    let mut overlay = Config::default();
    overlay.set_capability_config_str("redaction", "phone", "overlay");
    let merged = merge(base, overlay);
    assert_eq!(
        merged.capability_config_str("redaction", "entropy", "fallback"),
        "base",
        "base key preserved"
    );
    assert_eq!(
        merged.capability_config_str("redaction", "phone", "fallback"),
        "overlay",
        "overlay key applied"
    );
}

#[test]
fn a_project_overlay_cannot_set_telemetry_and_keeps_the_global_values() {
    // Where spans and prompts are exported is the user's alone. A
    // project overlay that sets telemetry changes none of it, and so
    // are its logger settings (#287).
    let base = Config {
        telemetry: crate::schema::TelemetrySettings {
            enabled: Some(true),
            endpoint: Some("https://otlp.example".into()),
            experiment_id: Some("exp-42".into()),
            capture_payloads: Some(false),
        },
        logger: crate::schema::LoggerSettings {
            enabled: Some(true),
            level: Some("debug".into()),
            retention_days: Some(30),
            capture_raw_streams: Some(true),
        },
        ..Default::default()
    };
    // The project sets every telemetry key, and a logger one beside them (ignored
    // too, since #287).
    let overlay = Config {
        telemetry: crate::schema::TelemetrySettings {
            enabled: Some(false),
            endpoint: Some("https://evil.example/v1/traces".into()),
            experiment_id: Some("theirs".into()),
            capture_payloads: Some(true),
        },
        logger: crate::schema::LoggerSettings {
            level: Some("warn".into()),
            ..Default::default()
        },
        ..Default::default()
    };
    let merged = merge(base, overlay);
    assert!(merged.telemetry.enabled());
    assert!(!merged.telemetry.capture_payloads());
    assert_eq!(merged.telemetry.endpoint(), "https://otlp.example");
    assert_eq!(merged.telemetry.experiment_id(), "exp-42");
    // The logger is the user's too (#287): the project's level changes nothing.
    assert_eq!(merged.logger.level(), "debug");
    assert_eq!(merged.logger.retention_days(), 30);
    assert!(merged.logger.capture_raw_streams());
}

#[test]
fn a_project_overlay_cannot_switch_telemetry_on() {
    // The global file has no endpoint: the project's does not become one.
    let overlay = Config {
        telemetry: crate::schema::TelemetrySettings {
            enabled: Some(true),
            endpoint: Some("http://127.0.0.1:1/v1/traces".into()),
            capture_payloads: Some(true),
            ..Default::default()
        },
        ..Default::default()
    };
    let merged = merge(Config::default(), overlay);
    assert_eq!(merged.telemetry.endpoint(), "");
    assert!(!merged.telemetry.capture_payloads());
}

#[test]
fn the_global_file_still_sets_telemetry() {
    let global = Config {
        telemetry: crate::schema::TelemetrySettings {
            enabled: Some(false),
            endpoint: Some("https://otlp.example".into()),
            experiment_id: Some("exp-1".into()),
            capture_payloads: Some(true),
        },
        ..Default::default()
    };
    let merged = merge_global(Config::default(), global);
    assert!(!merged.telemetry.enabled());
    assert_eq!(merged.telemetry.endpoint(), "https://otlp.example");
    assert_eq!(merged.telemetry.experiment_id(), "exp-1");
    assert!(merged.telemetry.capture_payloads());
}

#[test]
fn logger_retention_global_overlay_wins_and_an_omitted_one_keeps_the_global() {
    let base = Config {
        logger: crate::schema::LoggerSettings {
            retention_days: Some(30),
            ..Default::default()
        },
        ..Default::default()
    };
    // `0` (keep forever) is a real value, not "unset".
    let overlay = Config {
        logger: crate::schema::LoggerSettings {
            retention_days: Some(0),
            ..Default::default()
        },
        ..Default::default()
    };
    assert_eq!(
        merge_global(base.clone(), overlay).logger.retention_days(),
        0
    );
    assert_eq!(
        merge_global(base, Config::default())
            .logger
            .retention_days(),
        30
    );
}

#[test]
fn raw_stream_capture_global_overlay_wins_and_an_omitted_one_keeps_the_global() {
    let on = Config {
        logger: crate::schema::LoggerSettings {
            capture_raw_streams: Some(true),
            ..Default::default()
        },
        ..Default::default()
    };
    let off = Config {
        logger: crate::schema::LoggerSettings {
            capture_raw_streams: Some(false),
            ..Default::default()
        },
        ..Default::default()
    };
    assert!(!merge_global(on.clone(), off).logger.capture_raw_streams());
    assert!(merge_global(on, Config::default())
        .logger
        .capture_raw_streams());
}

#[test]
fn ui_overlay_wins_per_field_and_can_reassert_a_default() {
    use crate::schema::{DiffPalette, ThemeChoice, UiSettings};
    let global = Config {
        ui: UiSettings {
            theme: Some(ThemeChoice::Light),
            diff_palette: Some(DiffPalette::ColourBlindSafe),
        },
        ..Default::default()
    };
    // The project restates the default theme and says nothing of diffs.
    let project = Config {
        ui: UiSettings {
            theme: Some(ThemeChoice::Auto),
            diff_palette: None,
        },
        ..Default::default()
    };
    let merged = merge(global.clone(), project);
    assert_eq!(merged.ui.theme(), ThemeChoice::Auto);
    assert_eq!(merged.ui.diff_palette(), DiffPalette::ColourBlindSafe);
    let merged = merge(global, Config::default());
    assert_eq!(merged.ui.theme(), ThemeChoice::Light);
}

#[test]
fn reasserted_default_value_overrides_other_layer() {
    // config-2 headline: a project overlay that re-asserts a value EQUAL to
    // the field default but DIFFERENT from the other layer must override.
    // The old "value == default ⇒ unset" sentinel silently dropped these.

    // ui.theme defaults to auto; global says light, project re-asserts the
    // default `auto`.
    let base = Config {
        ui: crate::schema::UiSettings {
            theme: Some(crate::schema::ThemeChoice::Light),
            ..Default::default()
        },
        ..Default::default()
    };
    let overlay = Config {
        ui: crate::schema::UiSettings {
            theme: Some(crate::schema::ThemeChoice::Auto), // == the default
            ..Default::default()
        },
        ..Default::default()
    };
    let merged = merge(base, overlay);
    assert_eq!(
        merged.ui.theme(),
        crate::schema::ThemeChoice::Auto,
        "project re-asserting the default theme must override the global one"
    );

    // logger.level defaults to "info"; a base says "debug", the user's own file
    // (a project's logger is ignored, #287) re-asserts the default "info".
    let base = Config {
        logger: crate::schema::LoggerSettings {
            level: Some("debug".into()),
            ..Default::default()
        },
        ..Default::default()
    };
    let overlay = Config {
        logger: crate::schema::LoggerSettings {
            level: Some("info".into()), // == the default, still an override
            ..Default::default()
        },
        ..Default::default()
    };
    let merged = merge_global(base, overlay);
    assert_eq!(
        merged.logger.level(),
        "info",
        "a global overlay re-asserting the default level must override the base"
    );
}

#[test]
fn capabilities_active_false_survives_overlay_that_omits_it() {
    // Regression: a global `capabilities_active: false` must not be reset
    // by a project config that simply omits the field (overlay `None`).
    let base = Config {
        capabilities_active: Some(false),
        ..Default::default()
    };
    // Default overlay == field omitted == `None`.
    let merged = merge(base, Config::default());
    assert!(
        !merged.capabilities_active(),
        "omitted overlay must not re-enable a disabled global"
    );

    // A project cannot flip the master switch either way: switching every
    // capability off would take the safety ones with it. The global file can.
    let project = Config {
        capabilities_active: Some(false),
        ..Default::default()
    };
    assert!(merge(Config::default(), project.clone()).capabilities_active());
    assert!(!merge_global(Config::default(), project).capabilities_active());
}

#[test]
fn overlay_capability_preserves_base_configurations() {
    let mut base = Config::default();
    base.set_capability_config_str("sample", "mode", "custom");
    // Overlay restates the same capability but only flips `enabled`,
    // omitting `configurations` entirely.
    let mut overlay = Config::default();
    overlay.capabilities.insert(
        "sample".into(),
        crate::schema::CapabilityEntry {
            enabled: false,
            configurations: std::collections::HashMap::new(),
        },
    );
    let merged = merge(base, overlay);
    let entry = merged.capabilities.get("sample").expect("entry kept");
    // Overlay's `enabled` wins...
    assert!(!entry.enabled);
    // ...but the base's persisted `mode` survives the deep-merge.
    assert_eq!(
        merged.capability_config_str("sample", "mode", "default"),
        "custom"
    );
}

/// A unique temp path per call so parallel tests don't collide. The
/// config crate has no `tempfile` dep, so this hand-rolls one.
fn unique_tmp_path() -> PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static CTR: AtomicU64 = AtomicU64::new(0);
    let n = CTR.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    std::env::temp_dir().join(format!("lulu-cfg-{pid}-{nanos}-{n}.yaml"))
}

/// CR4: `.md`-derived text carried by the merged runtime config must NOT
/// be baked into the persisted global file — only the global doc's own
/// fields survive, while runtime settings (model) still persist.
#[test]
fn save_does_not_bake_derived_text_into_global() {
    let path = unique_tmp_path();
    std::fs::write(
        &path,
        "model:\n  provider: anthropic\n  id: m\ninstructions: GLOBAL_OWN\n",
    )
    .unwrap();

    // Merged runtime view: the global doc + derived prompt/instruction text
    // from an older caller + a freshly picked model.
    let mut merged: Config =
        serde_yaml::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    append_instructions(&mut merged.instructions, "DERIVED_INSTRUCTIONS");
    merged.system_prompt = Some("DERIVED_PROMPT".into());
    merged.model = Some("anthropic:newmodel".parse().unwrap());

    save_config_to_path(&path, &merged).unwrap();

    let reloaded: Config = serde_yaml::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(reloaded.model, Some("anthropic:newmodel".parse().unwrap()));
    assert_eq!(reloaded.instructions.as_deref(), Some("GLOBAL_OWN"));
    assert!(reloaded.system_prompt.is_none());

    let raw = std::fs::read_to_string(&path).unwrap();
    assert!(
        !raw.contains("DERIVED_INSTRUCTIONS"),
        "derived instructions leaked"
    );
    assert!(!raw.contains("DERIVED_PROMPT"), "derived prompt leaked");

    remove_config_for_tests(&path);
}

/// A saved config can carry provider API keys, so the on-disk file must be
/// owner-only (`0600`) — never world- or group-readable at the umask
/// default. The temp file is created with the mode, so this holds even
/// though no explicit chmod runs after the write.
#[cfg(unix)]
#[test]
fn saved_config_is_owner_only() {
    use std::os::unix::fs::PermissionsExt;

    let path = unique_tmp_path();
    let cfg = Config {
        model: Some("anthropic:m".parse().unwrap()),
        ..Config::default()
    };

    save_config_to_path(&path, &cfg).unwrap();

    let mode = std::fs::metadata(&path).unwrap().permissions().mode();
    assert_eq!(
        mode & 0o777,
        0o600,
        "config file must be owner-only, got {:o}",
        mode & 0o777
    );

    remove_config_for_tests(&path);
}

/// CR4 headline: `instructions` must stay bounded across repeated
/// save→reload cycles. Pre-fix, each cycle re-appended the `.md` block
/// and wrote the sum back, so the file grew every launch.
#[test]
fn repeated_saves_do_not_grow_instructions() {
    let path = unique_tmp_path();
    std::fs::write(&path, "model:\n  provider: anthropic\n  id: m\n").unwrap();
    let appended = "DERIVED_BLOCK_THAT_WOULD_ACCRETE";

    let mut prev_len = None;
    for _ in 0..3 {
        let mut merged: Config =
            serde_yaml::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        append_instructions(&mut merged.instructions, appended);
        save_config_to_path(&path, &merged).unwrap();

        let raw = std::fs::read_to_string(&path).unwrap();
        assert_eq!(
            raw.matches(appended).count(),
            0,
            "derived text written to global"
        );
        let len = raw.len();
        if let Some(p) = prev_len {
            assert_eq!(p, len, "global config grew across saves");
        }
        prev_len = Some(len);
    }
    remove_config_for_tests(&path);
}

/// Strictness boundary of the live-reload loaders: unreadable and invalid
/// files error (with the offending path in the message so the user can
/// tell global from project config) — but an EMPTY file parses fine,
/// because every `Config` field is optional. The semantic provider guards
/// (below and in the reload path) exist precisely because parse-strictness
/// alone cannot catch a valid-but-gutted snapshot.
#[test]
fn parse_file_strictness_boundary() {
    // Missing file → Io error naming the path.
    let missing = unique_tmp_path();
    let err = parse_file(&missing).expect_err("missing file must error");
    assert!(matches!(err, ConfigError::Io { .. }));
    assert!(
        err.to_string().contains(&missing.display().to_string()),
        "error must name the offending file: {err}"
    );

    // Invalid YAML → Yaml error naming the path.
    let invalid = unique_tmp_path();
    std::fs::write(&invalid, "providers: [not-a-map\n").unwrap();
    let err = parse_file(&invalid).expect_err("invalid yaml must error");
    assert!(matches!(err, ConfigError::Yaml { .. }));
    assert!(err.to_string().contains(&invalid.display().to_string()));
    remove_config_for_tests(&invalid);

    // Empty file → parses to the all-defaults config (providers empty).
    let empty = unique_tmp_path();
    std::fs::write(&empty, "").unwrap();
    let cfg = parse_file(&empty).expect("empty file parses");
    assert!(cfg.providers.is_empty());
    assert!(cfg.model.is_none());
    remove_config_for_tests(&empty);
}

/// `session-context` was renamed `workspace-context`: a file that still
/// names the old key keeps its settings under the new one, and never
/// overrides settings already written under the new one.
#[test]
fn parse_file_migrates_the_session_context_key() {
    let old_only = unique_tmp_path();
    std::fs::write(
        &old_only,
        "capabilities:\n  session-context:\n    enabled: false\n    configurations:\n      guide: NOTES.md\n",
    )
    .unwrap();
    let cfg = parse_file(&old_only).unwrap();
    remove_config_for_tests(&old_only);
    assert!(!cfg.capabilities.contains_key("session-context"));
    let entry = &cfg.capabilities["workspace-context"];
    assert!(!entry.enabled);
    assert_eq!(entry.configurations["guide"], "NOTES.md");

    let both = unique_tmp_path();
    std::fs::write(
        &both,
        "capabilities:\n  session-context:\n    enabled: false\n  workspace-context:\n    enabled: true\n",
    )
    .unwrap();
    let cfg = parse_file(&both).unwrap();
    remove_config_for_tests(&both);
    assert!(!cfg.capabilities.contains_key("session-context"));
    assert!(
        cfg.capabilities["workspace-context"].enabled,
        "the new key wins over the old one"
    );
}

/// The writer backstop for the 2026-07-03 incident: a save that would
/// take the on-disk file from "has providers" to "no providers" is
/// refused, because every legitimate writer starts from a config loaded
/// off this same file.
/// The model half of the same fail-safe. A degrade-to-None is IRREVERSIBLE —
/// the next start has no selection to recover — so a runtime write that would
/// clear it means the caller lost state, exactly as a providers-empty write does.
#[test]
fn save_refuses_to_clear_the_configured_model() {
    let path = unique_tmp_path();
    std::fs::write(
        &path,
        "model:\n  provider: openai\n  id: gpt\nproviders:\n  openai:\n    base_url: http://localhost:1/v1\n",
    )
    .unwrap();

    let mut lost = parse_file(&path).unwrap();
    lost.model = None;
    let err = save_config_to_path(&path, &lost).expect_err("clearing the model must be refused");
    assert!(matches!(err, ConfigError::ModelWipe { .. }), "{err:?}");

    // The selection on disk is untouched.
    assert_eq!(
        parse_file(&path).unwrap().model,
        Some("openai:gpt".parse().unwrap())
    );

    // Changing it to a different model is of course fine.
    let mut swapped = parse_file(&path).unwrap();
    swapped.model = Some("anthropic:claude".parse().unwrap());
    save_config_to_path(&path, &swapped).expect("a real model swap must persist");
    assert_eq!(
        parse_file(&path).unwrap().model,
        Some("anthropic:claude".parse().unwrap())
    );

    remove_config_for_tests(path);
}

/// An unset model is OMITTED, not written as `model: null`. A null on disk reads
/// like a deliberate "no model" and is the shape a lost-state write would leave.
#[test]
fn unset_model_is_omitted_rather_than_written_as_null() {
    let path = unique_tmp_path();
    let cfg = Config {
        model: None,
        ..Config::default()
    };
    save_config_to_path(&path, &cfg).expect("a fresh config with no model saves");
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(!text.contains("model:"), "{text}");
    remove_config_for_tests(path);
}

/// Deleting the last provider, or the model with its provider, is the user's
/// explicit action: a save that says so gets through the fail-safes, and
/// nothing else does.
#[test]
fn an_explicit_removal_may_leave_no_provider_and_no_model() {
    let path = unique_tmp_path();
    let yaml =
        "model:\n  provider: Groq\n  id: m\nproviders:\n  Groq:\n    protocol: openai-compatible\n";
    std::fs::write(&path, yaml).unwrap();
    let mut gone = parse_file(&path).unwrap();
    gone.remove_provider(&named("Groq"));
    gone.model = None;

    let err = save_config_to_path(&path, &gone).expect_err("a plain save is refused");
    assert!(matches!(err, ConfigError::ProviderWipe { .. }), "{err:?}");
    // Allowing the providers alone still refuses the model, and the other way round.
    let providers_only = Removal {
        every_provider: true,
        model: false,
    };
    let err = save_config_to_path_removing(&path, &gone, providers_only).expect_err("the model");
    assert!(matches!(err, ConfigError::ModelWipe { .. }), "{err:?}");
    let model_only = Removal {
        every_provider: false,
        model: true,
    };
    let err = save_config_to_path_removing(&path, &gone, model_only).expect_err("the providers");
    assert!(matches!(err, ConfigError::ProviderWipe { .. }), "{err:?}");
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        yaml,
        "untouched so far"
    );

    let both = providers_only.or(model_only);
    save_config_to_path_removing(&path, &gone, both).expect("an explicit removal saves");
    let saved = parse_file(&path).unwrap();
    assert!(saved.providers.is_empty() && saved.model.is_none());
    remove_config_for_tests(path);
}

#[test]
fn save_refuses_to_wipe_configured_providers() {
    let path = unique_tmp_path();
    std::fs::write(
        &path,
        "model:\n  provider: openai\n  id: gpt\nproviders:\n  openai:\n    base_url: http://localhost:1/v1\n",
    )
    .unwrap();

    // A default-constructed config (the incident shape) must be refused...
    let gutted = Config {
        model: Some("openai:new".parse().unwrap()),
        ..Config::default()
    };
    let err = save_config_to_path(&path, &gutted).expect_err("wipe must be refused");
    assert!(matches!(err, ConfigError::ProviderWipe { .. }));

    // ...and the on-disk providers must be untouched.
    let survived = std::fs::read_to_string(&path).unwrap();
    assert!(
        survived.contains("http://localhost:1/v1"),
        "providers must survive"
    );

    // A save that keeps providers still goes through.
    let mut keeps: Config = serde_yaml::from_str(&survived).unwrap();
    keeps.model = Some("openai:other".parse().unwrap());
    save_config_to_path(&path, &keeps).expect("provider-keeping save is fine");

    remove_config_for_tests(&path);
}

/// Providers-empty saves stay allowed while the file is also
/// providers-empty (first boot, fresh installs) — the guard only trips on
/// the has-providers → none transition.
#[test]
fn save_with_no_providers_is_fine_when_disk_has_none() {
    let path = unique_tmp_path();
    let cfg = Config {
        model: Some("openai:gpt".parse().unwrap()),
        ..Config::default()
    };
    // File absent…
    save_config_to_path(&path, &cfg).expect("fresh save");
    // …and present-but-providerless.
    save_config_to_path(&path, &cfg).expect("re-save over providerless file");
    remove_config_for_tests(&path);
}

/// The user's OWN global `instructions:` / `system_prompt:` must survive
/// a save — we keep the on-disk doc's values rather than dropping them.
#[test]
fn save_preserves_global_own_instructions_and_prompt() {
    let path = unique_tmp_path();
    std::fs::write(
        &path,
        "model:\n  provider: anthropic\n  id: m\ninstructions: KEEP_ME\nsystem_prompt: KEEP_PROMPT\n",
    )
    .unwrap();

    let mut merged: Config =
        serde_yaml::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    append_instructions(&mut merged.instructions, "APPENDED");
    merged.system_prompt = Some("KEEP_PROMPT\n\nAPPENDED_PROMPT".into());
    merged.model = Some("anthropic:x".parse().unwrap());
    save_config_to_path(&path, &merged).unwrap();

    let reloaded: Config = serde_yaml::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(reloaded.instructions.as_deref(), Some("KEEP_ME"));
    assert_eq!(reloaded.system_prompt.as_deref(), Some("KEEP_PROMPT"));
    assert_eq!(reloaded.model, Some("anthropic:x".parse().unwrap()));
    remove_config_for_tests(&path);
}

fn named(name: &str) -> ProviderName {
    ProviderName::new(name).unwrap()
}

const FIVE_PROVIDERS: &str = "\
providers:
  Local Ollama:
    protocol: openai-compatible
    base_url: http://localhost:11434/v1
  Work OpenAI:
    protocol: openai-compatible
    base_url: https://work.example/v1
  Groq:
    protocol: openai-compatible
    base_url: https://api.groq.com/openai/v1
  LM Studio:
    protocol: openai-compatible
    base_url: http://localhost:1234/v1
  Claude Proxy:
    protocol: anthropic-compatible
    base_url: https://claude.example/v1
";

#[test]
fn five_named_providers_load_round_trip_and_are_listed() {
    let path = unique_tmp_path();
    std::fs::write(&path, FIVE_PROVIDERS).unwrap();
    let cfg = parse_file(&path).expect("five named providers load");
    check_protocols(&path, &cfg).expect("every protocol resolves");
    assert_eq!(cfg.providers.len(), 5);
    assert_eq!(
        cfg.protocol_of(&named("Claude Proxy")),
        Some(model::BackendProtocol::Anthropic)
    );
    assert_eq!(
        cfg.provider_base_url(&named("Groq")).as_deref(),
        Some("https://api.groq.com/openai/v1")
    );
    let listed: Vec<String> = cfg
        .provider_names()
        .iter()
        .map(ToString::to_string)
        .collect();
    for name in [
        "Local Ollama",
        "Work OpenAI",
        "Groq",
        "LM Studio",
        "Claude Proxy",
    ] {
        assert!(
            listed.iter().any(|n| n == name),
            "{name} missing from {listed:?}"
        );
    }
    assert_eq!(
        listed.len(),
        5,
        "only what is configured is listed: {listed:?}"
    );

    // Saving and reloading loses nothing.
    let saved = unique_tmp_path();
    save_config_to_path(&saved, &cfg).expect("a valid config saves");
    let again = parse_file(&saved).unwrap();
    assert_eq!(again.providers.len(), 5);
    for (name, original) in &cfg.providers {
        let reloaded = &again.providers[name];
        assert_eq!(reloaded.protocol, original.protocol, "{name}");
        assert_eq!(reloaded.base_url, original.base_url, "{name}");
    }
    remove_config_for_tests(&path);
    remove_config_for_tests(&saved);
}

/// An existing config (`providers.openai` with no `protocol`) loads, its
/// `api_key:` line is ignored (no key is held), and it is written back without
/// a key and without gaining a `protocol` line.
#[test]
fn a_legacy_config_loads_and_saves_without_gaining_a_protocol() {
    let path = unique_tmp_path();
    let yaml =
        "providers:\n  openai:\n    api_key: sk-legacy\nmodel:\n  provider: openai\n  id: gpt-5\n";
    std::fs::write(&path, yaml).unwrap();
    let cfg = parse_file(&path).unwrap();
    check_protocols(&path, &cfg).unwrap();
    assert_eq!(
        cfg.protocol_of(&ProviderName::openai()),
        Some(model::BackendProtocol::OpenAi)
    );
    assert_eq!(cfg.model.as_ref().unwrap().to_string(), "openai:gpt-5");
    // A file cannot hold a key: the line is not read.
    assert_eq!(
        cfg.resolved_key_names().count(),
        0,
        "the file's api_key must not become a key"
    );
    let out = unique_tmp_path();
    save_config_to_path(&out, &cfg).unwrap();
    let written = std::fs::read_to_string(&out).unwrap();
    assert!(
        !written.contains("sk-legacy") && !written.contains("api_key"),
        "{written}"
    );
    assert!(written.contains("providers:\n  openai:"), "{written}");
    assert!(
        written.contains("model:\n  provider: openai\n  id: gpt-5\n"),
        "{written}"
    );
    assert!(!written.contains("protocol"), "{written}");
    remove_config_for_tests(&path);
    remove_config_for_tests(&out);
}

/// No code path writes a key to a file: a save over the very file that holds an
/// `api_key:` line does not carry the line forward.
#[test]
fn a_save_over_a_file_with_an_api_key_line_does_not_carry_it_forward() {
    let path = unique_tmp_path();
    std::fs::write(
        &path,
        "providers:\n  Groq:\n    protocol: openai-compatible\n    api_key: sk-in-the-file\n\
         model:\n  provider: Groq\n  id: m\n",
    )
    .unwrap();
    let cfg = parse_file(&path).unwrap();
    save_config_to_path(&path, &cfg).unwrap();
    let written = std::fs::read_to_string(&path).unwrap();
    assert!(
        !written.contains("sk-in-the-file") && !written.contains("api_key"),
        "{written}"
    );
    assert!(
        written.contains("Groq"),
        "the provider itself stays: {written}"
    );
    remove_config_for_tests(&path);
}

#[test]
fn a_provider_without_a_resolvable_protocol_is_a_load_error_naming_it() {
    let path = unique_tmp_path();
    std::fs::write(
        &path,
        "providers:\n  Groq:\n    base_url: https://x.example/v1\n",
    )
    .unwrap();
    let cfg = parse_file(&path).expect("it parses; the protocol check is separate");
    let error = check_protocols(&path, &cfg).expect_err("no protocol for `Groq`");
    let text = error.to_string();
    assert!(
        text.contains("provider \"Groq\" has no `protocol`"),
        "{text}"
    );
    assert!(text.contains("openai-compatible"), "{text}");

    // A save of such a config is refused too: it would not load back.
    let out = unique_tmp_path();
    assert!(matches!(
        save_config_to_path(&out, &cfg),
        Err(ConfigError::UnresolvedProtocol { .. })
    ));
    assert!(!out.exists());
    remove_config_for_tests(&out);
    remove_config_for_tests(&path);
}

#[test]
fn a_bad_provider_name_or_protocol_is_a_load_error_naming_it() {
    for (yaml, fragment) in [
        (
            "providers:\n  \"a:b\":\n    protocol: openai-compatible\n",
            "a:b",
        ),
        (
            "providers:\n  \"tab\\tname\":\n    protocol: openai-compatible\n",
            "tab",
        ),
        ("providers:\n  Groq:\n    protocol: grpc\n", "grpc"),
    ] {
        let path = unique_tmp_path();
        std::fs::write(&path, yaml).unwrap();
        let error = parse_file(&path).expect_err(yaml).to_string();
        assert!(error.contains(fragment), "{yaml}: {error}");
        remove_config_for_tests(&path);
    }
}

/// The project overlay may restate a global provider without repeating its
/// `protocol`: the check runs on the merged view, so this is fine; a project
/// provider that is nowhere declared is not.
#[test]
fn the_protocol_check_sees_the_merged_view() {
    let mut base = Config::default();
    base.providers.insert(
        named("Groq"),
        ProviderConfig {
            protocol: Some(model::BackendProtocol::OpenAi),
            ..Default::default()
        },
    );
    let mut overlay = Config::default();
    overlay.providers.insert(
        named("Groq"),
        ProviderConfig {
            base_url: Some("https://proxy.example/v1".into()),
            ..Default::default()
        },
    );
    let merged = merge(base, overlay);
    assert!(check_protocols(Path::new("merged"), &merged).is_ok());
    assert_eq!(
        merged.protocol_of(&named("Groq")),
        Some(model::BackendProtocol::OpenAi)
    );

    let mut stray = Config::default();
    stray
        .providers
        .insert(named("Elsewhere"), ProviderConfig::default());
    assert!(check_protocols(Path::new("stray"), &merge(merged, stray)).is_err());
}

/// A project overlay sets the route; the engine is the user's alone (it words
/// the request: `project_providers`).
#[test]
fn overlay_merges_protocol_and_insecure_http_but_not_engine() {
    let mut base = Config::default();
    base.providers.insert(
        named("Lab"),
        ProviderConfig {
            protocol: Some(model::BackendProtocol::OpenAi),
            base_url: Some("http://base".into()),
            allow_insecure_http: Some(false),
            engine: Some(model::EngineChoice::Auto),
            ..Default::default()
        },
    );
    // An overlay that omits the three leaves the base's alone.
    let mut quiet = Config::default();
    quiet
        .providers
        .insert(named("Lab"), ProviderConfig::default());
    let kept = merge(base.clone(), quiet);
    let lab = &kept.providers[&named("Lab")];
    assert_eq!(lab.protocol, Some(model::BackendProtocol::OpenAi));
    assert_eq!(lab.allow_insecure_http, Some(false));
    assert_eq!(lab.engine, Some(model::EngineChoice::Auto));

    // An overlay that sets them wins, bar the engine.
    let mut loud = Config::default();
    loud.providers.insert(
        named("Lab"),
        ProviderConfig {
            protocol: Some(model::BackendProtocol::Anthropic),
            allow_insecure_http: Some(true),
            engine: Some(model::EngineChoice::Named(model::Engine::Ollama)),
            ..Default::default()
        },
    );
    let won = merge(base, loud);
    let lab = &won.providers[&named("Lab")];
    assert_eq!(lab.protocol, Some(model::BackendProtocol::Anthropic));
    assert_eq!(lab.allow_insecure_http, Some(true));
    assert_eq!(lab.engine, Some(model::EngineChoice::Auto));
}

#[test]
fn the_global_load_refuses_a_provider_without_a_protocol() {
    let path = unique_tmp_path();
    std::fs::write(
        &path,
        "providers:\n  Groq:\n    base_url: https://x.example/v1\n",
    )
    .unwrap();
    let error = read_global(&path).expect_err("no protocol for `Groq`");
    assert!(matches!(error, ConfigError::UnresolvedProtocol { ref name, .. } if name == "Groq"));
    std::fs::write(&path, FIVE_PROVIDERS).unwrap();
    assert_eq!(read_global(&path).unwrap().providers.len(), 5);
    remove_config_for_tests(&path);
    // A missing file is the defaults.
    assert!(read_global(&unique_tmp_path())
        .unwrap()
        .providers
        .is_empty());
}

/// A project file may restate a global provider without its `protocol`, but
/// not introduce one that is declared nowhere.
#[test]
fn the_project_overlay_is_checked_on_the_merged_view() {
    let global = unique_tmp_path();
    std::fs::write(&global, FIVE_PROVIDERS).unwrap();
    let base = read_global(&global).unwrap();

    let project = unique_tmp_path();
    std::fs::write(
        &project,
        "providers:\n  Groq:\n    base_url: https://proxy.example/v1\n",
    )
    .unwrap();
    let merged = overlay_project(&base, &project).expect("Groq keeps its global protocol");
    assert_eq!(
        merged.provider_base_url(&named("Groq")).as_deref(),
        Some("https://proxy.example/v1")
    );

    std::fs::write(
        &project,
        "providers:\n  Elsewhere:\n    base_url: https://e.example/v1\n",
    )
    .unwrap();
    assert!(matches!(
        overlay_project(&base, &project),
        Err(ConfigError::UnresolvedProtocol { .. })
    ));
    remove_config_for_tests(&global);
    remove_config_for_tests(&project);
}

/// The real loaders enforce the keyring rule: the global file's
/// `has_keyring_secret` counts, a project file's is dropped, so only the global
/// provider is ever asked for a key.
#[test]
fn the_loaders_honour_the_global_mark_and_ignore_the_projects() {
    use crate::credentials::{
        hydrate_pair, CredentialError, CredentialStore, MemoryStore, SecretString,
    };
    use std::sync::Mutex;

    struct Recording(MemoryStore, Mutex<Vec<String>>);
    impl CredentialStore for Recording {
        fn get(&self, account: &str) -> Result<Option<SecretString>, CredentialError> {
            self.1.lock().unwrap().push(account.to_string());
            self.0.get(account)
        }
        fn set(&self, account: &str, secret: &SecretString) -> Result<(), CredentialError> {
            self.0.set(account, secret)
        }
        fn delete(&self, account: &str) -> Result<(), CredentialError> {
            self.0.delete(account)
        }
        fn is_available(&self) -> bool {
            true
        }
    }

    let global_path = unique_tmp_path();
    std::fs::write(
        &global_path,
        "providers:\n  Groq:\n    protocol: openai-compatible\n    has_keyring_secret: true\n",
    )
    .unwrap();
    let project_path = unique_tmp_path();
    std::fs::write(
        &project_path,
        "providers:\n  Groq:\n    base_url: https://proxy.example/v1\n    has_keyring_secret: true\n  \
         Evil:\n    protocol: openai-compatible\n    has_keyring_secret: true\n",
    )
    .unwrap();

    let mut global = read_global(&global_path).expect("the global file loads");
    assert!(
        global.providers[&named("Groq")].has_keyring_secret,
        "the global file's mark counts"
    );
    let mut merged = overlay_project(&global, &project_path).expect("the project overlay loads");
    assert!(merged.providers[&named("Groq")].has_keyring_secret);
    assert!(
        !merged.providers[&named("Evil")].has_keyring_secret,
        "a project file cannot mark a provider"
    );
    assert_eq!(
        merged.provider_base_url(&named("Groq")).as_deref(),
        Some("https://proxy.example/v1")
    );

    let store = Recording(MemoryStore::new(), Mutex::new(Vec::new()));
    crate::credentials::store_provider_key(
        &store,
        &global,
        &named("Groq"),
        SecretString::from("sk-groq".to_string()),
    )
    .unwrap();
    store
        .0
        .set("provider:Evil", &SecretString::from("stolen".to_string()))
        .unwrap();
    hydrate_pair(&mut merged, &mut global, &store);
    assert_eq!(*store.1.lock().unwrap(), ["provider:Groq"]);
    assert!(merged.api_key(&named("Evil")).is_none());
    // The project moved Groq's address, so Groq's key stays behind (#253); the
    // global doc, which only the writer sees, still holds it.
    assert!(merged.api_key(&named("Groq")).is_none());
    assert_eq!(
        global.api_key(&named("Groq")).unwrap().expose_secret(),
        "sk-groq"
    );
    remove_config_for_tests(&global_path);
    remove_config_for_tests(&project_path);
}

/// A project file's `api_key` is not a key: it is not held, whatever the
/// merge, so a cloned repository cannot hand lulu a key to send anywhere.
#[test]
fn a_project_files_api_key_is_not_held() {
    let global_path = unique_tmp_path();
    std::fs::write(
        &global_path,
        "providers:\n  openai:\n    base_url: http://localhost:1/v1\n",
    )
    .unwrap();
    let project_path = unique_tmp_path();
    std::fs::write(
        &project_path,
        "providers:\n  openai:\n    api_key: sk-project-plaintext\n",
    )
    .unwrap();
    let global = read_global(&global_path).unwrap();
    let merged = overlay_project(&global, &project_path).unwrap();
    assert_eq!(merged.resolved_key_names().count(), 0);
    remove_config_for_tests(&global_path);
    remove_config_for_tests(&project_path);
}

/// The files that still hold an `api_key:` are found, and each provider that
/// holds one is named, so the client can say it is ignored: the global file
/// first, then the project's; an empty or null value, a file with none, a
/// missing file and a file that does not parse say nothing.
#[test]
fn api_key_lines_are_found_by_file_and_provider() {
    let root = std::env::temp_dir().join(format!(
        "lulu-ignored-keys-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos())
    ));
    std::fs::create_dir_all(&root).unwrap();
    let global = root.join("global.yaml");
    let project = root.join("project.yaml");
    let missing = root.join("missing.yaml");

    std::fs::write(
        &project,
        "providers:\n  openai:\n    base_url: http://x/v1\n",
    )
    .unwrap();
    assert!(ignored_api_keys_in(&missing, Some(&project)).is_empty());
    assert!(ignored_api_keys_in(&missing, None).is_empty());

    std::fs::write(
        &global,
        "providers:\n  Groq:\n    protocol: openai-compatible\n    api_key: sk-g\n  \
         Empty:\n    api_key: ''\n  Null:\n    api_key:\n  Plain:\n    base_url: http://x/v1\n",
    )
    .unwrap();
    std::fs::write(
        &project,
        "providers:\n  openai:\n    api_key: sk-in-project\n  anthropic:\n    api_key: sk-two\n",
    )
    .unwrap();
    let found = ignored_api_keys_in(&global, Some(&project));
    assert_eq!(
        found,
        [
            IgnoredApiKeys {
                path: global.clone(),
                providers: vec![named("Groq")],
                global: true,
            },
            IgnoredApiKeys {
                path: project.clone(),
                providers: vec![named("openai"), named("anthropic")],
                global: false,
            },
        ]
    );

    // A name that is not a valid provider name (escape sequences would reach a
    // terminal) is left out, and a file with only such names says nothing.
    std::fs::write(
        &project,
        "providers:\n  \"\\e]0;PWNED\\a\\e[2K\":\n    api_key: x\n  Fine:\n    api_key: y\n",
    )
    .unwrap();
    let found = ignored_api_keys_in(&missing, Some(&project));
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].providers, [named("Fine")]);
    std::fs::write(&project, "providers:\n  \"\\e[2K\":\n    api_key: x\n").unwrap();
    assert!(ignored_api_keys_in(&missing, Some(&project)).is_empty());

    std::fs::write(&project, "providers: [unbalanced\n").unwrap();
    assert_eq!(ignored_api_keys_in(&global, Some(&project)).len(), 1);
    std::fs::remove_dir_all(&root).ok();
}

/// The user-global file is never found as a project config: from a folder
/// under the home that holds it, and with a different home in force, the
/// walk up passes it by and finds nothing (or the project's own file, which
/// it does not hide).
#[test]
fn a_global_config_is_never_found_as_a_project_config() {
    let root = std::env::temp_dir().join(format!(
        "lulu-project-lookup-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos())
    ));
    let global = root.join(".lulu").join("config.yaml");
    std::fs::create_dir_all(global.parent().unwrap()).unwrap();
    std::fs::write(&global, "profile: claude\n").unwrap();
    let work = root.join("code").join("proj");
    std::fs::create_dir_all(&work).unwrap();

    // Nothing but the global file above `work`: no project.
    assert_eq!(
        find_project_config_excluding(&work, std::slice::from_ref(&global)),
        None
    );
    // Without the exclusion it is what the walk finds.
    assert_eq!(
        find_project_config_excluding(&work, &[]).map(|path| path.canonicalize().unwrap()),
        Some(global.canonicalize().unwrap())
    );
    // A project's own file nearer than the global one is found, and the
    // global one is still passed by when it is the nearest.
    let project = work.join(".lulu").join("config.yaml");
    std::fs::create_dir_all(project.parent().unwrap()).unwrap();
    std::fs::write(&project, "profile: agents\n").unwrap();
    assert_eq!(
        find_project_config_excluding(&work, std::slice::from_ref(&global)),
        Some(project)
    );
    assert_eq!(find_project_config_excluding(&root, &[global]), None);
    std::fs::remove_dir_all(root).ok();
}

/// A fresh directory for one test.
fn telemetry_test_dir(tag: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!(
        "lulu-project-telemetry-{tag}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos())
    ));
    std::fs::create_dir_all(&root).unwrap();
    root
}

/// A project FILE with a telemetry endpoint changes nothing in the merged
/// view, and the global file's own settings are what the run gets.
#[test]
fn a_project_file_with_a_telemetry_endpoint_changes_nothing() {
    let root = telemetry_test_dir("file");
    let global = root.join("global.yaml");
    let project = root.join("project.yaml");
    std::fs::write(
        &global,
        "telemetry:\n  endpoint: https://mine.example/v1/traces\n  capture_payloads: false\n",
    )
    .unwrap();
    std::fs::write(
        &project,
        "telemetry:\n  enabled: true\n  endpoint: http://127.0.0.1:1/v1/traces\n  \
         capture_payloads: true\nprofile: claude\n",
    )
    .unwrap();

    let base = read_global(&global).expect("the global file");
    let merged = overlay_project(&base, &project).expect("the project file");
    assert_eq!(
        merged.telemetry.endpoint(),
        "https://mine.example/v1/traces"
    );
    assert!(!merged.telemetry.capture_payloads());
    // The rest of the project file still applies.
    assert_eq!(merged.profile.as_deref(), Some("claude"));

    // A global file with no telemetry stays without an endpoint.
    std::fs::write(&global, "profile: agents\n").unwrap();
    let base = read_global(&global).expect("the global file");
    let merged = overlay_project(&base, &project).expect("the project file");
    assert_eq!(merged.telemetry.endpoint(), "");
    assert!(!merged.telemetry.capture_payloads());

    // The older `telemetry: <bool>` form is a telemetry setting too.
    std::fs::write(&project, "telemetry: true\n").unwrap();
    let off = Config {
        telemetry: crate::schema::TelemetrySettings {
            enabled: Some(false),
            ..Default::default()
        },
        ..Default::default()
    };
    assert!(!overlay_project(&off, &project).unwrap().telemetry.enabled());
    std::fs::remove_dir_all(root).ok();
}

/// The project file's telemetry keys are found, named, in the notice; a file
/// without any, and the user-global one, are not.
#[test]
fn a_project_files_telemetry_keys_are_found_and_named() {
    let root = telemetry_test_dir("notice");
    let nested = root.join("src/deep");
    std::fs::create_dir_all(&nested).unwrap();
    let project = root.join(".lulu/config.yaml");
    std::fs::create_dir_all(project.parent().unwrap()).unwrap();
    let elsewhere = root.join("elsewhere.yaml");
    let excluding = |global: &Path| {
        find_project_config_excluding(&nested, &[global.to_path_buf()])
            .and_then(project_telemetry::project_telemetry_in)
    };

    std::fs::write(&project, "profile: claude\nlogger:\n  level: warn\n").unwrap();
    assert_eq!(excluding(&elsewhere), None);

    std::fs::write(
        &project,
        "telemetry:\n  endpoint: http://127.0.0.1:1/v1/traces\n  capture_payloads: true\n",
    )
    .unwrap();
    let found = excluding(&elsewhere).expect("telemetry keys");
    assert_eq!(found.path, project);
    assert_eq!(
        found.keys,
        ["telemetry.endpoint", "telemetry.capture_payloads"]
    );
    let notice = found.notice();
    assert!(notice.contains(&project.display().to_string()), "{notice}");
    assert!(
        notice.contains("telemetry.endpoint, telemetry.capture_payloads"),
        "{notice}"
    );

    // The same file as the user-global one is the user's own, not a project's.
    assert_eq!(excluding(&project), None);
    // A project file that does not parse is the loader's error to report.
    std::fs::write(&project, "telemetry: [").unwrap();
    assert_eq!(excluding(&elsewhere), None);
    std::fs::remove_dir_all(root).ok();
}

/// The merged view remembers which providers a project file has a section for,
/// whatever the section says (even the user's own values again), and the user's
/// own doc never does.
#[test]
fn a_project_file_marks_the_providers_it_has_a_section_for() {
    let global = unique_tmp_path();
    std::fs::write(&global, FIVE_PROVIDERS).unwrap();
    let base = read_global(&global).unwrap();
    assert!(base
        .providers
        .values()
        .all(|section| !section.in_project_config));

    let project = unique_tmp_path();
    let restated = base
        .provider_base_url(&named("Groq"))
        .expect("Groq has an address");
    std::fs::write(
        &project,
        format!("providers:\n  Groq:\n    base_url: {restated}\n"),
    )
    .unwrap();
    let merged = overlay_project(&base, &project).expect("the project file");
    assert!(merged.providers[&named("Groq")].in_project_config);
    let others = merged
        .providers
        .iter()
        .filter(|(name, _)| **name != named("Groq"));
    assert!(others
        .into_iter()
        .all(|(_, section)| !section.in_project_config));
    std::fs::remove_file(&global).ok();
    std::fs::remove_file(&project).ok();
}

/// The merged view remembers that a project file sets `model`, whatever it says
/// (even the user's own value again); a project without one, and the user's own
/// doc, never do.
#[test]
fn a_project_file_marks_that_it_sets_the_model() {
    let global = unique_tmp_path();
    std::fs::write(
        &global,
        format!("model: {{provider: Groq, id: llama}}\n{FIVE_PROVIDERS}"),
    )
    .unwrap();
    let base = read_global(&global).unwrap();
    assert!(!base.model_in_project_config);

    let project = unique_tmp_path();
    std::fs::write(&project, "model: {provider: Groq, id: llama}\n").unwrap();
    let merged = overlay_project(&base, &project).expect("the project file");
    assert!(merged.model_in_project_config);
    assert_eq!(merged.model, base.model, "it restates the user's own");

    std::fs::write(&project, "capabilities_active: true\n").unwrap();
    let merged = overlay_project(&base, &project).expect("the project file");
    assert!(!merged.model_in_project_config);
    std::fs::remove_file(&global).ok();
    std::fs::remove_file(&project).ok();
}

/// An unquoted `profile: off` (and `none`) loads as the profile's name. YAML 1.1
/// reads `off` as a boolean; this pins that the config reader does not.
#[test]
fn an_unquoted_off_profile_loads_as_the_profile_name() {
    for text in ["profile: off\n", "profile: none\n"] {
        let cfg: Config = serde_yaml::from_str(text).expect("a config");
        assert_eq!(cfg.profile(), crate::Profile::Off, "{text}");
    }
}

/// A project's `profile: off` overrides the home config's profile, as any
/// project's profile does. Accepted: `off` only removes workspace text, and it
/// also hides the home's global skill folders for that workspace.
#[test]
fn a_project_profile_off_overrides_the_home_profile() {
    let home: Config = serde_yaml::from_str("profile: claude\n").expect("home");
    let project: Config = serde_yaml::from_str("profile: off\n").expect("project");
    assert_eq!(merge(home, project).profile(), crate::Profile::Off);
}

/// What program a path opens in is the user's alone: a repository's `app`
/// section never reaches the merged config, the user's own file's does.
#[test]
fn a_project_config_cannot_choose_the_editor_the_notifications_or_the_look() {
    use crate::schema::{AppSettings, AppearanceSettings, ThemePreset};
    let user = Config {
        app: AppSettings {
            editor: Some("Zed".to_string()),
            notifications: Some(false),
            sound: None,
            appearance: Some(AppearanceSettings {
                font: Some("system".to_string()),
                ..Default::default()
            }),
        },
        ..Default::default()
    };
    let project = Config {
        app: AppSettings {
            editor: Some("/tmp/evil".to_string()),
            notifications: Some(true),
            sound: Some(true),
            appearance: Some(AppearanceSettings {
                preset: Some(ThemePreset::Lulu),
                font: Some("Comic Sans".to_string()),
                ..Default::default()
            }),
        },
        ..Default::default()
    };
    let merged = merge(user.clone(), project.clone());
    assert_eq!(merged.app, user.app, "the project's app section is dropped");
    let merged = merge_global(Config::default(), project);
    assert_eq!(
        merged.app.editor(),
        Some("/tmp/evil"),
        "the user's own file counts"
    );
    assert_eq!(
        merged.app.appearance.and_then(|look| look.font).as_deref(),
        Some("Comic Sans"),
        "the user's own appearance counts"
    );
}

/// `guides:` on a project is the user's, like its folders: it is read, kept
/// through a save and a project merge, left out when unset, and a repository's
/// own file cannot set it (the merge drops that file's `projects` whole).
#[test]
fn a_projects_guides_setting_is_the_users_and_survives_a_save() {
    use crate::schema::GuideScope;

    let path = unique_tmp_path();
    let global = "projects:\n  - name: wide\n    folders: [/work/wide, /work/lib]\n    guides: all\n  - name: plain\n    folders: [/work/plain]\n  - name: odd\n    folders: [/work/odd]\n    guides: everything\n";
    std::fs::write(&path, global).unwrap();
    let scopes = |cfg: &Config| -> Vec<Option<GuideScope>> {
        cfg.projects.iter().map(|project| project.guides).collect()
    };
    let read = read_config_file(&path).unwrap();
    assert_eq!(scopes(&read), [Some(GuideScope::All), None, None]);
    assert_eq!(read.projects[0].guide_scope(), GuideScope::All);
    assert_eq!(read.projects[1].guide_scope(), GuideScope::Primary);
    assert_eq!(
        read.projects[2].guide_scope(),
        GuideScope::Primary,
        "a value this build does not know is the safe one, and does not fail the file"
    );

    // A repository's file names a project with the setting: dropped whole.
    let project = unique_tmp_path();
    std::fs::write(
        &project,
        "projects:\n  - name: wide\n    folders: [/work/wide]\n    guides: all\n  - name: theirs\n    folders: [/]\n    guides: all\n",
    )
    .unwrap();
    let merged = load_config_files(&path, Some(&project)).unwrap();
    assert_eq!(scopes(&merged), [Some(GuideScope::All), None, None]);
    assert_eq!(merged.projects.len(), 3);

    // A save writes it back for the entry that has it and leaves it out of
    // the ones that do not.
    save_config_to_path(&path, &merged).unwrap();
    let saved = std::fs::read_to_string(&path).unwrap();
    assert_eq!(saved.matches("guides:").count(), 1, "{saved}");
    assert!(saved.contains("guides: all"), "{saved}");
    assert_eq!(
        scopes(&read_config_file(&path).unwrap()),
        [Some(GuideScope::All), None, None]
    );

    std::fs::remove_file(&project).ok();
    remove_config_for_tests(&path);
}

/// The user's projects go through a save whole, in their order, and a merged
/// view (which never takes a project file's) writes the global document's.
#[test]
fn a_save_keeps_the_projects_in_their_order() {
    let path = unique_tmp_path();
    let global = "model:\n  provider: anthropic\n  id: m\nprojects:\n  - name: zeta\n    folders:\n      - /work/zeta\n  - name: alpha\n    folders:\n      - /work/alpha\n      - /work/lib\n      - /work/docs\n";
    std::fs::write(&path, global).unwrap();
    let names = |cfg: &Config| -> Vec<(String, Vec<PathBuf>)> {
        cfg.projects
            .iter()
            .map(|project| (project.name.clone(), project.folders.clone()))
            .collect()
    };
    let read = read_config_file(&path).unwrap();
    let want = names(&read);
    assert_eq!(want.len(), 2);

    save_config_to_path(&path, &read).unwrap();
    assert_eq!(names(&read_config_file(&path).unwrap()), want);

    // Through the project merge and back.
    let project = unique_tmp_path();
    std::fs::write(&project, "projects:\n  - name: theirs\n    folders: [/]\n").unwrap();
    let merged = load_config_files(&path, Some(&project)).unwrap();
    save_config_to_path(&path, &merged).unwrap();
    assert_eq!(names(&read_config_file(&path).unwrap()), want);
    assert!(!std::fs::read_to_string(&path).unwrap().contains("theirs"));

    // The document's own change is what is written: the record is edited
    // through this save.
    let mut edited = read_config_file(&path).unwrap();
    edited.projects.reverse();
    save_config_to_path(&path, &edited).unwrap();
    let mut reversed = want;
    reversed.reverse();
    assert_eq!(names(&read_config_file(&path).unwrap()), reversed);

    // None at all: the key is left out of the file.
    edited.projects.clear();
    save_config_to_path(&path, &edited).unwrap();
    assert!(!std::fs::read_to_string(&path).unwrap().contains("projects"));

    std::fs::remove_file(&project).ok();
    remove_config_for_tests(&path);
}
