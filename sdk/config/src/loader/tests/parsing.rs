//! Parsing a config file, and the saves that refuse to drop a model or providers.

use super::*;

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
