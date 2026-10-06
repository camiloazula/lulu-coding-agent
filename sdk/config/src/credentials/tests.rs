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
/// a host's explicit key, one set this session, an old file's. Precedence is
/// the held key, then the keyring, then the environment.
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
    std::fs::remove_file(&path).ok();
}

/// `save_config_to_path` never emits a key, whatever the config holds: keys in
/// `resolved_keys`, an old plaintext key in the legacy field, custom and legacy
/// names, merged configs.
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
            legacy_api_key: Some(key(canary)),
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
        std::fs::remove_file(&path).ok();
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

// --- Migrating an older file's plaintext keys -----------------------------

/// A store with scripted failures per account, and a way to make a read-back
/// disagree with the write.
struct ScriptedStore {
    inner: MemoryStore,
    sets: Mutex<Vec<String>>,
    gets: Mutex<Vec<String>>,
    set_fails: Mutex<Vec<(String, CredentialError)>>,
    get_fails: Mutex<Vec<(String, CredentialError)>>,
    corrupt: Mutex<Vec<String>>,
    lose: Mutex<Vec<String>>,
}

impl ScriptedStore {
    fn new() -> Self {
        Self {
            inner: MemoryStore::new(),
            sets: Mutex::new(Vec::new()),
            gets: Mutex::new(Vec::new()),
            set_fails: Mutex::new(Vec::new()),
            get_fails: Mutex::new(Vec::new()),
            corrupt: Mutex::new(Vec::new()),
            lose: Mutex::new(Vec::new()),
        }
    }

    fn calls(&self) -> usize {
        self.sets.lock().unwrap().len() + self.gets.lock().unwrap().len()
    }
}

impl CredentialStore for ScriptedStore {
    fn get(&self, account: &str) -> Result<Option<SecretString>, CredentialError> {
        self.gets.lock().unwrap().push(account.to_string());
        if let Some((_, error)) = self
            .get_fails
            .lock()
            .unwrap()
            .iter()
            .find(|(a, _)| a == account)
        {
            return Err(error.clone());
        }
        if self.lose.lock().unwrap().iter().any(|a| a == account) {
            return Ok(None);
        }
        if self.corrupt.lock().unwrap().iter().any(|a| a == account) {
            return Ok(Some(key("something-else")));
        }
        self.inner.get(account)
    }

    fn set(&self, account: &str, secret: &SecretString) -> Result<(), CredentialError> {
        self.sets.lock().unwrap().push(account.to_string());
        if let Some((_, error)) = self
            .set_fails
            .lock()
            .unwrap()
            .iter()
            .find(|(a, _)| a == account)
        {
            return Err(error.clone());
        }
        self.inner.set(account, secret)
    }

    fn delete(&self, account: &str) -> Result<(), CredentialError> {
        self.inner.delete(account)
    }

    fn is_available(&self) -> bool {
        true
    }
}

/// A global config the way an older file loads: legacy keys in the sections.
fn legacy_config(providers: &[(&str, &str)]) -> Config {
    let mut cfg = Config::default();
    for (provider_name, secret) in providers {
        let mut section = provider(Some(model::BackendProtocol::OpenAi), false);
        section.legacy_api_key = Some(key(secret));
        cfg.providers.insert(name(provider_name), section);
        cfg.set_resolved_key(&name(provider_name), Some(key(secret)));
    }
    cfg
}

#[test]
fn two_legacy_keys_move_into_the_keyring_and_out_of_the_config() {
    let store = ScriptedStore::new();
    let mut cfg = legacy_config(&[("Groq", "sk-groq"), ("Work OpenAI", "sk-work")]);
    let report = migrate_legacy_keys(&mut cfg, &store);
    assert_eq!(report.migrated, [name("Groq"), name("Work OpenAI")]);
    assert!(report.kept_in_file.is_empty());
    assert_eq!(
        report.notices(),
        ["Moved 2 API keys from config.yaml to the OS keyring (Groq, Work OpenAI)."]
    );
    for (provider_name, secret) in [("Groq", "sk-groq"), ("Work OpenAI", "sk-work")] {
        let section = &cfg.providers[&name(provider_name)];
        assert!(section.has_keyring_secret && !section.has_legacy_api_key());
        assert_eq!(
            store
                .inner
                .get(&provider_account(provider_name))
                .unwrap()
                .unwrap()
                .expose_secret(),
            secret
        );
        // The session keeps working with the key it holds.
        assert_eq!(
            cfg.api_key(&name(provider_name)).unwrap().expose_secret(),
            secret
        );
    }
    // A save of this config holds no key at all.
    let yaml = serde_yaml::to_string(&cfg).unwrap();
    assert!(!yaml.contains("sk-") && !yaml.contains("api_key"), "{yaml}");
    assert_eq!(yaml.matches("has_keyring_secret: true").count(), 2);
}

#[test]
fn a_single_key_is_worded_in_the_singular() {
    let store = ScriptedStore::new();
    let mut cfg = legacy_config(&[("Groq", "sk-groq")]);
    let report = migrate_legacy_keys(&mut cfg, &store);
    assert_eq!(
        report.notices(),
        ["Moved 1 API key from config.yaml to the OS keyring (Groq)."]
    );
}

/// Zero chance of losing a key: a write the keyring accepts but reads back
/// differently, or not at all, leaves the key where it is.
#[test]
fn a_read_back_that_disagrees_keeps_the_key_in_the_file() {
    for corrupt in [true, false] {
        let store = ScriptedStore::new();
        if corrupt {
            store.corrupt.lock().unwrap().push("provider:Groq".into());
        } else {
            store.lose.lock().unwrap().push("provider:Groq".into());
        }
        let mut cfg = legacy_config(&[("Groq", "sk-groq")]);
        let report = migrate_legacy_keys(&mut cfg, &store);
        assert!(report.migrated.is_empty());
        let expected = if corrupt {
            KeptReason::ReadBackMismatch
        } else {
            KeptReason::ReadBackMissing
        };
        assert_eq!(report.kept_in_file, [(name("Groq"), expected)]);
        let section = &cfg.providers[&name("Groq")];
        assert!(
            !section.has_keyring_secret,
            "no mark without a verified copy"
        );
        assert!(section.has_legacy_api_key(), "the plaintext stays");
        assert_eq!(
            cfg.api_key(&name("Groq")).unwrap().expose_secret(),
            "sk-groq"
        );
        let notices = report.notices();
        assert_eq!(notices.len(), 1);
        assert!(notices[0].contains("still in config.yaml"), "{notices:?}");
    }
}

#[test]
fn an_unavailable_keyring_keeps_every_key_and_asks_once() {
    let store = ScriptedStore::new();
    for account in ["provider:A", "provider:B", "provider:C"] {
        store.set_fails.lock().unwrap().push((
            account.to_string(),
            CredentialError::Unavailable("no service".into()),
        ));
    }
    let mut cfg = legacy_config(&[("A", "sk-a"), ("B", "sk-b"), ("C", "sk-c")]);
    let report = migrate_legacy_keys(&mut cfg, &store);
    assert!(report.migrated.is_empty());
    assert_eq!(report.kept_in_file.len(), 3);
    assert!(report
        .kept_in_file
        .iter()
        .all(|(_, why)| matches!(why, KeptReason::KeyringUnavailable(_))));
    assert_eq!(store.calls(), 1, "one failed write ends the asking");
    assert_eq!(
        report.notices(),
        ["Could not reach the OS keyring; your API keys for A, B, C are still in config.yaml."]
    );
    for provider_name in ["A", "B", "C"] {
        assert!(cfg.providers[&name(provider_name)].has_legacy_api_key());
    }
}

/// What verifies is migrated and the rest is kept, provider by provider.
#[test]
fn a_partial_migration_keeps_what_did_not_verify() {
    let store = ScriptedStore::new();
    store.set_fails.lock().unwrap().push((
        "provider:Bad".to_string(),
        CredentialError::Denied("user said no".into()),
    ));
    let mut cfg = legacy_config(&[("Bad", "sk-bad"), ("Good", "sk-good")]);
    let report = migrate_legacy_keys(&mut cfg, &store);
    assert_eq!(report.migrated, [name("Good")]);
    assert!(matches!(
        report.kept_in_file.as_slice(),
        [(bad, KeptReason::KeyringRefused(_))] if *bad == name("Bad")
    ));
    assert!(cfg.providers[&name("Good")].has_keyring_secret);
    assert!(cfg.providers[&name("Bad")].has_legacy_api_key());
    let notices = report.notices();
    assert_eq!(notices.len(), 2, "{notices:?}");
    assert!(notices[0].starts_with("Moved 1 API key"), "{notices:?}");
    assert!(notices[1].contains("Bad") && notices[1].contains("still in config.yaml"));
}

/// Idempotent: a config with no legacy key touches no store, and a second run
/// finds nothing.
#[test]
fn migrating_twice_changes_nothing_and_a_clean_config_touches_no_store() {
    let store = ScriptedStore::new();
    let mut clean = Config::default();
    clean.providers.insert(
        name("Groq"),
        provider(Some(model::BackendProtocol::OpenAi), true),
    );
    assert!(migrate_legacy_keys(&mut clean, &store).is_empty());
    assert_eq!(store.calls(), 0);

    let mut cfg = legacy_config(&[("Groq", "sk-groq")]);
    migrate_legacy_keys(&mut cfg, &store);
    let calls = store.calls();
    let again = migrate_legacy_keys(&mut cfg, &store);
    assert!(again.is_empty());
    assert_eq!(store.calls(), calls, "no store access on the second run");
}

/// The migrated providers carry over to the merged runtime config.
#[test]
fn a_report_applies_to_the_merged_config() {
    let store = ScriptedStore::new();
    let mut global = legacy_config(&[("Groq", "sk-groq")]);
    let mut merged = global.clone();
    let report = migrate_legacy_keys(&mut global, &store);
    report.apply_to(&mut merged);
    assert!(merged.providers[&name("Groq")].has_keyring_secret);
    assert!(!merged.providers[&name("Groq")].has_legacy_api_key());
    assert_eq!(
        merged.api_key(&name("Groq")).unwrap().expose_secret(),
        "sk-groq"
    );
}

/// The file itself: a plaintext key the keyring did not verify survives an
/// unrelated save over the same file (a key must never be lost), and a
/// migrated one is gone for good.
#[test]
fn the_file_keeps_an_unmigrated_key_through_a_save_and_drops_a_migrated_one() {
    let path = crate::loader::unique_path_for_tests();
    std::fs::write(
        &path,
        "providers:\n  Kept:\n    protocol: openai-compatible\n    api_key: sk-kept\n  \
         Moved:\n    protocol: openai-compatible\n    api_key: sk-moved\n",
    )
    .unwrap();
    let mut global = parse_file_for_tests(&path);

    // An unrelated save before any migration: both keys carried forward.
    global.profile = Some("claude".to_string());
    save_config_to_path(&path, &global).unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(
        text.contains("sk-kept") && text.contains("sk-moved"),
        "{text}"
    );

    // Migrate only what verifies; save: the migrated key leaves the file.
    let store = ScriptedStore::new();
    store.corrupt.lock().unwrap().push("provider:Kept".into());
    let report = migrate_legacy_keys(&mut global, &store);
    assert_eq!(report.migrated, [name("Moved")]);
    save_config_to_path(&path, &global).unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(!text.contains("sk-moved"), "{text}");
    assert!(text.contains("sk-kept"), "the unverified key stays: {text}");
    assert!(text.contains("has_keyring_secret: true"), "{text}");

    // A provider the user removed takes its key with it.
    global.providers.remove(&name("Kept"));
    save_config_to_path(&path, &global).unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(
        !text.contains("sk-kept") && !text.contains("sk-moved"),
        "{text}"
    );
    std::fs::remove_file(&path).ok();
}

/// A section holding BOTH the mark and an `api_key` (a hand-rotated key beside a
/// stale mark) is not migrated until the keyring verifies it: a save in between
/// keeps the key.
#[test]
fn a_key_beside_a_stale_mark_survives_saves_until_the_keyring_verifies_it() {
    let path = crate::loader::unique_path_for_tests();
    std::fs::write(
        &path,
        "providers:\n  Groq:\n    protocol: openai-compatible\n    has_keyring_secret: true\n    \
         api_key: sk-rotated\n",
    )
    .unwrap();
    let mut global = parse_file_for_tests(&path);

    let store = ScriptedStore::new();
    store.corrupt.lock().unwrap().push("provider:Groq".into());
    let report = migrate_legacy_keys(&mut global, &store);
    assert!(report.migrated.is_empty());
    save_config_to_path(&path, &global).unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains("sk-rotated"), "the key was lost: {text}");

    // Once the keyring verifies it, the file lets it go.
    let store = ScriptedStore::new();
    let report = migrate_legacy_keys(&mut global, &store);
    assert_eq!(report.migrated, [name("Groq")]);
    save_config_to_path(&path, &global).unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(!text.contains("sk-rotated"), "{text}");
    std::fs::remove_file(&path).ok();
}

/// The read-back is asked too: a keyring that took the write and then cannot be
/// read keeps the key in the file. An unavailable keyring stops the asking; a
/// refusal is that provider's alone.
#[test]
fn a_read_back_that_fails_keeps_the_key_in_the_file() {
    let store = ScriptedStore::new();
    store.get_fails.lock().unwrap().push((
        "provider:A".into(),
        CredentialError::Unavailable("locked".into()),
    ));
    let mut cfg = legacy_config(&[("A", "sk-a"), ("B", "sk-b")]);
    let report = migrate_legacy_keys(&mut cfg, &store);
    assert!(report.migrated.is_empty());
    assert!(
        report
            .kept_in_file
            .iter()
            .all(|(_, why)| matches!(why, KeptReason::KeyringUnavailable(_))),
        "{report:?}"
    );
    assert_eq!(report.kept_in_file.len(), 2);
    assert_eq!(store.sets.lock().unwrap().len(), 1, "B was not even tried");

    let store = ScriptedStore::new();
    store
        .get_fails
        .lock()
        .unwrap()
        .push(("provider:A".into(), CredentialError::Denied("no".into())));
    let mut cfg = legacy_config(&[("A", "sk-a"), ("B", "sk-b")]);
    let report = migrate_legacy_keys(&mut cfg, &store);
    assert_eq!(report.migrated, [name("B")]);
    assert!(matches!(
        report.kept_in_file.as_slice(),
        [(provider, KeptReason::KeyringRefused(_))] if *provider == name("A")
    ));
    assert!(cfg.providers[&name("A")].has_legacy_api_key());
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

    // The migration finds out the same way, on a set.
    let mut global = legacy_config(&[("Groq", "sk-groq")]);
    let scripted = ScriptedStore::new();
    scripted.set_fails.lock().unwrap().push((
        "provider:Groq".into(),
        CredentialError::Unavailable("locked".into()),
    ));
    let report = migrate_legacy_keys(&mut global, &scripted);
    assert!(report.keyring_unavailable());
    let refused = ScriptedStore::new();
    refused
        .set_fails
        .lock()
        .unwrap()
        .push(("provider:Groq".into(), CredentialError::Denied("no".into())));
    let mut other = legacy_config(&[("Groq", "sk-groq")]);
    assert!(!migrate_legacy_keys(&mut other, &refused).keyring_unavailable());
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
