//! Tests of the keys at boot, one file per topic, and the fixtures they share.
#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::credentials::{
    CredentialError, CredentialStore, ExposeSecret, MemoryStore, SecretString,
};
use crate::ProviderName;
use config::{IgnoredApiKeys, SavedKeyStore, SavedKeyStoreProblem};

use super::*;

mod entered;
mod fetch;
mod notices;
mod stores;
mod waits;

fn secret(value: &str) -> SecretString {
    SecretString::from(value.to_string())
}

/// Keep `value` in `store` as `who`'s key, entered for the address `marked_pair`
/// gives it.
fn keep(store: &dyn CredentialStore, who: &str, value: &str) {
    let (cfg, _) = marked_pair(&[who]);
    crate::credentials::store_provider_key(store, &cfg, &name(who), secret(value)).unwrap();
}

fn source(store: Arc<dyn CredentialStore>) -> KeySource {
    KeySource {
        store,
        writable: true,
        warnings: Vec::new(),
        selected: None,
        in_force: KeysInForce::Keyring,
    }
}

fn name(value: &str) -> ProviderName {
    ProviderName::new(value).unwrap()
}

/// A global config that marks each of `providers` as having a keyring entry,
/// and the merged runtime config beside it.
fn marked_pair(providers: &[&str]) -> (Config, Config) {
    let mut global = Config::default();
    for provider in providers {
        global.providers.insert(
            name(provider),
            config::schema::ProviderConfig {
                protocol: Some(crate::BackendProtocol::OpenAi),
                has_keyring_secret: true,
                ..Default::default()
            },
        );
    }
    (global.clone(), global)
}

/// A project file's ignored `api_key:` line.
fn ignored(path: &str, providers: &[&str]) -> IgnoredApiKeys {
    IgnoredApiKeys {
        path: PathBuf::from(path),
        providers: providers.iter().map(|provider| name(provider)).collect(),
        global: false,
    }
}

/// The service the tests' sources name.
const SERVICE: &str = "lulu-coding-agent:/test-home";

/// A source for `variable` over the saved `store`.
fn chosen(variable: Option<&str>, store: KeyStore) -> KeySource {
    KeySource::choose(variable, store, SERVICE.to_string())
}

/// A store that takes `delay` to answer anything, as a Keychain waiting on a
/// prompt nobody sees.
struct Slow {
    delay: std::time::Duration,
    inner: MemoryStore,
}

impl Slow {
    fn new(delay: std::time::Duration) -> Self {
        Self {
            delay,
            inner: MemoryStore::new(),
        }
    }
}

impl CredentialStore for Slow {
    fn get(&self, account: &str) -> Result<Option<SecretString>, CredentialError> {
        std::thread::sleep(self.delay);
        self.inner.get(account)
    }

    fn set(&self, account: &str, secret: &SecretString) -> Result<(), CredentialError> {
        std::thread::sleep(self.delay);
        self.inner.set(account, secret)
    }

    fn delete(&self, account: &str) -> Result<(), CredentialError> {
        self.inner.delete(account)
    }

    fn is_available(&self) -> bool {
        std::thread::sleep(self.delay);
        true
    }

    fn keyring_service(&self) -> Option<&str> {
        Some("slow-service")
    }
}

fn source_with(store: Arc<dyn CredentialStore>) -> KeySource {
    source(store)
}

/// A merged config in which a project file moved `Groq`'s address (`file`) and
/// the process holds a key for `Groq`.
fn redirected(file: &str) -> Config {
    let (mut cfg, _) = marked_pair(&["Groq"]);
    cfg.providers
        .get_mut(&name("Groq"))
        .expect("the provider")
        .key_withheld = Some(config::schema::WithheldKey {
        file: PathBuf::from(file),
        changed: vec!["base_url", "protocol"],
        had_key: false,
    });
    cfg.set_resolved_key(&name("Groq"), Some(secret("sk-groq")));
    cfg
}

// --- A key is used only where it was entered (#281) -------------------------

/// `marked_pair`'s provider moved to another address in the file than the one
/// the key was entered for.
fn re_pointed(store: &dyn CredentialStore) -> (Config, Config) {
    keep(store, "Groq", "sk-groq-CANARY");
    let (mut cfg, mut global) = marked_pair(&["Groq"]);
    for config in [&mut cfg, &mut global] {
        config.providers.get_mut(&name("Groq")).unwrap().base_url =
            Some("https://elsewhere.example/v1".to_string());
    }
    (cfg, global)
}
