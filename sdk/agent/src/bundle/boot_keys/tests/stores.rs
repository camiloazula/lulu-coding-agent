//! Boot-key tests of the env, memory and unavailable stores, stamps, and a headless boot's wait.

use super::*;

/// Where the environment is the store because of the setting, nothing reaches
/// the OS keyring: no read, no write, no listing, and the answer says why. (A
/// real keyring store names its service; this one names none.)
#[test]
fn the_env_store_never_touches_the_os_keyring() {
    let source = chosen(None, KeyStore::Env);
    assert_eq!(source.store.keyring_service(), None);
    assert!(!source.store.is_available());
    for store in [Arc::clone(&source.store), source.run_store()] {
        let reasons = [
            store.get("provider:Groq").map(|_| ()),
            store.set("provider:Groq", &secret("sk")),
            store.delete("provider:Groq"),
            store.accounts().map(|_| ()),
        ];
        for result in reasons {
            let Err(CredentialError::Off(reason)) = result else {
                panic!("{result:?}");
            };
            assert!(reason.contains("key_store: env"), "{reason}");
            assert!(!reason.contains("no OS keyring"), "{reason}");
        }
    }
    // The same through a boot: a marked key cannot be fetched, the flags say the
    // keyring is off by choice, and nothing was asked of a keyring.
    let (mut cfg, mut global) = marked_pair(&["Groq"]);
    prepare(&mut cfg, &mut global, &source);
    for config in [&cfg, &global] {
        assert!(config.keyring_unavailable());
        assert_eq!(
            config.keys_in_force(),
            Some(KeysInForce::Env { by_variable: false })
        );
        assert_eq!(config.keyring_off_words(), Some("key_store: env"));
        assert!(config.api_key(&name("Groq")).is_none());
    }
    // The variable's `unavailable` says the same about itself.
    let source = chosen(Some("unavailable"), KeyStore::Keyring);
    let Err(CredentialError::Unavailable(reason)) = source.store.get("provider:Groq") else {
        panic!("unavailable answers unavailable");
    };
    assert!(reason.contains("LULU_KEYRING=unavailable"), "{reason}");
}

/// A typo is reported and the saved setting applies, so a misspelt switch is
/// never silent and never undoes the user's own choice.
#[test]
fn an_unrecognised_keyring_variable_is_reported() {
    for ok in [
        Some("memory"),
        Some("keyring"),
        Some("unavailable"),
        None,
        Some(""),
    ] {
        assert!(chosen(ok, KeyStore::Keyring).warnings.is_empty(), "{ok:?}");
    }
    let typo = chosen(Some("mem"), KeyStore::Keyring);
    assert!(typo.writable, "an unknown value falls back to the setting");
    let warning = &typo.warnings()[0];
    assert!(warning.contains("LULU_KEYRING=mem "), "{warning}");
    assert!(
        warning.contains("`keyring`, `memory` or `unavailable`"),
        "{warning}"
    );
}

/// In memory mode a key typed in the Model tab is refused (the file would mark
/// it as kept in a keyring that this process never wrote to).
#[test]
fn the_memory_mode_refuses_a_key_typed_at_run_time() {
    let memory = chosen(Some("memory"), KeyStore::Keyring);
    let error = memory
        .run_store()
        .set("provider:Groq", &secret("sk-typed"))
        .unwrap_err();
    assert!(matches!(error, CredentialError::Off(_)), "{error}");
    assert!(error.is_unavailable());
}

/// `unavailable` behaves as a machine with no keyring: nothing is stored, a
/// marked key cannot be fetched, and the flag the frontends read is set.
#[test]
fn the_unavailable_setting_is_a_machine_with_no_keyring() {
    let source = chosen(Some("unavailable"), KeyStore::Keyring);
    assert!(source.warnings.is_empty());
    assert!(!source.store.is_available());
    assert!(matches!(
        source.run_store().set("provider:Groq", &secret("sk")),
        Err(CredentialError::Unavailable(_))
    ));
    let (mut cfg, mut global) = marked_pair(&["Groq"]);
    prepare(&mut cfg, &mut global, &source);
    assert!(cfg.keyring_unavailable() && global.keyring_unavailable());
    assert!(cfg.api_key(&name("Groq")).is_none());
}

/// `prepare` says on both configs where keys are kept, and marks the keyring
/// unavailable exactly where it is left alone.
#[test]
fn prepare_stamps_what_is_in_force_on_both_configs() {
    for (variable, saved, in_force, off) in [
        (None, KeyStore::Keyring, KeysInForce::Keyring, false),
        (
            None,
            KeyStore::Env,
            KeysInForce::Env { by_variable: false },
            true,
        ),
        (
            Some("unavailable"),
            KeyStore::Keyring,
            KeysInForce::Env { by_variable: true },
            true,
        ),
        // Keys in memory: nothing says the keyring is missing.
        (
            Some("memory"),
            KeyStore::Keyring,
            KeysInForce::Memory,
            false,
        ),
    ] {
        let mut source = chosen(variable, saved);
        // The real keyring is never asked in a test: a store in memory stands in
        // where the source would have used it.
        if in_force == KeysInForce::Keyring {
            source.store = Arc::new(MemoryStore::new());
        }
        let (mut cfg, mut global) = marked_pair(&["Groq"]);
        prepare(&mut cfg, &mut global, &source);
        for config in [&cfg, &global] {
            assert_eq!(config.keys_in_force(), Some(in_force), "{variable:?}");
            assert_eq!(config.keyring_unavailable(), off, "{variable:?}");
        }
    }
}

/// Both bounded boots, on a keyring that never answers, stamp the configs they
/// give back as they do a boot that finished.
#[tokio::test]
async fn the_timeout_paths_stamp_what_is_in_force() {
    let mut slow = source_with(Arc::new(Slow::new(std::time::Duration::from_millis(250))));
    slow.in_force = KeysInForce::Keyring;
    let (cfg, global) = marked_pair(&["Groq"]);
    let (cfg, global, _) = prepare_off_thread(
        cfg,
        global,
        slow,
        &[],
        Some(std::time::Duration::from_millis(30)),
    )
    .await
    .unwrap();
    for config in [&cfg, &global] {
        assert_eq!(config.keys_in_force(), Some(KeysInForce::Keyring));
        assert!(config.keyring_unavailable());
        // The keyring was asked and did not answer: that is no choice.
        assert!(!config.keyring_off_by_choice());
    }
    let slow = source_with(Arc::new(Slow::new(std::time::Duration::from_millis(250))));
    let (cfg, global) = marked_pair(&["Groq"]);
    let (cfg, global) =
        hydrate_pair_off_thread(cfg, global, slow, std::time::Duration::from_millis(30))
            .await
            .unwrap();
    for config in [&cfg, &global] {
        assert_eq!(config.keys_in_force(), Some(KeysInForce::Keyring));
        assert!(config.keyring_unavailable());
    }
}

/// A headless run stops waiting for a keyring that does not answer: it goes on
/// with the configs as loaded and says so, still announcing an ignored
/// `api_key:` line and how the key source was chosen.
#[tokio::test]
async fn a_headless_boot_stops_waiting_for_a_keyring_that_never_answers() {
    let (cfg, global) = marked_pair(&["Groq"]);
    let started = std::time::Instant::now();
    let mut slow = source_with(Arc::new(Slow::new(std::time::Duration::from_millis(250))));
    slow.warnings = vec!["a warning".to_string()];
    let (cfg, global, notices) = prepare_off_thread(
        cfg,
        global,
        slow,
        &[ignored("/work/.lulu/config.yaml", &["Groq"])],
        Some(std::time::Duration::from_millis(50)),
    )
    .await
    .unwrap();
    assert!(started.elapsed() < std::time::Duration::from_millis(500));
    assert!(cfg.keyring_unavailable() && global.keyring_unavailable());
    // The fallback configs still say which service the keys belong to.
    assert_eq!(
        cfg.held_keys.keyring_service.as_deref(),
        Some("slow-service")
    );
    assert_eq!(
        global.held_keys.keyring_service.as_deref(),
        Some("slow-service")
    );
    assert_eq!(notices.len(), 3, "{notices:?}");
    assert_eq!(notices[0], "a warning");
    assert!(
        notices[1].contains("/work/.lulu/config.yaml"),
        "{notices:?}"
    );
    assert!(notices[2].contains("did not answer"), "{notices:?}");
}
