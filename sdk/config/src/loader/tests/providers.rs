//! Named providers: their round trip, protocols, the global mark and API key lines.

use super::*;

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
            .map_or(0, |since_epoch| since_epoch.as_nanos())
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
