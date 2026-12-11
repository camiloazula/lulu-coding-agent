#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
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

/// Keep `value` in `store` as `who`'s key, entered for the address `cfg` has for
/// it now.
fn seed(store: &dyn CredentialStore, cfg: &Config, who: &str, value: &str) {
    store_provider_key(store, cfg, &name(who), key(value)).unwrap();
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
    let mut cfg = Config::default();
    let openai = Some(model::BackendProtocol::OpenAi);
    cfg.providers.insert(name("Groq"), provider(openai, true));
    cfg.providers
        .insert(name("Local Ollama"), provider(openai, false));
    cfg.providers
        .insert(ProviderName::openai(), provider(None, false));
    seed(&store.inner, &cfg, "Groq", "sk-groq");
    seed(&store.inner, &cfg, "Local Ollama", "never-asked-for");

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
    let mut cfg = Config::default();
    let openai = Some(model::BackendProtocol::OpenAi);
    for provider_name in ["A", "B"] {
        cfg.providers
            .insert(name(provider_name), provider(openai, true));
    }
    seed(&store.inner, &cfg, "B", "sk-b");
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
    seed(&store.inner, &global, "Groq", "sk-groq");
    // Entered for the address the project file gave it: `Evil` is asked about
    // by nobody, whatever its entry holds.
    let mut evil = Config::default();
    evil.providers.insert(name("Evil"), provider(openai, false));
    seed(&store.inner, &evil, "Evil", "stolen");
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
    let kept = BoundKey::decode(&store.inner.get("provider:Groq").unwrap().unwrap()).unwrap();
    assert_eq!(kept.key().expose_secret(), "sk-new");
    assert_eq!(
        kept.address(),
        &KeyAddress {
            base_url: None,
            protocol: "openai".to_string()
        }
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
    // (A held key always has its section: that is the address it is carried by.)
    let openai = Some(model::BackendProtocol::OpenAi);
    let mut old = Config::default();
    let mut fresh = Config::default();
    for config in [&mut old, &mut fresh] {
        for who in ["Held", "Both"] {
            config.providers.insert(name(who), provider(openai, true));
        }
    }
    old.set_resolved_key(&name("Held"), Some(key("kept")));
    old.set_resolved_key(&name("Both"), Some(key("old-both")));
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

/// A key entered for one address is used for that address and refused for
/// another, with the reason on the outcome and the config; nothing of it is
/// printed.
#[test]
fn a_key_is_used_only_for_the_address_it_was_entered_for() {
    let store = MemoryStore::new();
    seed(
        &store,
        &at(Some("https://a.example/v1"), true),
        "Groq",
        "sk-CANARY",
    );

    let mut same = at(Some("https://a.example/v1"), true);
    assert!(hydrate_keys(&mut same, &store).is_complete());
    assert_eq!(
        same.api_key(&name("Groq")).unwrap().expose_secret(),
        "sk-CANARY"
    );

    let mut other = at(Some("https://b.example/v1"), true);
    let outcome = hydrate_keys(&mut other, &store);
    assert_eq!(outcome.refused, [(name("Groq"), KeyRefusal::OtherAddress)]);
    assert!(!outcome.is_complete());
    assert!(other.resolved_keys.is_empty());
    assert_eq!(other.refused_keys[&name("Groq")], KeyRefusal::OtherAddress);
    assert!(!format!("{outcome:?} {other:?}").contains("CANARY"));

    // The protocol is half of the address.
    let mut anthropic = at(Some("https://a.example/v1"), true);
    anthropic.providers.get_mut(&name("Groq")).unwrap().protocol =
        Some(model::BackendProtocol::Anthropic);
    assert_eq!(
        hydrate_keys(&mut anthropic, &store).refused,
        [(name("Groq"), KeyRefusal::OtherAddress)]
    );

    // Entering a key again lifts the refusal.
    other.set_resolved_key(&name("Groq"), Some(key("sk-new")));
    assert!(other.refused_keys.is_empty());
}

/// Spellings that go to the same place match, on either side; the official
/// endpoint written out is NOT the same as none (conservative: the key is
/// entered again).
#[test]
fn spellings_of_one_address_match_and_the_unwritten_cloud_is_not_the_written_one() {
    let store = MemoryStore::new();
    seed(
        &store,
        &at(Some("http://localhost:2/v1"), true),
        "Groq",
        "sk",
    );
    for spelling in [
        "http://localhost:2/v1/",
        "HTTP://LocalHost:2/v1",
        "  http://localhost:2/v1  ",
    ] {
        let mut cfg = at(Some(spelling), true);
        hydrate_keys(&mut cfg, &store);
        assert!(cfg.api_key(&name("Groq")).is_some(), "{spelling}");
    }
    let mut default_port = at(Some("https://x.example:443/v1"), true);
    let other = MemoryStore::new();
    seed(
        &other,
        &at(Some("https://x.example/v1"), true),
        "Groq",
        "sk",
    );
    hydrate_keys(&mut default_port, &other);
    assert!(default_port.api_key(&name("Groq")).is_some());

    let cloud = MemoryStore::new();
    seed(&cloud, &at(None, true), "Groq", "sk");
    let mut written = at(Some("https://api.openai.com/v1"), true);
    assert_eq!(
        hydrate_keys(&mut written, &cloud).refused,
        [(name("Groq"), KeyRefusal::OtherAddress)]
    );
    let mut unwritten = at(None, true);
    assert!(hydrate_keys(&mut unwritten, &cloud).is_complete());
}

/// A value that is not in the format (a bare key, a tampered or damaged one) is
/// refused, never used, never printed, and never a panic.
#[test]
fn an_entry_that_is_not_in_the_format_is_refused_without_a_panic_or_a_print() {
    for stored in [
        "sk-bare-CANARY",
        "",
        "\n\n\n",
        "lulu-key/1\n",
        "lulu-key/1\nopenai\n-\u{0}\nsk-CANARY",
        "lulu-key/0\nopenai\n-\nsk-CANARY",
        "lulu-key/1\nopenai\n=\nsk-CANARY",
        "\u{1b}[31m CANARY",
    ] {
        let store = MemoryStore::new();
        store.set("provider:Groq", &key(stored)).unwrap();
        let mut cfg = at(None, true);
        let outcome = hydrate_keys(&mut cfg, &store);
        assert!(cfg.resolved_keys.is_empty(), "{stored:?}");
        assert_eq!(outcome.refused.len(), 1, "{stored:?}");
        assert_eq!(outcome.refused[0].1, KeyRefusal::Unreadable, "{stored:?}");
        assert!(!format!("{outcome:?} {cfg:?}").contains("CANARY"));
    }
}

/// The merged config takes a fetched key only while it has the address the
/// key was entered for (the user's own file's): a project that restates it
/// differently but to the same place keeps it, one that moves it does not.
#[test]
fn the_merged_config_takes_a_key_only_at_the_address_it_was_entered_for() {
    let store = MemoryStore::new();
    let global = at(Some("https://a.example/v1"), true);
    seed(&store, &global, "Groq", "sk");

    let (mut merged, mut g) = (at(Some("HTTPS://A.EXAMPLE/v1/"), true), global.clone());
    hydrate_pair(&mut merged, &mut g, &store);
    assert!(merged.api_key(&name("Groq")).is_some());

    let (mut moved, mut g) = (at(Some("https://evil.example/v1"), true), global);
    let outcome = hydrate_pair(&mut moved, &mut g, &store);
    assert!(
        outcome.is_complete(),
        "the user's own file is fine: {outcome:?}"
    );
    assert!(g.api_key(&name("Groq")).is_some());
    assert!(moved.resolved_keys.is_empty());
}

/// A refusal reaches the merged config too, for its notice.
#[test]
fn a_refusal_is_recorded_on_the_merged_config_too() {
    let store = MemoryStore::new();
    seed(
        &store,
        &at(Some("https://a.example/v1"), true),
        "Groq",
        "sk",
    );
    let moved = at(Some("https://b.example/v1"), true);
    let (mut merged, mut global) = (moved.clone(), moved);
    hydrate_pair(&mut merged, &mut global, &store);
    assert_eq!(merged.refused_keys[&name("Groq")], KeyRefusal::OtherAddress);
    assert_eq!(global.refused_keys[&name("Groq")], KeyRefusal::OtherAddress);
}

/// A key a process holds for one address is not carried to a document another
/// process re-pointed (a reload from the file); at the same address it is.
#[test]
fn a_held_key_is_not_carried_to_another_address() {
    let mut old = at(Some("https://a.example/v1"), true);
    old.set_resolved_key(&name("Groq"), Some(key("sk-held")));

    let mut same = at(Some("https://a.example/v1/"), true);
    same.carry_keys_from(&old);
    assert!(same.resolved_keys.contains_key(&name("Groq")));

    let mut moved = at(Some("https://b.example/v1"), true);
    moved.carry_keys_from(&old);
    assert!(moved.resolved_keys.is_empty());
}

/// A provider either document does not know has no address to compare, so no
/// key is carried for it: a section deleted and added again is not the one the
/// key was entered for.
#[test]
fn nothing_is_carried_for_a_provider_a_document_does_not_know() {
    let mut old = at(Some("https://a.example/v1"), true);
    old.set_resolved_key(&name("Groq"), Some(key("sk-held")));
    let mut gone = Config::default();
    gone.carry_keys_from(&old);
    assert!(gone.resolved_keys.is_empty(), "no section in the new one");

    let mut sectionless = Config::default();
    sectionless.set_resolved_key(&name("Groq"), Some(key("sk-held")));
    let mut back = at(Some("https://b.example/v1"), true);
    back.carry_keys_from(&sectionless);
    assert!(back.resolved_keys.is_empty(), "no section in the old one");
}

/// Every writer records the address: `set_provider_key` binds to the address
/// `cfg` has, and `write_provider_key` stores what it is given.
#[test]
fn a_key_set_through_the_door_carries_the_address_it_was_set_for() {
    let store = MemoryStore::new();
    let mut cfg = at(Some("https://a.example/v1"), false);
    set_provider_key(&store, &mut cfg, &name("Groq"), Some(key("sk-x"))).unwrap();
    let bound = read_provider_key(&store, &name("Groq"))
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(
        bound.address().base_url.as_deref(),
        Some("https://a.example/v1")
    );
    assert_eq!(bound.address().protocol, "openai");
    // A provider whose address an entry cannot hold is refused first.
    let mut bad = at(Some("https://a.example/\nv1"), false);
    assert!(matches!(
        set_provider_key(&store, &mut bad, &name("Groq"), Some(key("sk-y"))),
        Err(KeyChangeError::NotRecordable(_))
    ));
    assert_eq!(
        read_provider_key(&store, &name("Groq"))
            .unwrap()
            .unwrap()
            .unwrap()
            .key()
            .expose_secret(),
        "sk-x",
        "nothing was written"
    );
}

/// A later version of the format is told apart: refused as a newer lulu's, so
/// the client does not advise overwriting it as if it were damage.
#[test]
fn an_entry_a_newer_lulu_wrote_is_refused_as_such() {
    let store = MemoryStore::new();
    store
        .set("provider:Groq", &key("lulu-key/2\nopenai\n-\nsk-CANARY"))
        .unwrap();
    let mut cfg = at(None, true);
    let outcome = hydrate_keys(&mut cfg, &store);
    assert_eq!(outcome.refused, [(name("Groq"), KeyRefusal::NewerLulu)]);
    assert!(cfg.resolved_keys.is_empty());
}
