use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

use secrecy::ExposeSecret;

use super::*;
use crate::loader::{parse_file_for_tests, save_config_to_path};
use crate::schema::ProviderConfig;

fn name(value: &str) -> ProviderName {
    ProviderName::new(value).unwrap()
}

fn key(value: &str) -> SecretString {
    SecretString::from(value.to_string())
}

/// A store that counts how often it is asked, and can be told to fail.
struct CountingStore {
    inner: MemoryStore,
    asked: Mutex<Vec<String>>,
    sets: AtomicUsize,
    failure: Mutex<Option<CredentialError>>,
}

impl CountingStore {
    fn new() -> Self {
        Self {
            inner: MemoryStore::new(),
            asked: Mutex::new(Vec::new()),
            sets: AtomicUsize::new(0),
            failure: Mutex::new(None),
        }
    }

    fn failing(error: CredentialError) -> Self {
        let store = Self::new();
        *store.failure.lock().unwrap() = Some(error);
        store
    }

    fn asked(&self) -> Vec<String> {
        self.asked.lock().unwrap().clone()
    }

    fn fail(&self) -> Result<(), CredentialError> {
        match &*self.failure.lock().unwrap() {
            Some(error) => Err(error.clone()),
            None => Ok(()),
        }
    }
}

impl CredentialStore for CountingStore {
    fn get(&self, account: &str) -> Result<Option<SecretString>, CredentialError> {
        self.asked.lock().unwrap().push(account.to_string());
        self.fail()?;
        self.inner.get(account)
    }

    fn set(&self, account: &str, secret: &SecretString) -> Result<(), CredentialError> {
        self.sets.fetch_add(1, Ordering::SeqCst);
        self.fail()?;
        self.inner.set(account, secret)
    }

    fn delete(&self, account: &str) -> Result<(), CredentialError> {
        self.fail()?;
        self.inner.delete(account)
    }

    fn is_available(&self) -> bool {
        self.failure.lock().unwrap().is_none()
    }
}

fn provider(protocol: Option<model::BackendProtocol>, marked: bool) -> ProviderConfig {
    ProviderConfig {
        protocol,
        has_keyring_secret: marked,
        ..ProviderConfig::default()
    }
}

/// Providers without the mark never touch the store (a local engine must not
/// meet a Keychain prompt or wait offline); marked ones get their key.
#[test]
fn only_marked_providers_are_asked_and_they_get_their_key() {
    let store = CountingStore::new();
    store
        .inner
        .set(&provider_account("Groq"), &key("sk-groq"))
        .unwrap();
    store
        .inner
        .set(&provider_account("Local Ollama"), &key("never-asked-for"))
        .unwrap();
    let mut cfg = Config::default();
    let openai = Some(model::BackendProtocol::OpenAi);
    cfg.providers.insert(name("Groq"), provider(openai, true));
    cfg.providers
        .insert(name("Local Ollama"), provider(openai, false));
    cfg.providers
        .insert(ProviderName::openai(), provider(None, false));

    let outcome = hydrate_keys(&mut cfg, &store);
    assert!(outcome.is_complete(), "{outcome:?}");
    assert_eq!(store.asked(), ["provider:Groq"], "nobody else was asked");
    assert_eq!(
        cfg.api_key(&name("Groq")).unwrap().expose_secret(),
        "sk-groq"
    );
    assert!(cfg.api_key(&name("Local Ollama")).is_none());
}

/// A key a config already holds wins over the keyring and is not asked for:
/// a host's explicit key, one set this session. Precedence is the held key,
/// then the keyring, then the environment.
#[test]
fn a_held_key_wins_over_the_keyring_and_is_not_asked_for() {
    let store = CountingStore::new();
    store
        .inner
        .set(&provider_account("openai"), &key("from-the-keyring"))
        .unwrap();
    let mut cfg = Config::default();
    cfg.providers
        .insert(ProviderName::openai(), provider(None, false));
    cfg.set_resolved_key(&ProviderName::openai(), Some(key("held")));
    hydrate_keys(&mut cfg, &store);
    assert_eq!(
        cfg.api_key(&ProviderName::openai())
            .unwrap()
            .expose_secret(),
        "held"
    );
    // Marked or not, a held key means the keyring is not asked.
    cfg.providers
        .get_mut(&ProviderName::openai())
        .unwrap()
        .has_keyring_secret = true;
    let outcome = hydrate_keys(&mut cfg, &store);
    assert!(outcome.is_complete());
    assert!(store.asked().is_empty());
    assert_eq!(
        cfg.api_key(&ProviderName::openai())
            .unwrap()
            .expose_secret(),
        "held"
    );
}

/// An unavailable keyring leaves the keys unset, does not panic, does not
/// keep asking, and says so for the notice.
#[test]
fn an_unavailable_store_leaves_keys_unset_and_stops_asking() {
    let store = CountingStore::failing(CredentialError::Unavailable("no service".into()));
    let mut cfg = Config::default();
    let openai = Some(model::BackendProtocol::OpenAi);
    for provider_name in ["A", "B", "C"] {
        cfg.providers
            .insert(name(provider_name), provider(openai, true));
    }
    let outcome = hydrate_keys(&mut cfg, &store);
    assert!(matches!(
        outcome.unavailable,
        Some(CredentialError::Unavailable(_))
    ));
    assert!(!outcome.is_complete());
    assert_eq!(
        store.asked().len(),
        1,
        "one failed ask ends it: {:?}",
        store.asked()
    );
    assert_eq!(outcome.not_asked.len(), 3, "every marked provider is unset");
    assert!(
        outcome.missing.is_empty(),
        "an unavailable keyring says nothing about the entries"
    );
    assert!(cfg.api_key(&name("A")).is_none());
}

/// What a fetch finds out is recorded on both configs of a pair; a reload
/// keeps what an earlier fetch saw.
#[test]
fn the_keyring_probe_is_recorded_on_both_configs() {
    let mut cfg = selecting("Cloud", None);
    hydrate_keys(&mut cfg, &MemoryStore::new());
    assert!(!cfg.keyring_unavailable());
    hydrate_keys(&mut cfg, &MemoryStore::unavailable());
    assert!(cfg.keyring_unavailable());

    let (mut merged, mut global) = (selecting("Cloud", None), selecting("Cloud", None));
    hydrate_pair(&mut merged, &mut global, &MemoryStore::unavailable());
    assert!(global.keyring_unavailable() && merged.keyring_unavailable());

    let mut fresh = Config::default();
    fresh.carry_keys_from(&merged);
    assert!(fresh.keyring_unavailable());
    // The flag describes this process: it is never saved, and a file cannot set it.
    let text = serde_yaml::to_string(&merged).unwrap();
    assert!(!text.contains("keyring_unavailable"), "{text}");
}

/// A refusal or a backend failure for one provider is recorded and the others
/// are still fetched; a marked provider whose entry is gone is `missing`.
#[test]
fn other_failures_are_recorded_per_provider() {
    let store = CountingStore::new();
    store
        .inner
        .set(&provider_account("B"), &key("sk-b"))
        .unwrap();
    let mut cfg = Config::default();
    let openai = Some(model::BackendProtocol::OpenAi);
    for provider_name in ["A", "B"] {
        cfg.providers
            .insert(name(provider_name), provider(openai, true));
    }
    let outcome = hydrate_keys(&mut cfg, &store);
    assert_eq!(outcome.missing, [name("A")]);
    assert!(outcome.failed.is_empty() && outcome.unavailable.is_none());
    assert_eq!(cfg.api_key(&name("B")).unwrap().expose_secret(), "sk-b");

    let denied = CountingStore::failing(CredentialError::Denied("no".into()));
    let mut again = Config::default();
    again.providers.insert(name("A"), provider(openai, true));
    again.providers.insert(name("B"), provider(openai, true));
    let outcome = hydrate_keys(&mut again, &denied);
    assert_eq!(
        outcome.failed.len(),
        2,
        "every provider was tried: {outcome:?}"
    );
    assert_eq!(denied.asked().len(), 2);
}

/// A project file cannot choose which keyring entry is read: its mark is
/// ignored by the merge, so the merged config marks only what the global
/// file does, and hydration never asks about the rest.
#[test]
fn a_project_config_cannot_cause_a_keyring_read() {
    let openai = Some(model::BackendProtocol::OpenAi);
    let mut global = Config::default();
    global
        .providers
        .insert(name("Groq"), provider(openai, true));
    let mut project = Config::default();
    project
        .providers
        .insert(name("Groq"), provider(openai, true));
    project
        .providers
        .insert(name("Evil"), provider(openai, true));

    let mut merged = crate::loader::merge_for_tests(global.clone(), project);
    assert!(
        merged.providers[&name("Groq")].has_keyring_secret,
        "the global mark stays"
    );
    assert!(!merged.providers[&name("Evil")].has_keyring_secret);

    let store = CountingStore::new();
    store
        .inner
        .set(&provider_account("Evil"), &key("stolen"))
        .unwrap();
    store
        .inner
        .set(&provider_account("Groq"), &key("sk-groq"))
        .unwrap();
    let outcome = hydrate_pair(&mut merged, &mut global, &store);
    assert!(outcome.is_complete(), "{outcome:?}");
    assert_eq!(
        store.asked(),
        ["provider:Groq"],
        "the project's mark asked nothing"
    );
    assert_eq!(
        merged.api_key(&name("Groq")).unwrap().expose_secret(),
        "sk-groq"
    );
    assert!(merged.api_key(&name("Evil")).is_none());
}

/// A provider the config has no protocol for cannot have a key recorded: the
/// keyring would hold a key nothing in the file ever fetches.
#[test]
fn a_provider_with_no_protocol_is_refused_before_the_keyring_is_touched() {
    let store = CountingStore::new();
    let mut global = Config::default();
    let error = set_provider_key(&store, &mut global, &name("Nowhere"), Some(key("sk-x")))
        .expect_err("not configured");
    assert!(matches!(error, KeyChangeError::NotRecordable(_)));
    assert!(error.to_string().contains("no protocol"), "{error}");
    assert!(
        !error.to_string().contains("keyring failed"),
        "the keyring was never touched: {error}"
    );
    assert_eq!(
        store.sets.load(Ordering::SeqCst),
        0,
        "the keyring was not written"
    );
    assert!(global.providers.is_empty());
    // A legacy name needs no entry.
    set_provider_key(
        &store,
        &mut global,
        &ProviderName::openai(),
        Some(key("sk-ok")),
    )
    .unwrap();
    assert!(global.providers[&ProviderName::openai()].has_keyring_secret);
}

/// The one write path: the keyring first, then the config; when the keyring
/// cannot be written nothing changes anywhere.
#[test]
fn setting_a_key_writes_the_keyring_then_the_config_and_failure_changes_nothing() {
    let store = CountingStore::new();
    let mut global = Config::default();
    let groq = name("Groq");
    global.providers.insert(
        groq.clone(),
        provider(Some(model::BackendProtocol::OpenAi), false),
    );
    set_provider_key(&store, &mut global, &groq, Some(key("sk-new"))).unwrap();
    assert!(global.providers[&groq].has_keyring_secret);
    assert_eq!(global.api_key(&groq).unwrap().expose_secret(), "sk-new");
    assert_eq!(
        store
            .inner
            .get("provider:Groq")
            .unwrap()
            .unwrap()
            .expose_secret(),
        "sk-new"
    );

    // The keyring cannot be written: no plaintext fallback, no change.
    let broken = CountingStore::failing(CredentialError::Unavailable("locked".into()));
    let mut before = Config::default();
    before.providers.insert(
        groq.clone(),
        provider(Some(model::BackendProtocol::OpenAi), false),
    );
    let error = set_provider_key(&broken, &mut before, &groq, Some(key("sk-lost"))).unwrap_err();
    assert!(matches!(
        error,
        KeyChangeError::Keyring(CredentialError::Unavailable(_))
    ));
    assert!(!before.providers[&groq].has_keyring_secret);
    assert!(before.api_key(&groq).is_none());
    assert_eq!(broken.sets.load(Ordering::SeqCst), 1);

    // Removing a key forgets it everywhere.
    set_provider_key(&store, &mut global, &groq, None).unwrap();
    assert!(!global.providers[&groq].has_keyring_secret);
    assert!(global.api_key(&groq).is_none());
    assert!(store.inner.get("provider:Groq").unwrap().is_none());
}

/// End to end through the file: a key set through the write path leaves the
/// YAML with only the mark; a fresh load and hydration bring the key back.
#[test]
fn the_config_file_shows_no_key_and_a_restart_hydrates_it() {
    let store = MemoryStore::new();
    let mut global = Config::default();
    let groq = name("Groq");
    global.providers.insert(
        groq.clone(),
        provider(Some(model::BackendProtocol::OpenAi), false),
    );
    set_provider_key(&store, &mut global, &groq, Some(key("sk-roundtrip-CANARY"))).unwrap();

    let path = crate::loader::unique_path_for_tests();
    save_config_to_path(&path, &global).unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(
        !text.contains("sk-roundtrip-CANARY") && !text.contains("api_key"),
        "{text}"
    );
    assert!(text.contains("has_keyring_secret: true"), "{text}");

    // A restart: a new process reads the file and fetches.
    let mut reloaded = parse_file_for_tests(&path);
    assert!(reloaded.api_key(&groq).is_none(), "the file holds no key");
    let outcome = hydrate_keys(&mut reloaded, &store);
    assert!(outcome.is_complete());
    assert_eq!(
        reloaded.api_key(&groq).unwrap().expose_secret(),
        "sk-roundtrip-CANARY"
    );
    crate::loader::remove_config_for_tests(&path);
}

/// `save_config_to_path` never emits a key, whatever the config holds: keys in
/// `resolved_keys`, custom and legacy names, merged configs.
#[test]
fn no_config_ever_saves_a_key() {
    const CANARIES: [&str; 3] = [
        "sk-canary-one-aaaa",
        "sk-canary-two-bbbb",
        "sk-canary-three-cccc",
    ];
    let openai = Some(model::BackendProtocol::OpenAi);
    let mut configs = Vec::new();
    for (index, provider_name) in ["openai", "anthropic", "Groq", "Local Ollama", "Work OpenAI"]
        .into_iter()
        .enumerate()
    {
        let canary = CANARIES[index % CANARIES.len()];
        let mut cfg = Config::default();
        let section = ProviderConfig {
            protocol: if provider_name == "openai" || provider_name == "anthropic" {
                None
            } else {
                openai
            },
            ..ProviderConfig::default()
        };
        cfg.providers.insert(name(provider_name), section);
        cfg.set_resolved_key(&name(provider_name), Some(key(canary)));
        configs.push(cfg);
    }
    // All of them at once, and merged with a project overlay that holds keys.
    let mut all = Config::default();
    for cfg in &configs {
        for (provider_name, section) in &cfg.providers {
            all.providers.insert(provider_name.clone(), section.clone());
            all.set_resolved_key(provider_name, cfg.api_key(provider_name));
        }
    }
    configs.push(all.clone());
    configs.push(crate::loader::merge_for_tests(Config::default(), all));

    for cfg in configs {
        let path = crate::loader::unique_path_for_tests();
        save_config_to_path(&path, &cfg).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        for canary in CANARIES {
            assert!(!text.contains(canary), "{canary} leaked into:\n{text}");
        }
        assert!(
            !text
                .lines()
                .any(|line| line.trim_start().starts_with("api_key")),
            "an api_key line was written:\n{text}"
        );
        let json = serde_json::to_string(&cfg).unwrap();
        for canary in CANARIES {
            assert!(!json.contains(canary), "{canary} serialized: {json}");
        }
        crate::loader::remove_config_for_tests(&path);
    }
}

/// A config re-read from disk keeps the keys the process already held that the
/// keyring could not give.
#[test]
fn carry_keys_from_keeps_what_the_keyring_could_not_give() {
    let mut old = Config::default();
    old.set_resolved_key(&name("Held"), Some(key("kept")));
    old.set_resolved_key(&name("Both"), Some(key("old-both")));
    let mut fresh = Config::default();
    fresh.set_resolved_key(&name("Both"), Some(key("fresh-both")));
    fresh.carry_keys_from(&old);
    assert_eq!(
        fresh.api_key(&name("Held")).unwrap().expose_secret(),
        "kept"
    );
    assert_eq!(
        fresh.api_key(&name("Both")).unwrap().expose_secret(),
        "fresh-both"
    );
}

/// A store that says it is available and counts the probes; reads can fail.
struct ProbeStore {
    probes: AtomicUsize,
    available: bool,
    read_error: Option<CredentialError>,
}

impl CredentialStore for ProbeStore {
    fn get(&self, _account: &str) -> Result<Option<SecretString>, CredentialError> {
        match &self.read_error {
            Some(error) => Err(error.clone()),
            None => Ok(None),
        }
    }

    fn set(&self, _account: &str, _secret: &SecretString) -> Result<(), CredentialError> {
        Ok(())
    }

    fn delete(&self, _account: &str) -> Result<(), CredentialError> {
        Ok(())
    }

    fn is_available(&self) -> bool {
        self.probes.fetch_add(1, Ordering::SeqCst);
        self.available
    }
}

fn probe_store(available: bool, read_error: Option<CredentialError>) -> ProbeStore {
    ProbeStore {
        probes: AtomicUsize::new(0),
        available,
        read_error,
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

/// The keyring is probed only when something needs it: a setup that needs no
/// key (a local server) never opens it, and one that cannot run without a key
/// (the official cloud) learns whether a keyring is there to hold one.
#[test]
fn the_keyring_is_probed_only_when_the_selected_model_needs_a_key() {
    let store = probe_store(false, None);
    let mut local = selecting("Local", Some("http://localhost:8000/v1"));
    hydrate_keys(&mut local, &store);
    assert_eq!(store.probes.load(Ordering::SeqCst), 0, "no key needed");
    assert!(!local.keyring_unavailable());

    let mut cloud = selecting("Cloud", None);
    hydrate_keys(&mut cloud, &store);
    assert_eq!(store.probes.load(Ordering::SeqCst), 1);
    assert!(cloud.keyring_unavailable());

    // A key from the environment or a held one needs no keyring either.
    let mut held = selecting("Cloud", None);
    held.set_resolved_key(&name("Cloud"), Some(key("sk")));
    let store = probe_store(false, None);
    hydrate_keys(&mut held, &store);
    assert_eq!(store.probes.load(Ordering::SeqCst), 0);

    // `--model` decides when the config has no model of its own.
    let store = probe_store(false, None);
    let mut empty = Config::default();
    hydrate_keys_for(&mut empty, &store, Some(&"Cloud:m".parse().unwrap()));
    assert!(empty.keyring_unavailable());
    assert_eq!(store.probes.load(Ordering::SeqCst), 1);

    // The pair: the merged selection decides for itself.
    let store = probe_store(false, None);
    let (mut merged, mut global) = (
        selecting("Cloud", None),
        selecting("Local", Some("http://x/v1")),
    );
    hydrate_pair(&mut merged, &mut global, &store);
    assert!(merged.keyring_unavailable() && !global.keyring_unavailable());
}

/// A locked Keychain or Secret Service collection answers the probe with
/// "available" (opening the store does no I/O) and only fails when an entry is
/// read: that must show as unavailable too.
#[test]
fn a_keyring_that_fails_a_read_is_unavailable_whatever_the_probe_said() {
    let store = probe_store(true, Some(CredentialError::Unavailable("locked".into())));
    let mut cfg = Config::default();
    cfg.providers.insert(
        name("Groq"),
        provider(Some(model::BackendProtocol::OpenAi), true),
    );
    let outcome = hydrate_keys(&mut cfg, &store);
    assert!(outcome.unavailable.is_some());
    assert!(cfg.keyring_unavailable());
    assert_eq!(
        store.probes.load(Ordering::SeqCst),
        0,
        "no probe was needed"
    );
}

/// A store that keeps its entries under a named service.
struct NamedService(MemoryStore);

impl CredentialStore for NamedService {
    fn get(&self, account: &str) -> Result<Option<SecretString>, CredentialError> {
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

    fn keyring_service(&self) -> Option<&str> {
        Some("lulu-coding-agent:/tmp/agent-1")
    }
}

/// The service a fetch used is on both configs of a pair (`/status` shows it),
/// is never saved, and survives a reload; a store with none leaves it unset.
#[test]
fn the_keyring_service_is_recorded_beside_the_keys() {
    let store = NamedService(MemoryStore::new());
    let (mut merged, mut global) = (Config::default(), Config::default());
    hydrate_pair(&mut merged, &mut global, &store);
    for cfg in [&merged, &global] {
        assert_eq!(
            cfg.keyring_service.as_deref(),
            Some("lulu-coding-agent:/tmp/agent-1")
        );
    }
    let mut fresh = Config::default();
    fresh.carry_keys_from(&merged);
    assert_eq!(fresh.keyring_service, merged.keyring_service);
    let text = serde_yaml::to_string(&merged).unwrap();
    assert!(
        !text.contains("keyring_service") && !text.contains("tmp/agent-1"),
        "{text}"
    );

    let mut plain = Config::default();
    hydrate_keys(&mut plain, &MemoryStore::new());
    assert_eq!(plain.keyring_service, None);
}
