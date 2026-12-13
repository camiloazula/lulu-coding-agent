#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

use secrecy::ExposeSecret;

use super::*;
use crate::loader::{parse_file_for_tests, save_config_to_path};
use crate::schema::ProviderConfig;

mod addresses;
mod reads;

fn name(value: &str) -> ProviderName {
    ProviderName::new(value).unwrap()
}

fn key(value: &str) -> SecretString {
    SecretString::from(value.to_string())
}

/// Keep `value` in `store` as `who`'s key, entered for the address `cfg` has for
/// it now.
fn seed(store: &dyn CredentialStore, cfg: &Config, who: &str, value: &str) {
    store_provider_key(store, cfg, &name(who), key(value)).unwrap();
}

fn provider(protocol: Option<model::BackendProtocol>, marked: bool) -> ProviderConfig {
    ProviderConfig {
        protocol,
        has_keyring_secret: marked,
        ..ProviderConfig::default()
    }
}

fn selecting(provider_name: &str, base_url: Option<&str>) -> Config {
    let mut cfg = Config {
        model: Some(format!("{provider_name}:m").parse().unwrap()),
        ..Config::default()
    };
    let mut section = provider(Some(model::BackendProtocol::OpenAi), false);
    section.base_url = base_url.map(str::to_string);
    cfg.providers.insert(name(provider_name), section);
    cfg
}

// --- A key is used only where it was entered (#281) -------------------------

fn at(base_url: Option<&str>, marked: bool) -> Config {
    let mut cfg = Config::default();
    cfg.providers.insert(
        name("Groq"),
        ProviderConfig {
            base_url: base_url.map(str::to_string),
            ..provider(Some(model::BackendProtocol::OpenAi), marked)
        },
    );
    cfg
}
