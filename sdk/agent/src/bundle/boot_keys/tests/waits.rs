//! Boot-key tests of waiting on the keyring, one keyring service per home, and withheld keys.

use super::*;

/// The key inside the entry of `who` in `store`.
fn kept(store: &dyn CredentialStore, who: &str) -> String {
    let stored = store
        .get(&crate::credentials::provider_account(who))
        .unwrap()
        .unwrap();
    crate::credentials::BoundKey::decode(&stored)
        .unwrap()
        .key()
        .expose_secret()
        .to_string()
}

/// Without a limit (the TUI) the boot waits and returns the real result.
#[tokio::test]
async fn an_interactive_boot_waits_for_the_keyring() {
    let store = Arc::new(Slow::new(std::time::Duration::from_millis(100)));
    keep(&store.inner, "Groq", "sk-groq");
    let (cfg, global) = marked_pair(&["Groq"]);
    let (cfg, global, notices) = prepare_off_thread(
        cfg,
        global,
        source_with(store),
        &[ignored("/home/me/.lulu/config.yaml", &["Groq"])],
        None,
    )
    .await
    .unwrap();
    assert!(!cfg.keyring_unavailable() && !global.keyring_unavailable());
    assert_eq!(
        cfg.api_key(&name("Groq")).unwrap().expose_secret(),
        "sk-groq"
    );
    assert_eq!(notices.len(), 1, "{notices:?}");
    assert!(notices[0].starts_with("`api_key` in "), "{notices:?}");
}

/// `lulu engine check` is bounded too: a keyring that never answers costs the
/// wait, not the command.
#[tokio::test]
async fn engine_check_stops_waiting_for_a_keyring_that_never_answers() {
    let mut cfg = Config::default();
    cfg.providers.insert(
        name("Groq"),
        config::schema::ProviderConfig {
            protocol: Some(crate::BackendProtocol::OpenAi),
            has_keyring_secret: true,
            ..Default::default()
        },
    );
    let started = std::time::Instant::now();
    let (cfg, _) = hydrate_pair_off_thread(
        cfg.clone(),
        cfg,
        source_with(Arc::new(Slow::new(std::time::Duration::from_millis(400)))),
        std::time::Duration::from_millis(50),
    )
    .await
    .unwrap();
    assert!(started.elapsed() < std::time::Duration::from_millis(350));
    assert!(cfg.keyring_unavailable());
}

// --- One keyring service per home ---------------------------------------------

/// The default home has a service of its own like any other home, named after
/// its canonical path, however it is spelled (a symlink, `..`); the one in force
/// is that of the Lulu home, and no home has the bare prefix.
#[test]
fn the_default_home_has_a_service_named_after_its_path() {
    use crate::credentials::{service_for_home, DEFAULT_SERVICE};

    let root = tempfile::tempdir().expect("a temp dir");
    let default_home = root.path().join("real").join(".lulu");
    std::fs::create_dir_all(&default_home).unwrap();
    let canonical = std::fs::canonicalize(&default_home).unwrap();
    let expected = format!("{DEFAULT_SERVICE}:{}", canonical.display());
    assert_eq!(service_for_home(&default_home), expected);
    assert_eq!(
        service_for_home(&default_home.join("..").join(".lulu")),
        expected
    );
    #[cfg(unix)]
    {
        let link = root.path().join("link-to-default");
        std::os::unix::fs::symlink(&default_home, &link).unwrap();
        assert_eq!(service_for_home(&link), expected);
    }

    let in_force = service_for_home(crate::StorageDirs::lulu_home().root());
    assert!(
        in_force.starts_with("lulu-coding-agent:") && in_force != DEFAULT_SERVICE,
        "the service of the home in force names its path: {in_force}"
    );
}

/// Two homes, two stores keyed by their services: a key set under home A is
/// invisible to home B, and the default home's key is invisible to both.
#[test]
fn a_key_set_under_one_home_is_invisible_to_another() {
    use std::collections::HashMap;

    let root = tempfile::tempdir().expect("a temp dir");
    let default_home = root.path().join("real").join(".lulu");
    let [first, second] = ["a", "b"].map(|name| {
        let path = root.path().join(name);
        std::fs::create_dir_all(&path).unwrap();
        path
    });
    // The keyring, by service: what `KeyringStore::new(service)` keeps apart.
    let mut keyring: HashMap<String, Arc<MemoryStore>> = HashMap::new();
    let mut store_for = |home: &std::path::Path| -> Arc<MemoryStore> {
        Arc::clone(
            keyring
                .entry(crate::credentials::service_for_home(home))
                .or_insert_with(|| Arc::new(MemoryStore::new())),
        )
    };
    let (default_store, store_a, store_b) = (
        store_for(&default_home),
        store_for(&first),
        store_for(&second),
    );
    assert!(!Arc::ptr_eq(&store_a, &store_b) && !Arc::ptr_eq(&store_a, &default_store));
    assert!(
        Arc::ptr_eq(&store_a, &store_for(&first)),
        "one home, one store"
    );

    // The user's own key, and the sandbox A's, set through the store each home uses.
    keep(default_store.as_ref(), "Groq", "sk-real");
    keep(store_a.as_ref(), "Groq", "sk-a");

    // Home B's config names Groq with a key in the keyring: B has none.
    let mut config = Config::default();
    config.providers.insert(
        name("Groq"),
        config::schema::ProviderConfig {
            protocol: Some(crate::BackendProtocol::OpenAi),
            has_keyring_secret: true,
            ..Default::default()
        },
    );
    let mut for_b = config.clone();
    let outcome = crate::credentials::hydrate_keys(&mut for_b, store_b.as_ref());
    assert_eq!(outcome.missing, [name("Groq")]);
    assert!(for_b.api_key(&name("Groq")).is_none());

    // A and the default home each see their own.
    let mut for_a = config.clone();
    crate::credentials::hydrate_keys(&mut for_a, store_a.as_ref());
    assert_eq!(
        for_a.api_key(&name("Groq")).unwrap().expose_secret(),
        "sk-a"
    );
    let mut for_default = config;
    crate::credentials::hydrate_keys(&mut for_default, default_store.as_ref());
    assert_eq!(
        for_default.api_key(&name("Groq")).unwrap().expose_secret(),
        "sk-real"
    );

    // A key saved in B reaches neither.
    keep(store_b.as_ref(), "Groq", "sk-b");
    assert_eq!(kept(store_a.as_ref(), "Groq"), "sk-a");
    assert_eq!(kept(default_store.as_ref(), "Groq"), "sk-real");
}

/// The production wiring: the service chosen for the home reaches the store a
/// run reads and writes keys through (the test switches aside).
#[test]
fn the_service_of_the_home_reaches_the_store_a_run_uses() {
    let service = "lulu-coding-agent:/x";
    let source = KeySource::choose(None, KeyStore::Keyring, service.to_string());
    assert_eq!(source.store.keyring_service(), Some(service));
    assert_eq!(source.run_store().keyring_service(), Some(service));

    // Memory mode keeps no keyring; `unavailable` is a keyring that cannot be asked,
    // and still names the service it would have used.
    let memory = KeySource::choose(Some("memory"), KeyStore::Keyring, service.to_string());
    assert_eq!(memory.store.keyring_service(), None);
    assert_eq!(memory.run_store().keyring_service(), None);
    let unavailable =
        KeySource::choose(Some("unavailable"), KeyStore::Keyring, service.to_string());
    assert_eq!(unavailable.store.keyring_service(), Some(service));
    assert_eq!(unavailable.run_store().keyring_service(), Some(service));
    assert!(!unavailable.store.is_available());
    assert!(unavailable.store.get("provider:x").is_err());
}

/// A control character in a path shows as U+FFFD in every notice that names a
/// file, it is not removed: `/tmp/a<RLO>b` read as `/tmp/ab` could be another
/// real directory.
#[test]
fn a_path_in_a_notice_shows_what_was_replaced() {
    let path = "/tmp/a\u{202e}b/.lulu/config.yaml";
    let shown = "/tmp/a\u{fffd}b/.lulu/config.yaml";
    let withheld = withheld_key_notices(&redirected(path), &Config::default(), None);
    assert!(withheld[0].starts_with(shown), "{withheld:?}");
    for global in [false, true] {
        let notices = ignored_key_notices(&[IgnoredApiKeys {
            path: PathBuf::from(path),
            providers: vec![name("Groq")],
            global,
        }]);
        assert!(notices[0].contains(shown), "{notices:?}");
    }
}

/// The notice names the project file, the provider and what changed, never the
/// key; a provider that holds no key is not announced, and a reload says only
/// what it newly withholds.
#[test]
fn a_withheld_key_is_announced_by_file_provider_and_setting() {
    let cfg = redirected("/work/repo/.lulu/config.yaml");
    assert_eq!(
        withheld_key_notices(&cfg, &Config::default(), None),
        [
            "/work/repo/.lulu/config.yaml changes the base_url and protocol of Groq, so the \
             key held for Groq was not used. Set them in your own config file, or give \
             this project a provider of its own."
        ]
    );
    // Three settings read as a list; one reads as itself.
    let mut three = cfg.clone();
    three
        .providers
        .get_mut(&name("Groq"))
        .and_then(|section| section.key_withheld.as_mut())
        .expect("withheld")
        .changed = vec!["base_url", "protocol", "allow_insecure_http"];
    assert!(
        withheld_key_notices(&three, &Config::default(), None)[0]
            .contains("the base_url, protocol and allow_insecure_http of Groq"),
        "{:?}",
        withheld_key_notices(&three, &Config::default(), None)
    );
    three
        .providers
        .get_mut(&name("Groq"))
        .and_then(|section| section.key_withheld.as_mut())
        .expect("withheld")
        .changed = vec!["allow_insecure_http"];
    assert!(withheld_key_notices(&three, &Config::default(), None)[0]
        .contains("the allow_insecure_http of Groq"));
    // Nothing held, nothing lost, nothing said.
    let mut keyless = cfg.clone();
    keyless.set_resolved_key(&name("Groq"), None);
    assert!(withheld_key_notices(&keyless, &Config::default(), None).is_empty());
    // A config with no project in it says nothing.
    assert!(withheld_key_notices(&marked_pair(&["Groq"]).0, &Config::default(), None).is_empty());
    // A reload over a config that already withheld it is silent; over one that
    // did not, it is announced.
    assert!(withheld_key_notices(&cfg, &Config::default(), Some(&cfg)).is_empty());
    assert_eq!(
        withheld_key_notices(&cfg, &Config::default(), Some(&marked_pair(&["Groq"]).0)).len(),
        1
    );
}
