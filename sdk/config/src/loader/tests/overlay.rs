//! The project overlay over the global file, field by field, and what a save keeps.

use super::*;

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
    let settings = merged.model_settings(&"openai:a".parse().unwrap());
    assert_eq!(settings.top_p, Some(0.9), "overlay field applied");
    assert_eq!(
        settings.temperature,
        Some(0.5),
        "base temperature preserved"
    );
    assert_eq!(settings.max_tokens, Some(100), "base max_tokens preserved");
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
        if let Some(earlier_len) = prev_len {
            assert_eq!(earlier_len, len, "global config grew across saves");
        }
        prev_len = Some(len);
    }
    remove_config_for_tests(&path);
}
