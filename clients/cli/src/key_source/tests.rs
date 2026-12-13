//! Where provider keys are kept: the saved setting, the variable, and a misspelt store.

use agent::config::{saved_key_store, KeyStore, KeysInForce};

use super::*;

fn saved(store: KeyStore) -> SavedKeyStore {
    let mut cfg = agent::Config::default();
    cfg.set_key_store(store);
    saved_in(&serde_yaml::to_string(&cfg).unwrap())
}

/// What the file `text` saves, read the way boot reads it. Each call has a
/// folder of its own: the tests run at once and must not read each other's.
fn saved_in(text: &str) -> SavedKeyStore {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.yaml");
    std::fs::write(&path, text).unwrap();
    saved_key_store(&path)
}

/// The saved setting is what runs when the variable says nothing: the
/// environment, with no keyring service and an answer of unavailable.
#[test]
fn the_saved_env_setting_leaves_the_os_keyring_alone() {
    let source = from_variable(None, &saved(KeyStore::Env));
    assert_eq!(source.in_force(), KeysInForce::Env { by_variable: false });
    assert!(source.store.keyring_service().is_none());
    assert!(!source.store.is_available());
    assert!(source.store.get("provider:Groq").is_err());
    assert!(source.warnings().is_empty());
}

#[test]
fn the_default_and_a_saved_keyring_use_the_home_service() {
    for saved in [saved_in(""), saved(KeyStore::Keyring)] {
        let source = from_variable(None, &saved);
        assert_eq!(source.in_force(), KeysInForce::Keyring);
        let service = source
            .store
            .keyring_service()
            .expect("the keyring's service");
        assert!(service.starts_with("lulu-coding-agent:"), "{service}");
    }
}

/// `LULU_KEYRING` wins over the saved setting, both ways.
#[test]
fn the_variable_wins_over_the_saved_setting() {
    let env = saved(KeyStore::Env);
    assert_eq!(
        from_variable(Some("memory"), &env).in_force(),
        KeysInForce::Memory
    );
    assert_eq!(
        from_variable(Some("Keyring"), &env).in_force(),
        KeysInForce::Keyring
    );
    assert_eq!(
        from_variable(Some("UNAVAILABLE"), &saved_in("")).in_force(),
        KeysInForce::Env { by_variable: true }
    );
    // A word it does not know is reported, and the setting applies.
    let typo = from_variable(Some("mem"), &env);
    assert_eq!(typo.in_force(), KeysInForce::Env { by_variable: false });
    assert_eq!(typo.warnings().len(), 1);
}

/// A config file that does not load as a whole (a provider with no
/// protocol) still says `env`, and that is what runs; one that is not
/// readable YAML fails closed to the environment, with a notice.
#[test]
fn a_config_that_does_not_load_still_keeps_the_choice() {
    let broken = "key_store: env\nproviders:\n  Mine:\n    base_url: http://localhost:1/v1\n";
    let source = from_variable(None, &saved_in(broken));
    assert_eq!(source.in_force(), KeysInForce::Env { by_variable: false });
    assert!(source.store.keyring_service().is_none());
    assert!(source.warnings().is_empty());

    let unreadable = from_variable(None, &saved_in("key_store: [env\n"));
    assert_eq!(
        unreadable.in_force(),
        KeysInForce::Env { by_variable: false }
    );
    assert!(unreadable.store.keyring_service().is_none());
    let [notice] = unreadable.warnings() else {
        panic!("{:?}", unreadable.warnings());
    };
    assert!(notice.contains("cannot be read as YAML"), "{notice}");
    assert!(notice.contains("key_store: env"), "{notice}");
}

/// A misspelt value is reported, never silently the keyring.
#[test]
fn a_misspelt_key_store_is_reported() {
    let source = from_variable(None, &saved_in("key_store: envv\n"));
    assert_eq!(source.in_force(), KeysInForce::Keyring);
    let [notice] = source.warnings() else {
        panic!("{:?}", source.warnings());
    };
    assert!(
        notice.contains("key_store: envv is not recognised")
            && notice.contains("`keyring` or `env`"),
        "{notice}"
    );
}
