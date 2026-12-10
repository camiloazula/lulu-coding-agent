//! Where this process keeps provider keys: the OS keyring or the environment
//! (the user's own config's `key_store`), unless `LULU_KEYRING` says otherwise
//! for this run, under the service of the Lulu home in force. The SDK takes all
//! three as arguments (`KeySource::choose_saved`); choosing them is the
//! terminal client's.
//!
//! The saved setting is read from the file's YAML alone
//! ([`agent::config::saved_global_key_store`]), never from the loaded `Config`:
//! a file that does not load as a whole (a provider with no protocol) loads as
//! the defaults, which say `keyring`, and a person who chose `env` must not be
//! put back on the OS keyring because of it.

use agent::boot_keys::{KeySource, KEYRING_ENV};
use agent::config::SavedKeyStore;

/// The saved `key_store` of the user's own config file (a project's is never
/// read), unless [`KEYRING_ENV`] says `keyring`, `memory` or `unavailable`.
/// Under the service of the Lulu home in force: every home, the default one
/// included, has `lulu-coding-agent:<canonical path of the home>`, so a sandbox
/// (`--home`, `LULU_HOME`, or only another `HOME`) neither reads nor overwrites
/// the user's keys.
pub(crate) fn from_env() -> KeySource {
    from_variable(
        std::env::var(KEYRING_ENV).ok().as_deref(),
        &agent::config::saved_global_key_store(),
    )
}

/// [`from_env`] with the variable's value and the saved setting given: what the
/// tests drive, since the environment is the process's and shared by every test
/// in it.
fn from_variable(variable: Option<&str>, saved: &SavedKeyStore) -> KeySource {
    KeySource::choose_saved(
        variable,
        saved,
        agent::credentials::service_for_home(agent::StorageDirs::lulu_home().root()),
    )
}

#[cfg(test)]
mod tests {
    use agent::config::{saved_key_store, KeyStore, KeysInForce};

    use super::*;

    fn saved(store: KeyStore) -> SavedKeyStore {
        let mut cfg = agent::Config::default();
        cfg.set_key_store(store);
        saved_in(&serde_yaml::to_string(&cfg).unwrap())
    }

    /// What the file `text` saves, read the way boot reads it.
    fn saved_in(text: &str) -> SavedKeyStore {
        let path = std::env::temp_dir().join(format!(
            "lulu-key-source-{}-{}.yaml",
            std::process::id(),
            text.len()
        ));
        std::fs::write(&path, text).unwrap();
        let read = saved_key_store(&path);
        std::fs::remove_file(&path).ok();
        read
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
}
